// SPDX-License-Identifier: Apache-2.0
//! Schema-directed object graph decoder for bounded Revit element and global
//! records.
//!
//! Every record is decoded on demand into a transient [`ObjectGraph`] so the
//! decoder never retains all element graphs in memory at once. Field names are
//! shared from [`crate::schema::ClassPlan`]. Shared pointer cycles resolve
//! cleanly through FIFO object registration.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, utf16le, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::schema::{PlanFieldKind, Schema, SchemaField, SchemaRef};
use crate::value::{format_guid, FieldValue, ObjData, PtrRef};

// resource-cap: MAX_STRING_UNITS = 2
const MAX_STRING_UNITS: usize = 1_000_000;
// resource-cap: MAX_CONTAINER_ITEMS = 2
const MAX_CONTAINER_ITEMS: u32 = 250_000;
// resource-cap: MAX_BYTE_ARRAY_BYTES = 2
const MAX_BYTE_ARRAY_BYTES: u32 = 16 * 1024 * 1024;
// resource-cap: MAX_GRAPH_VALUES = 2
const MAX_GRAPH_VALUES: usize = 8_000_000;
// resource-cap: MAX_GRAPH_OBJECTS = 2
const MAX_GRAPH_OBJECTS: usize = 2_000_000;
const VALUE_CHARGE_BATCH: usize = 64;
const OBJECT_CHARGE_BATCH: usize = 16;

/// One field definition inside an Extensible Storage schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EsField {
    pub(crate) index: u32,
    pub(crate) name: String,
    pub(crate) type_name: String,
    pub(crate) container_type: i32,
    pub(crate) subschema_guid: Option<String>,
    pub(crate) spec_type_id: Option<String>,
}

/// One file-local Extensible Storage schema definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EsSchema {
    pub(crate) guid: String,
    pub(crate) name: String,
    pub(crate) fields: Vec<EsField>,
}

/// All Extensible Storage schemas declared in `Global/Latest`.
#[derive(Debug, Default, Clone)]
pub(crate) struct EsCatalog {
    pub(crate) schemas: BTreeMap<String, EsSchema>,
}

impl EsCatalog {
    pub(crate) fn get(&self, guid: &str) -> Option<&EsSchema> {
        self.schemas.get(guid)
    }

    pub(crate) fn insert(&mut self, schema: EsSchema) -> Result<(), String> {
        if self.schemas.contains_key(&schema.guid) {
            return Err(format!("duplicate ES schema GUID {}", schema.guid));
        }
        let mut names = BTreeSet::new();
        let mut indices = BTreeSet::new();
        for field in &schema.fields {
            if !names.insert(field.name.as_str()) {
                return Err(format!(
                    "duplicate ES field name `{}` in {}",
                    field.name, schema.guid
                ));
            }
            if !indices.insert(field.index) {
                return Err(format!(
                    "duplicate ES field index {} in {}",
                    field.index, schema.guid
                ));
            }
        }
        let field_count =
            u32::try_from(schema.fields.len()).map_err(|_| "ES field count overflow".to_owned())?;
        if !indices.into_iter().eq(0_u32..field_count) {
            return Err(format!("noncontiguous ES field indices in {}", schema.guid));
        }
        self.schemas.insert(schema.guid.clone(), schema);
        Ok(())
    }
}

/// Per-record decode resource limits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GraphLimits {
    pub(crate) values: usize,
    pub(crate) objects: usize,
    pub(crate) depth: usize,
}

impl Default for GraphLimits {
    fn default() -> Self {
        Self {
            values: 100_000,
            objects: 100_000,
            depth: 128,
        }
    }
}

impl GraphLimits {
    /// Scales limits proportionally to `body_len`, up to [`MAX_GRAPH_VALUES`]
    /// and [`MAX_GRAPH_OBJECTS`], so large real records decode while tiny
    /// crafted records fail quickly.
    pub(crate) fn for_body_len(body_len: usize) -> Self {
        Self {
            values: body_len
                .checked_mul(2)
                .unwrap_or(MAX_GRAPH_VALUES)
                .clamp(256, MAX_GRAPH_VALUES),
            objects: body_len.clamp(64, MAX_GRAPH_OBJECTS),
            depth: 128,
        }
    }
}

/// Reason a single record failed to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadError {
    Truncated(String),
    BudgetExceeded(String),
    Malformed(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated(m) | Self::BudgetExceeded(m) | Self::Malformed(m) => f.write_str(m),
        }
    }
}

/// One serialized object node in a decoded [`ObjectGraph`].
#[derive(Debug, Clone)]
pub(crate) struct GraphObject {
    #[cfg(test)]
    pub(crate) class_tag: u16,
    pub(crate) class_name: Arc<str>,
    #[cfg(test)]
    pub(crate) token: u32,
    pub(crate) fields: ObjData,
}

impl GraphObject {
    /// Looks up a field value by exact key or `DeclaringClass::field`.
    #[inline]
    pub(crate) fn field(&self, name: &str) -> Option<&FieldValue> {
        self.fields.get(name)
    }
}

/// Directed edge from a pointer field inside `source` to `target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GraphEdge {
    pub(crate) source: usize,
    pub(crate) pointer_offset: usize,
    pub(crate) pointer_token: u32,
    pub(crate) target: usize,
    pub(crate) target_class_tag: u16,
}

/// Decoded object graph of one bounded Revit record body.
#[derive(Debug, Clone)]
pub(crate) struct ObjectGraph {
    pub(crate) objects: Vec<GraphObject>,
    pub(crate) edges: Vec<GraphEdge>,
    pub(crate) consumed_bytes: usize,
    pub(crate) total_bytes: usize,
    edge_lookup: HashMap<(usize, usize), usize>,
    shared: HashMap<u32, (usize, u16)>,
}

impl ObjectGraph {
    /// Constructs a synthetic graph for unit tests with explicit edges.
    #[cfg(test)]
    pub(crate) fn from_test_parts(objects: Vec<GraphObject>, edges: Vec<GraphEdge>) -> Self {
        let edge_lookup = edges
            .iter()
            .map(|e| ((e.source, e.pointer_offset), e.target))
            .collect();
        let mut shared = HashMap::new();
        for (idx, obj) in objects.iter().enumerate() {
            if obj.token != 0 && obj.token != u32::MAX {
                shared.entry(obj.token).or_insert((idx, obj.class_tag));
            }
        }
        Self {
            objects,
            edges,
            consumed_bytes: 0,
            total_bytes: 0,
            edge_lookup,
            shared,
        }
    }

    /// Returns `true` when every byte of the record body was consumed.
    #[inline]
    pub(crate) const fn is_complete(&self) -> bool {
        self.consumed_bytes == self.total_bytes
    }

    /// Returns the root object (index `0`).
    #[inline]
    pub(crate) fn root(&self) -> Option<&GraphObject> {
        self.objects.first()
    }

    /// Follows a pointer field read from `source_idx`.
    #[inline]
    pub(crate) fn follow(&self, source_idx: usize, ptr: PtrRef) -> Option<usize> {
        if ptr.is_null() {
            return None;
        }
        self.edge_lookup
            .get(&(source_idx, ptr.offset))
            .copied()
            .filter(|&target| target < self.objects.len())
    }

    /// Resolves a token-only backreference (`modifier = 0x03` / `0x13`) to the
    /// object carrying `token` when it satisfies `pred`.
    pub(crate) fn by_token_where(
        &self,
        token: u32,
        mut pred: impl FnMut(&GraphObject) -> bool,
    ) -> Option<usize> {
        if token == 0 || token == u32::MAX {
            return None;
        }
        if let Some(&(idx, _)) = self.shared.get(&token) {
            if let Some(obj) = self.objects.get(idx) {
                if pred(obj) {
                    return Some(idx);
                }
            }
        }
        None
    }

    /// Resolves a named pointer field on `source_idx` directly to its target
    /// [`GraphObject`].
    pub(crate) fn follow_field(
        &self,
        source_idx: usize,
        field_name: &str,
    ) -> Option<(usize, &GraphObject)> {
        let ptr = self.objects.get(source_idx)?.fields.ptr_field(field_name)?;
        let target = self.follow(source_idx, ptr)?;
        Some((target, self.objects.get(target)?))
    }

    /// Follows an `ESEntityRef` pointer at `offset` on `source_idx`.
    pub(crate) fn follow_offset(&self, source_idx: usize, offset: usize) -> Option<usize> {
        self.edge_lookup
            .get(&(source_idx, offset))
            .copied()
            .filter(|&target| target < self.objects.len())
    }

    /// Iterates all objects whose class name matches `class_name`.
    pub(crate) fn objects_of_class<'a>(
        &'a self,
        class_name: &'a str,
    ) -> impl Iterator<Item = (usize, &'a GraphObject)> + 'a {
        self.objects
            .iter()
            .enumerate()
            .filter(move |(_, obj)| obj.class_name.as_ref() == class_name)
    }

    /// Follows every non-null outgoing edge from `source_idx`.
    #[cfg(test)]
    pub(crate) fn outgoing(&self, source_idx: usize) -> impl Iterator<Item = &GraphEdge> {
        self.edges.iter().filter(move |e| e.source == source_idx)
    }
}

/// Decodes one bounded record body starting with its `u16` root class tag.
///
/// Always checks bounds and charges work steps to `ctx` when supplied. Does
/// not treat leftover bytes as a fatal error; callers inspect
/// [`ObjectGraph::is_complete`] to record short reads explicitly.
pub(crate) fn decode_graph(
    ctx: Option<&DecodeContext<'_>>,
    body: &[u8],
    schema: &Schema,
    es_catalog: Option<&EsCatalog>,
    limits: &GraphLimits,
) -> Result<Result<ObjectGraph, ReadError>, CodecError> {
    if limits.values == 0 || limits.objects == 0 || limits.depth == 0 {
        return Ok(Err(ReadError::BudgetExceeded(
            "graph decode limits must be positive".into(),
        )));
    }
    if let Some(ctx) = ctx {
        ctx.admit_optional(0, 1, "decode Revit element record")?;
    }
    let mut cursor = Cursor {
        ctx,
        view: View::over_retained(body),
        schema,
        es_catalog,
        limits: *limits,
        values: 0,
        next_value_charge: 1,
        pending: Vec::new(),
    };
    let root_tag = match cursor.u16_le() {
        Ok(tag) => tag,
        Err(err) => return Ok(Err(err)),
    };
    if schema.class(root_tag).is_none() {
        return Ok(Err(ReadError::Malformed(format!(
            "unknown root class tag {root_tag}"
        ))));
    }

    let mut objects: Vec<GraphObject> = Vec::new();
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut edge_lookup: HashMap<(usize, usize), usize> = HashMap::new();
    let mut shared: HashMap<u32, (usize, u16)> = HashMap::new();
    let mut queue: VecDeque<QueueEntry> = VecDeque::new();
    queue.push_back(QueueEntry {
        #[cfg(test)]
        token: 0,
        tag: root_tag,
        es_guid: None,
    });

    while let Some(QueueEntry {
        #[cfg(test)]
        token,
        tag,
        es_guid,
    }) = queue.pop_front()
    {
        if objects.len() >= limits.objects {
            return Ok(Err(ReadError::BudgetExceeded(format!(
                "object count exceeded limit {}",
                limits.objects
            ))));
        }
        if let Some(ctx) = ctx {
            if objects.len().is_multiple_of(OBJECT_CHARGE_BATCH) {
                let remaining = limits
                    .objects
                    .checked_sub(objects.len())
                    .ok_or_else(|| CodecError::Malformed("graph object budget underflow".into()))?;
                let batch = OBJECT_CHARGE_BATCH.min(remaining);
                let batch_bytes = batch
                    .checked_mul(std::mem::size_of::<GraphObject>())
                    .ok_or_else(|| CodecError::Malformed("graph object charge overflow".into()))?;
                ctx.admit_optional(u64_from_index(batch_bytes), 0, "decode Revit graph objects")?;
            }
        }
        let start = cursor.pos();
        let pending_start = cursor.pending.len();
        let (class_name, fields) = if let Some(raw_guid) = es_guid {
            let obj = match cursor.read_es_entity(raw_guid)? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            (Arc::<str>::from("ExtensibleStorageEntity"), obj)
        } else {
            let Some(cls) = schema.class(tag) else {
                return Ok(Err(ReadError::Malformed(format!(
                    "unknown object class tag {tag} at {start}"
                ))));
            };
            let cname = Arc::clone(&cls.name);
            let obj = match cursor.read_class(tag, 0)? {
                Ok(v) => v,
                Err(err) => {
                    return Ok(Err(match err {
                        ReadError::Truncated(m) => {
                            ReadError::Truncated(format!("{cname}@{start}: {m}"))
                        }
                        ReadError::BudgetExceeded(m) => {
                            ReadError::BudgetExceeded(format!("{cname}@{start}: {m}"))
                        }
                        ReadError::Malformed(m) => {
                            ReadError::Malformed(format!("{cname}@{start}: {m}"))
                        }
                    }));
                }
            };
            (cname, obj)
        };
        let src_idx = objects.len();
        objects.push(GraphObject {
            #[cfg(test)]
            class_tag: tag,
            class_name,
            #[cfg(test)]
            token,
            fields,
        });

        for ptr in cursor.pending.get(pending_start..).unwrap_or(&[]) {
            let target = if ptr.token == u32::MAX {
                let Some(next_idx) = objects.len().checked_add(queue.len()) else {
                    return Ok(Err(ReadError::BudgetExceeded(
                        "object index overflow".into(),
                    )));
                };
                if next_idx >= limits.objects {
                    return Ok(Err(ReadError::BudgetExceeded(format!(
                        "object count exceeded limit {}",
                        limits.objects
                    ))));
                }
                queue.push_back(QueueEntry {
                    #[cfg(test)]
                    token: ptr.token,
                    tag: ptr.class_tag,
                    es_guid: ptr.es_guid,
                });
                next_idx
            } else if let Some(&(existing_idx, existing_tag)) = shared.get(&ptr.token) {
                if existing_tag != ptr.class_tag {
                    return Ok(Err(ReadError::Malformed(format!(
                        "shared pointer token {} changed class tag from {existing_tag} to {}",
                        ptr.token, ptr.class_tag
                    ))));
                }
                existing_idx
            } else {
                let Some(next_idx) = objects.len().checked_add(queue.len()) else {
                    return Ok(Err(ReadError::BudgetExceeded(
                        "object index overflow".into(),
                    )));
                };
                if next_idx >= limits.objects {
                    return Ok(Err(ReadError::BudgetExceeded(format!(
                        "object count exceeded limit {}",
                        limits.objects
                    ))));
                }
                queue.push_back(QueueEntry {
                    #[cfg(test)]
                    token: ptr.token,
                    tag: ptr.class_tag,
                    es_guid: ptr.es_guid,
                });
                shared.insert(ptr.token, (next_idx, ptr.class_tag));
                next_idx
            };
            edge_lookup.insert((src_idx, ptr.offset), target);
            edges.push(GraphEdge {
                source: src_idx,
                pointer_offset: ptr.offset,
                pointer_token: ptr.token,
                target,
                target_class_tag: ptr.class_tag,
            });
        }
    }

    Ok(Ok(ObjectGraph {
        objects,
        edges,
        consumed_bytes: cursor.pos(),
        total_bytes: body.len(),
        edge_lookup,
        shared,
    }))
}

/// Decodes a single inline or deferred object starting at byte offset `start`
/// with known `class_tag`. Used by `elem_table` for `DocumentHistory`,
/// `IdentifierSource`, graveyard rows, and `DocumentIncrementTable`.
pub(crate) fn decode_object_at(
    ctx: Option<&DecodeContext<'_>>,
    body: &[u8],
    schema: &Schema,
    start: usize,
    class_tag: u16,
    limits: &GraphLimits,
) -> Result<Result<(ObjData, usize), ReadError>, CodecError> {
    let Some(slice) = body.get(start..) else {
        return Ok(Err(ReadError::Truncated(format!(
            "object offset {start} past body length {}",
            body.len()
        ))));
    };
    let mut cursor = Cursor {
        ctx,
        view: View::over_retained(slice),
        schema,
        es_catalog: None,
        limits: *limits,
        values: 0,
        next_value_charge: 1,
        pending: Vec::new(),
    };
    let obj = match cursor.read_class(class_tag, 0)? {
        Ok(o) => o,
        Err(e) => return Ok(Err(e)),
    };
    let Some(end) = start.checked_add(cursor.pos()) else {
        return Ok(Err(ReadError::Malformed(
            "object end offset overflow".into(),
        )));
    };
    Ok(Ok((obj, end)))
}

struct QueueEntry {
    #[cfg(test)]
    token: u32,
    tag: u16,
    es_guid: Option<[u8; 16]>,
}

struct PendingPtr {
    token: u32,
    class_tag: u16,
    offset: usize,
    es_guid: Option<[u8; 16]>,
}

struct Cursor<'a, 'c> {
    ctx: Option<&'a DecodeContext<'c>>,
    view: View<'a>,
    schema: &'a Schema,
    es_catalog: Option<&'a EsCatalog>,
    limits: GraphLimits,
    values: usize,
    next_value_charge: usize,
    pending: Vec<PendingPtr>,
}

impl Cursor<'_, '_> {
    #[inline]
    fn pos(&self) -> usize {
        self.view.read_len()
    }

    fn take(&mut self, count: usize) -> Result<&[u8], ReadError> {
        self.view.take(count).ok_or_else(|| {
            ReadError::Truncated(format!("truncated at {} needing {count} bytes", self.pos()))
        })
    }

    fn u16_le(&mut self) -> Result<u16, ReadError> {
        self.view
            .u16_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated u16 at {}", self.pos())))
    }

    fn i16_le(&mut self) -> Result<i16, ReadError> {
        self.view
            .i16_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated i16 at {}", self.pos())))
    }

    fn u32_le(&mut self) -> Result<u32, ReadError> {
        self.view
            .u32_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated u32 at {}", self.pos())))
    }

    fn i32_le(&mut self) -> Result<i32, ReadError> {
        self.view
            .i32_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated i32 at {}", self.pos())))
    }

    fn i64_le(&mut self) -> Result<i64, ReadError> {
        self.view
            .i64_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated i64 at {}", self.pos())))
    }

    fn f32_le(&mut self) -> Result<f32, ReadError> {
        let at = self.pos();
        let val = self
            .view
            .f32_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated f32 at {at}")))?;
        if !val.is_finite() {
            return Err(ReadError::Malformed(format!("non-finite f32 at {at}")));
        }
        Ok(val)
    }

    fn f64_le(&mut self) -> Result<f64, ReadError> {
        let at = self.pos();
        let val = self
            .view
            .f64_le()
            .ok_or_else(|| ReadError::Truncated(format!("truncated f64 at {at}")))?;
        if !val.is_finite() {
            return Err(ReadError::Malformed(format!("non-finite f64 at {at}")));
        }
        Ok(val)
    }

    fn read_pointer(&mut self, external: bool) -> Result<FieldValue, ReadError> {
        let offset = self.pos();
        let token = self.u32_le()?;
        let class_tag = if token != 0 && !external {
            let tag = self.u16_le()?;
            if self.schema.class(tag).is_none() {
                return Err(ReadError::Malformed(format!(
                    "unknown pointer class tag {tag} at {offset}"
                )));
            }
            self.pending.push(PendingPtr {
                token,
                class_tag: tag,
                offset,
                es_guid: None,
            });
            Some(tag)
        } else {
            None
        };
        Ok(FieldValue::Pointer(PtrRef {
            token,
            class_tag,
            offset,
        }))
    }

    fn read_entity_pointer(&mut self) -> Result<FieldValue, ReadError> {
        let offset = self.pos();
        let discriminator = self.i32_le()?;
        match discriminator {
            0 => Ok(FieldValue::EsEntityRef {
                schema_guid: None,
                offset,
            }),
            -1 => {
                let raw = self.take(16)?;
                let mut guid = [0_u8; 16];
                guid.copy_from_slice(raw);
                let guid_text = format_guid(guid);
                if self
                    .es_catalog
                    .is_none_or(|cat| cat.get(&guid_text).is_none())
                {
                    return Err(ReadError::Malformed(format!(
                        "ES entity schema `{guid_text}` absent from catalog"
                    )));
                }
                self.pending.push(PendingPtr {
                    token: u32::MAX,
                    class_tag: 0,
                    offset,
                    es_guid: Some(guid),
                });
                Ok(FieldValue::EsEntityRef {
                    schema_guid: Some(guid),
                    offset,
                })
            }
            other => Err(ReadError::Malformed(format!(
                "invalid ES entity discriminator {other} at {offset}"
            ))),
        }
    }

    fn read_es_entity(
        &mut self,
        raw_guid: [u8; 16],
    ) -> Result<Result<ObjData, ReadError>, CodecError> {
        let guid_text = format_guid(raw_guid);
        let Some(schema) = self.es_catalog.and_then(|cat| cat.get(&guid_text)) else {
            return Ok(Err(ReadError::Malformed(format!(
                "missing ES schema `{guid_text}`"
            ))));
        };
        let mut pairs: Vec<(Arc<str>, FieldValue)> = Vec::new();
        pairs.try_reserve_exact(schema.fields.len()).map_err(|_| {
            CodecError::Malformed("ES entity field buffer allocation failed".into())
        })?;
        for ef in &schema.fields {
            let (base, mut modifier, refs) = match ef.type_name.as_str() {
                "bool" => (1_u8, 0_u8, Vec::new()),
                "char" => (2_u8, 0_u8, Vec::new()),
                "short" => (3_u8, 0_u8, Vec::new()),
                "int" => (4_u8, 0_u8, Vec::new()),
                "int64_t" => (11_u8, 0_u8, Vec::new()),
                "float" => (6_u8, 0_u8, Vec::new()),
                "double" => (7_u8, 0_u8, Vec::new()),
                "TCHAR" => (8_u8, 0x60_u8, Vec::new()),
                other => {
                    let Some(cls) = self.schema.named(other) else {
                        return Ok(Err(ReadError::Malformed(format!(
                            "ES type `{other}` absent from schema"
                        ))));
                    };
                    (
                        14_u8,
                        0_u8,
                        vec![SchemaRef {
                            tag: cls.tag,
                            introduces_definition: false,
                        }],
                    )
                }
            };
            if ef.container_type != 0 {
                if ef.type_name == "TCHAR" {
                    return Ok(Err(ReadError::Malformed(
                        "ES TCHAR container needs explicit wrapper".into(),
                    )));
                }
                modifier = 0x50;
            }
            let synth = SchemaField {
                name: Arc::from(ef.name.as_str()),
                raw_descriptor: 0,
                base,
                modifier,
                flags: 0,
                array_count: None,
                references: refs,
                nested: None,
            };
            let val = match self.read_field(&synth, modifier, None, 1)? {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
            pairs.push((Arc::from(ef.name.as_str()), val));
        }
        pairs.sort_by(|a, b| a.0.as_ref().cmp(b.0.as_ref()));
        let keys: Arc<[Arc<str>]> = pairs.iter().map(|(k, _)| Arc::clone(k)).collect();
        let values: Box<[FieldValue]> = pairs.into_iter().map(|(_, v)| v).collect();
        Ok(Ok(ObjData { keys, values }))
    }

    fn read_class(
        &mut self,
        tag: u16,
        depth: usize,
    ) -> Result<Result<ObjData, ReadError>, CodecError> {
        if depth >= self.limits.depth {
            return Ok(Err(ReadError::BudgetExceeded(format!(
                "class recursion exceeded {}",
                self.limits.depth
            ))));
        }
        let plan = match self.schema.plan(tag) {
            Ok(p) => p,
            Err(err) => return Ok(Err(ReadError::Malformed(err.to_string()))),
        };
        let Some(room) = self.limits.depth.checked_sub(depth) else {
            return Ok(Err(ReadError::BudgetExceeded("depth underflow".into())));
        };
        if plan.lineage_len > room {
            return Ok(Err(ReadError::BudgetExceeded(
                "inheritance chain exceeds depth limit".into(),
            )));
        }
        let mut values: Vec<FieldValue> = Vec::new();
        if values.try_reserve_exact(plan.sorted_keys.len()).is_err() {
            return Ok(Err(ReadError::BudgetExceeded(
                "object field buffer allocation failed".into(),
            )));
        }
        values.extend((0..plan.sorted_keys.len()).map(|_| FieldValue::Null));
        let mut seen: Option<Vec<bool>> = if plan.has_duplicate_key {
            let mut flags = Vec::new();
            if flags.try_reserve_exact(plan.sorted_keys.len()).is_err() {
                return Ok(Err(ReadError::BudgetExceeded(
                    "object duplicate-key tracker allocation failed".into(),
                )));
            }
            flags.extend((0..plan.sorted_keys.len()).map(|_| false));
            Some(flags)
        } else {
            None
        };

        for (step_idx, step) in plan.steps.iter().enumerate() {
            let Some(cls) = self.schema.class(step.class_tag) else {
                return Ok(Err(ReadError::Malformed("missing class in plan".into())));
            };
            let Some(field) = cls.fields.get(step.field_index) else {
                return Ok(Err(ReadError::Malformed("missing field in plan".into())));
            };
            let Some(next_depth) = depth
                .checked_add(step.distance)
                .and_then(|d| d.checked_add(1))
            else {
                return Ok(Err(ReadError::BudgetExceeded("depth overflow".into())));
            };
            let val = match step.kind {
                PlanFieldKind::UnsupportedFlags => {
                    return Ok(Err(ReadError::Malformed(format!(
                        "unsupported field flags {:#x} on {}.{}",
                        field.flags, step.class_name, step.field_name
                    ))));
                }
                PlanFieldKind::ClassDefRef => {
                    // Class tag is validated as present; downstream readers ignore its value.
                    if let Err(e) = self.u16_le() {
                        return Ok(Err(e));
                    }
                    FieldValue::ClassDefRef
                }
                PlanFieldKind::EntityPointer => match self.read_entity_pointer() {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                },
                PlanFieldKind::VarSketchParams => {
                    match self.read_field(field, 0x51, field.array_count, next_depth)? {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    }
                }
                PlanFieldKind::Normal => {
                    match self.read_field(field, field.modifier, field.array_count, next_depth)? {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    }
                }
            };
            let Some(&slot) = plan.step_slots.get(step_idx) else {
                return Ok(Err(ReadError::Malformed(
                    "plan step slot out of bounds".into(),
                )));
            };
            if let Some(flags) = seen.as_mut() {
                if flags.get(slot).copied().unwrap_or(false) {
                    return Ok(Err(ReadError::Malformed(format!(
                        "ambiguous field key `{}` on {}",
                        step.key, step.class_name
                    ))));
                }
                if let Some(flag) = flags.get_mut(slot) {
                    *flag = true;
                }
            }
            if let Some(cell) = values.get_mut(slot) {
                *cell = val;
            }
        }
        Ok(Ok(ObjData {
            keys: Arc::clone(&plan.sorted_keys),
            values: values.into_boxed_slice(),
        }))
    }

    fn read_field(
        &mut self,
        field: &SchemaField,
        modifier: u8,
        array_count: Option<u32>,
        depth: usize,
    ) -> Result<Result<FieldValue, ReadError>, CodecError> {
        if depth >= self.limits.depth {
            return Ok(Err(ReadError::BudgetExceeded(format!(
                "field recursion exceeded {}",
                self.limits.depth
            ))));
        }
        if self.values >= self.limits.values {
            return Ok(Err(ReadError::BudgetExceeded(format!(
                "value count exceeded {}",
                self.limits.values
            ))));
        }
        let Some(next_values) = self.values.checked_add(1) else {
            return Ok(Err(ReadError::BudgetExceeded(
                "value count overflow".into(),
            )));
        };
        self.values = next_values;
        if let Some(ctx) = self.ctx {
            if self.values >= self.next_value_charge {
                let Some(rem) = self
                    .limits
                    .values
                    .checked_sub(self.values)
                    .and_then(|d| d.checked_add(1))
                else {
                    return Ok(Err(ReadError::BudgetExceeded(
                        "value count overflow".into(),
                    )));
                };
                let batch = VALUE_CHARGE_BATCH.min(rem);
                let batch_bytes = batch
                    .checked_mul(std::mem::size_of::<FieldValue>())
                    .ok_or_else(|| CodecError::Malformed("graph value charge overflow".into()))?;
                ctx.admit_optional(u64_from_index(batch_bytes), 0, "decode Revit graph values")?;
                let Some(next_charge) = self.values.checked_add(VALUE_CHARGE_BATCH) else {
                    return Ok(Err(ReadError::BudgetExceeded(
                        "value charge overflow".into(),
                    )));
                };
                self.next_value_charge = next_charge;
            }
        }

        match modifier {
            // Modifiers 1/2/4 are owning pointers with class tag; modifier 3 is
            // a token-only external/backreference pointer.
            1..=4 if field.base == 14 => Ok(self.read_pointer(modifier == 3)),
            0x60 if field.base == 8 => {
                let units_u32 = match self.u32_le() {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                };
                let Ok(units) = usize::try_from(units_u32) else {
                    return Ok(Err(ReadError::Malformed("string length overflow".into())));
                };
                if units > MAX_STRING_UNITS {
                    return Ok(Err(ReadError::BudgetExceeded(format!(
                        "string length {units} exceeds cap {MAX_STRING_UNITS}"
                    ))));
                }
                let Some(byte_len) = units.checked_mul(2) else {
                    return Ok(Err(ReadError::Malformed(
                        "string byte length overflow".into(),
                    )));
                };
                let ctx = self.ctx;
                let raw = match self.take(byte_len) {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                };
                let text = match ctx {
                    Some(ctx) => ctx.utf16le_kept(raw),
                    None => match utf16le(raw) {
                        Some(text) => text,
                        None => {
                            return Ok(Err(ReadError::Malformed(
                                "invalid UTF-16LE string sequence".into(),
                            )));
                        }
                    },
                };
                Ok(Ok(FieldValue::Str(Arc::from(text))))
            }
            0x10 | 0x11 | 0x12 | 0x13 | 0x50 | 0x51 | 0x52 | 0x53 | 0x54 => {
                let count = if modifier < 0x50 {
                    let Some(c) = array_count else {
                        return Ok(Err(ReadError::Malformed(
                            "fixed array missing schema count".into(),
                        )));
                    };
                    c
                } else {
                    match self.u32_le() {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    }
                };
                let elem_mod = modifier & 0x0f;
                if elem_mod == 0 && field.base == 2 {
                    if count > MAX_BYTE_ARRAY_BYTES {
                        return Ok(Err(ReadError::BudgetExceeded(format!(
                            "byte array length {count} exceeds cap {MAX_BYTE_ARRAY_BYTES}"
                        ))));
                    }
                    let Ok(count_usize) = usize::try_from(count) else {
                        return Ok(Err(ReadError::Malformed(
                            "byte array count overflow".into(),
                        )));
                    };
                    let raw = match self.take(count_usize) {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    };
                    return Ok(Ok(FieldValue::Bytes(raw.to_vec().into_boxed_slice())));
                }
                if count > MAX_CONTAINER_ITEMS {
                    return Ok(Err(ReadError::BudgetExceeded(format!(
                        "container count {count} exceeds cap {MAX_CONTAINER_ITEMS}"
                    ))));
                }
                let Ok(count_usize) = usize::try_from(count) else {
                    return Ok(Err(ReadError::Malformed("container count overflow".into())));
                };
                let mut items = Vec::new();
                let Some(next_depth) = depth.checked_add(1) else {
                    return Ok(Err(ReadError::BudgetExceeded(
                        "object recursion depth overflow".into(),
                    )));
                };
                for _ in 0..count_usize {
                    match self.read_field(field, elem_mod, None, next_depth)? {
                        Ok(v) => items.push(v),
                        Err(e) => return Ok(Err(e)),
                    }
                }
                Ok(Ok(FieldValue::Array(items.into_boxed_slice())))
            }
            0 => match field.base {
                1 => {
                    let b = match self.take(1) {
                        Ok(v) => match v.first().copied() {
                            Some(b) => b,
                            None => return Ok(Err(ReadError::Truncated("truncated bool".into()))),
                        },
                        Err(e) => return Ok(Err(e)),
                    };
                    if b > 1 {
                        return Ok(Err(ReadError::Malformed(format!("invalid bool byte {b}"))));
                    }
                    Ok(Ok(FieldValue::Bool(b != 0)))
                }
                2 => match self.take(1) {
                    Ok(v) => match v.first().copied() {
                        Some(b) => Ok(Ok(FieldValue::Char(b))),
                        None => Ok(Err(ReadError::Truncated("truncated char".into()))),
                    },
                    Err(e) => Ok(Err(e)),
                },
                3 => Ok(self.i16_le().map(FieldValue::I16)),
                4 => Ok(self.i32_le().map(FieldValue::I32)),
                5 => Ok(self.u32_le().map(FieldValue::U32)),
                6 => Ok(self.f32_le().map(FieldValue::F32)),
                7 => Ok(self.f64_le().map(FieldValue::F64)),
                9 => {
                    let raw = match self.take(16) {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    };
                    let mut guid = [0_u8; 16];
                    guid.copy_from_slice(raw);
                    Ok(Ok(FieldValue::Guid(guid)))
                }
                11 => Ok(self.i64_le().map(FieldValue::I64)),
                13 => {
                    let Some(inner) = field.nested.as_deref() else {
                        return Ok(Err(ReadError::Malformed(
                            "missing nested schema field".into(),
                        )));
                    };
                    let Some(next_depth) = depth.checked_add(1) else {
                        return Ok(Err(ReadError::BudgetExceeded(
                            "object recursion depth overflow".into(),
                        )));
                    };
                    self.read_field(inner, inner.modifier, inner.array_count, next_depth)
                }
                14 => {
                    if field.references.len() != 1 {
                        return Ok(Err(ReadError::Malformed(
                            "inline object requires exactly one class reference".into(),
                        )));
                    }
                    let Some(next_depth) = depth.checked_add(1) else {
                        return Ok(Err(ReadError::BudgetExceeded(
                            "object recursion depth overflow".into(),
                        )));
                    };
                    let Some(first_ref) = field.references.first() else {
                        return Ok(Err(ReadError::Malformed(
                            "inline object requires exactly one class reference".into(),
                        )));
                    };
                    match self.read_class(first_ref.tag, next_depth)? {
                        Ok(o) => Ok(Ok(FieldValue::Object(Box::new(o)))),
                        Err(e) => Ok(Err(e)),
                    }
                }
                other => Ok(Err(ReadError::Malformed(format!(
                    "unsupported scalar base type {other}"
                )))),
            },
            other => Ok(Err(ReadError::Malformed(format!(
                "unsupported field modifier {other:#x} for base {}",
                field.base
            )))),
        }
    }
}
