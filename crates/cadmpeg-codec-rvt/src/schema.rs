// SPDX-License-Identifier: Apache-2.0
//! Forward-only parser for the `Formats/Latest` binary class schema.
//!
//! Each class receives a sequential serialization tag starting at `12`. Field
//! names and per-class decoding plans are interned with `Arc` so element graph
//! decoding shares names across all records in the document.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

/// Serialization tag assigned to the first class definition in `Formats/Latest`.
pub(crate) const FIRST_CLASS_TAG: u16 = 12;

// resource-cap: MAX_SCHEMA_BYTES = 2
const MAX_SCHEMA_BYTES: usize = 64 * 1024 * 1024;
// resource-cap: MAX_SCHEMA_CLASSES = 2
const MAX_SCHEMA_CLASSES: usize = 32_756;
// resource-cap: MAX_SCHEMA_FIELDS = 2
const MAX_SCHEMA_FIELDS: usize = 200_000;
// resource-cap: MAX_SCHEMA_REFS = 2
const MAX_SCHEMA_REFS: usize = 1_000_000;
// resource-cap: MAX_SCHEMA_NAME_BYTES = 2
const MAX_SCHEMA_NAME_BYTES: usize = 4_096;
// resource-cap: MAX_SCHEMA_DEPTH = 2
const MAX_SCHEMA_DEPTH: usize = 128;
// resource-cap: MAX_SCHEMA_FIELD_DEPTH = 2
const MAX_SCHEMA_FIELD_DEPTH: usize = 64;
// resource-cap: MAX_SCHEMA_TOTAL_DEPTH = 2
const MAX_SCHEMA_TOTAL_DEPTH: usize = 128;
// resource-cap: MAX_SCHEMA_ARRAY_COUNT = 2
const MAX_SCHEMA_ARRAY_COUNT: u32 = 1_000_000;
// resource-cap: MAX_SCHEMA_GUID_ENTRIES = 2
const MAX_SCHEMA_GUID_ENTRIES: u32 = 1_000_000;

/// Schema error produced when `Formats/Latest` is malformed or exceeds bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaError(pub(crate) String);

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One schema class reference (tag with inline-definition flag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SchemaRef {
    pub(crate) tag: u16,
    pub(crate) introduces_definition: bool,
}

/// One field descriptor declared by a [`SchemaClass`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaField {
    pub(crate) name: Arc<str>,
    pub(crate) raw_descriptor: u32,
    pub(crate) base: u8,
    pub(crate) modifier: u8,
    pub(crate) flags: u16,
    pub(crate) array_count: Option<u32>,
    pub(crate) references: Vec<SchemaRef>,
    pub(crate) nested: Option<Box<SchemaField>>,
}

/// One class declaration in `Formats/Latest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaClass {
    pub(crate) tag: u16,
    pub(crate) name: Arc<str>,
    pub(crate) parent_tag: u16,
    pub(crate) version: u32,
    pub(crate) fields: Vec<SchemaField>,
    pub(crate) guid_count: u32,
}

/// Precomputed decoding strategy for a field in a [`ClassPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanFieldKind {
    Normal,
    ClassDefRef,
    EntityPointer,
    VarSketchParams,
    UnsupportedFlags,
}

/// One field step in base-first linearized decoding order.
#[derive(Debug, Clone)]
pub(crate) struct PlanField {
    pub(crate) class_tag: u16,
    pub(crate) class_name: Arc<str>,
    pub(crate) field_index: usize,
    pub(crate) field_name: Arc<str>,
    pub(crate) key: Arc<str>,
    pub(crate) kind: PlanFieldKind,
    pub(crate) distance: usize,
}

/// Cached, linearized inheritance and field plan for one class tag.
#[derive(Debug)]
pub(crate) struct ClassPlan {
    pub(crate) lineage_len: usize,
    /// Keys in sorted order matching `ObjData::values` slots.
    pub(crate) sorted_keys: Arc<[Arc<str>]>,
    /// Map from `PlanField` index to slot index in `sorted_keys`.
    pub(crate) step_slots: Box<[usize]>,
    pub(crate) steps: Box<[PlanField]>,
    pub(crate) has_duplicate_key: bool,
}

type PlanSlot = OnceLock<Result<Box<ClassPlan>, SchemaError>>;

/// Parsed `Formats/Latest` class schema with lazily cached class plans.
pub(crate) struct Schema {
    pub(crate) classes: Vec<SchemaClass>,
    pub(crate) guid_lists: bool,
    by_name: HashMap<Arc<str>, usize>,
    plans: Box<[PlanSlot]>,
}

impl std::fmt::Debug for Schema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Schema")
            .field("class_count", &self.classes.len())
            .field("guid_lists", &self.guid_lists)
            .field("by_name_count", &self.by_name.len())
            .field("plan_count", &self.plans.len())
            .finish()
    }
}

impl Schema {
    /// Looks up a class by its serialization tag.
    #[inline]
    pub(crate) fn class(&self, tag: u16) -> Option<&SchemaClass> {
        let idx = usize::from(tag.checked_sub(FIRST_CLASS_TAG)?);
        self.classes.get(idx)
    }

    /// Looks up the first class declared with `name`.
    #[inline]
    pub(crate) fn named(&self, name: &str) -> Option<&SchemaClass> {
        let &idx = self.by_name.get(name)?;
        self.classes.get(idx)
    }

    /// Returns the cached base-first decoding plan for `tag`.
    pub(crate) fn plan(&self, tag: u16) -> Result<&ClassPlan, SchemaError> {
        let idx = usize::from(
            tag.checked_sub(FIRST_CLASS_TAG)
                .ok_or_else(|| SchemaError(format!("class tag {tag} below first tag")))?,
        );
        let slot = self
            .plans
            .get(idx)
            .ok_or_else(|| SchemaError(format!("unknown class tag {tag}")))?;
        match slot.get_or_init(|| self.build_plan(tag)) {
            Ok(plan) => Ok(plan.as_ref()),
            Err(err) => Err(err.clone()),
        }
    }

    fn build_plan(&self, tag: u16) -> Result<Box<ClassPlan>, SchemaError> {
        let mut lineage = Vec::new();
        let mut current = tag;
        loop {
            if lineage.len() >= MAX_SCHEMA_DEPTH {
                return Err(SchemaError(format!(
                    "inheritance depth exceeded for class tag {tag}"
                )));
            }
            let cls = self
                .class(current)
                .ok_or_else(|| SchemaError(format!("unknown ancestor class tag {current}")))?;
            if lineage.iter().any(|c: &&SchemaClass| c.tag == cls.tag) {
                return Err(SchemaError(format!(
                    "inheritance cycle involving class `{}` (tag {})",
                    cls.name, cls.tag
                )));
            }
            lineage.push(cls);
            if cls.parent_tag < FIRST_CLASS_TAG {
                break;
            }
            current = cls.parent_tag;
        }

        let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for cls in &lineage {
            for field in &cls.fields {
                if field.flags & 2 == 0 {
                    let count = name_counts.entry(field.name.as_ref()).or_insert(0);
                    *count = (*count).checked_add(1).unwrap_or(*count);
                }
            }
        }

        let mut steps = Vec::new();
        for (distance, cls) in lineage.iter().enumerate().rev() {
            for (field_index, field) in cls.fields.iter().enumerate() {
                // Bit 1 (0x02) marks runtime-only fields absent from serialized records.
                if field.flags & 2 != 0 {
                    continue;
                }
                let is_shadowed = name_counts
                    .get(field.name.as_ref())
                    .is_some_and(|&count| count > 1);
                let key: Arc<str> = if is_shadowed {
                    Arc::from(format!("{}::{}", cls.name, field.name))
                } else {
                    Arc::clone(&field.name)
                };
                let is = |of: &str, name: &str, base: u8, modifier: u8| {
                    cls.name.as_ref() == of
                        && field.name.as_ref() == name
                        && field.base == base
                        && field.modifier == modifier
                };
                let kind =
                    if field.flags != 0 && !(is("VarExpr", "m_refCt", 4, 0) && field.flags == 4) {
                        PlanFieldKind::UnsupportedFlags
                    } else if is("ClassDefinitionRef", "m_ref", 10, 0) {
                        PlanFieldKind::ClassDefRef
                    } else if is("ESEntity", "m_blob", 14, 1) {
                        PlanFieldKind::EntityPointer
                    } else if is("VarSketchObj", "m_params", 14, 0x54) {
                        PlanFieldKind::VarSketchParams
                    } else {
                        PlanFieldKind::Normal
                    };
                steps.push(PlanField {
                    class_tag: cls.tag,
                    class_name: Arc::clone(&cls.name),
                    field_index,
                    field_name: Arc::clone(&field.name),
                    key,
                    kind,
                    distance,
                });
            }
        }

        let mut sorted_keys: Vec<Arc<str>> = steps.iter().map(|s| Arc::clone(&s.key)).collect();
        let total = sorted_keys.len();
        sorted_keys.sort_by(|a, b| a.as_ref().cmp(b.as_ref()));
        sorted_keys.dedup_by(|a, b| a.as_ref() == b.as_ref());
        let has_duplicate_key = sorted_keys.len() != total;
        let step_slots: Box<[usize]> = steps
            .iter()
            .map(|s| {
                sorted_keys
                    .binary_search_by(|k| k.as_ref().cmp(s.key.as_ref()))
                    .ok()
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| SchemaError("plan key missing from sorted table".into()))?
            .into_boxed_slice();

        Ok(Box::new(ClassPlan {
            lineage_len: lineage.len(),
            sorted_keys: Arc::from(sorted_keys),
            step_slots,
            steps: steps.into_boxed_slice(),
            has_duplicate_key,
        }))
    }
}

/// Parses an inflated `Formats/Latest` stream. Tries GUID-list format (2014+)
/// first, then falls back to pre-2014 format without per-class GUID lists.
pub(crate) fn parse(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
) -> Result<Result<Schema, SchemaError>, CodecError> {
    if bytes.len() > MAX_SCHEMA_BYTES {
        return Ok(Err(SchemaError(format!(
            "schema size {} exceeds cap {MAX_SCHEMA_BYTES}",
            bytes.len()
        ))));
    }
    if let Some(ctx) = ctx {
        ctx.admit_optional(u64_from_index(bytes.len()), 0, "parse Revit schema")?;
    }
    match parse_with(ctx, bytes, true)? {
        Ok(schema) => Ok(Ok(schema)),
        Err(first_err) => match parse_with(ctx, bytes, false)? {
            Ok(schema) => Ok(Ok(schema)),
            Err(_) => Ok(Err(first_err)),
        },
    }
}

fn parse_with(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    guid_lists: bool,
) -> Result<Result<Schema, SchemaError>, CodecError> {
    let mut parser = Parser {
        ctx,
        view: View::over_retained(bytes),
        classes: Vec::new(),
        refs: 0,
        fields: 0,
        def_depth: 0,
        total_depth: 0,
        guid_lists,
    };
    while parser.view.unread().len() > 8 {
        if let Err(err) = parser.parse_definition()? {
            return Ok(Err(err));
        }
    }
    let Some(tail) = parser.view.take(8) else {
        return Ok(Err(SchemaError("truncated schema terminator".into())));
    };
    if tail != [0_u8; 8] || !parser.view.unread().is_empty() {
        let Some(term_off) = parser.view.read_len().checked_sub(8) else {
            return Ok(Err(SchemaError("unexpected schema terminator".into())));
        };
        return Ok(Err(SchemaError(format!(
            "unexpected schema terminator at {term_off:#x}"
        ))));
    }
    let n = parser.classes.len();
    let mut classes = Vec::new();
    classes
        .try_reserve_exact(n)
        .map_err(|_| CodecError::Malformed("schema class table allocation failed".into()))?;
    let mut by_name = HashMap::new();
    by_name
        .try_reserve(n)
        .map_err(|_| CodecError::Malformed("schema name index allocation failed".into()))?;
    for (idx, maybe_cls) in parser.classes.into_iter().enumerate() {
        let Some(cls) = maybe_cls else {
            return Ok(Err(SchemaError("incomplete class definition".into())));
        };
        by_name.entry(Arc::clone(&cls.name)).or_insert(idx);
        classes.push(cls);
    }
    let mut plans_vec = Vec::new();
    plans_vec
        .try_reserve_exact(classes.len())
        .map_err(|_| CodecError::Malformed("schema plan table allocation failed".into()))?;
    plans_vec.extend((0..classes.len()).map(|_| OnceLock::new()));
    Ok(Ok(Schema {
        classes,
        guid_lists,
        by_name,
        plans: plans_vec.into_boxed_slice(),
    }))
}

struct Parser<'a, 'c> {
    ctx: Option<&'a DecodeContext<'c>>,
    view: View<'a>,
    classes: Vec<Option<SchemaClass>>,
    refs: usize,
    fields: usize,
    def_depth: usize,
    total_depth: usize,
    guid_lists: bool,
}

impl Parser<'_, '_> {
    fn u16(&mut self) -> Result<u16, SchemaError> {
        self.view
            .u16_le()
            .ok_or_else(|| SchemaError(format!("truncated u16 at {:#x}", self.view.read_len())))
    }

    fn u32(&mut self) -> Result<u32, SchemaError> {
        self.view
            .u32_le()
            .ok_or_else(|| SchemaError(format!("truncated u32 at {:#x}", self.view.read_len())))
    }

    fn name(&mut self, len: usize) -> Result<Arc<str>, SchemaError> {
        if !(1..=MAX_SCHEMA_NAME_BYTES).contains(&len) {
            return Err(SchemaError(format!(
                "invalid schema name length {len} at {:#x}",
                self.view.read_len()
            )));
        }
        let raw = self.view.take(len).ok_or_else(|| {
            SchemaError(format!(
                "truncated schema name of {len} bytes at {:#x}",
                self.view.read_len()
            ))
        })?;
        let text = std::str::from_utf8(raw).map_err(|_| {
            SchemaError(format!(
                "non-UTF-8 schema name at {:#x}",
                self.view.read_len()
            ))
        })?;
        if raw.iter().any(|&b| b < 0x20 || b == 0x7f) {
            return Err(SchemaError(format!(
                "control character in schema name at {:#x}",
                self.view.read_len()
            )));
        }
        Ok(Arc::from(text))
    }

    fn parse_ref(&mut self) -> Result<Result<SchemaRef, SchemaError>, CodecError> {
        if self.refs >= MAX_SCHEMA_REFS {
            return Ok(Err(SchemaError("schema reference limit exceeded".into())));
        }
        let Some(next_refs) = self.refs.checked_add(1) else {
            return Ok(Err(SchemaError("schema reference limit exceeded".into())));
        };
        self.refs = next_refs;
        let at = self.view.read_len();
        let raw = match self.u16() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let tag = raw & 0x7fff;
        let introduces_definition = raw & 0x8000 != 0;
        let Some(expected_next) = usize::from(FIRST_CLASS_TAG).checked_add(self.classes.len())
        else {
            return Ok(Err(SchemaError("schema class tag overflow".into())));
        };
        if introduces_definition {
            if usize::from(tag) != expected_next {
                return Ok(Err(SchemaError(format!(
                    "nonsequential inline tag {tag} at {at:#x} (expected {expected_next})"
                ))));
            }
            if let Err(e) = self.parse_definition()? {
                return Ok(Err(e));
            }
        } else if usize::from(tag) >= expected_next {
            return Ok(Err(SchemaError(format!(
                "forward or unknown schema reference {tag} at {at:#x}"
            ))));
        }
        Ok(Ok(SchemaRef {
            tag,
            introduces_definition,
        }))
    }

    fn parse_field(
        &mut self,
        depth: usize,
    ) -> Result<Result<SchemaField, SchemaError>, CodecError> {
        if depth > MAX_SCHEMA_FIELD_DEPTH
            || self.total_depth >= MAX_SCHEMA_TOTAL_DEPTH
            || self.fields >= MAX_SCHEMA_FIELDS
        {
            return Ok(Err(SchemaError(
                "schema field depth or count limit exceeded".into(),
            )));
        }
        let Some(next_total_depth) = self.total_depth.checked_add(1) else {
            return Ok(Err(SchemaError(
                "schema field depth or count limit exceeded".into(),
            )));
        };
        self.total_depth = next_total_depth;
        let res = self.parse_field_inner(depth);
        self.total_depth = self
            .total_depth
            .checked_sub(1)
            .ok_or_else(|| CodecError::Malformed("schema field depth underflow".into()))?;
        res
    }

    fn parse_field_inner(
        &mut self,
        depth: usize,
    ) -> Result<Result<SchemaField, SchemaError>, CodecError> {
        let Some(next_fields) = self.fields.checked_add(1) else {
            return Ok(Err(SchemaError(
                "schema field depth or count limit exceeded".into(),
            )));
        };
        self.fields = next_fields;
        if let Some(ctx) = self.ctx {
            ctx.admit_optional(
                u64_from_index(std::mem::size_of::<SchemaField>()),
                0,
                "parse Revit schema field",
            )?;
        }
        let name_len_u32 = match self.u32() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let Ok(name_len) = usize::try_from(name_len_u32) else {
            return Ok(Err(SchemaError("schema field name length overflow".into())));
        };
        let name = match self.name(name_len) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let desc_at = self.view.read_len();
        let raw_descriptor = match self.u32() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let base = u8::try_from(raw_descriptor & 0xff).unwrap_or(0);
        let modifier = u8::try_from((raw_descriptor >> 8) & 0xff).unwrap_or(0);
        let flags = u16::try_from((raw_descriptor >> 16) & 0xffff).unwrap_or(0);
        let valid_mod = matches!(
            modifier,
            0 | 1 | 2 | 3 | 4 | 16 | 17 | 18 | 19 | 80 | 81 | 82 | 83 | 84 | 96
        );
        if !(1..=14).contains(&base) || !valid_mod {
            return Ok(Err(SchemaError(format!(
                "unsupported schema descriptor {raw_descriptor:#010x} at {desc_at:#x}"
            ))));
        }
        let array_count = if (16..=19).contains(&modifier) {
            let count = match self.u32() {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
            if count == 0 || count > MAX_SCHEMA_ARRAY_COUNT {
                return Ok(Err(SchemaError(format!(
                    "invalid schema array count {count} at {:#x}",
                    self.view.read_len()
                ))));
            }
            Some(count)
        } else {
            None
        };
        let mut references = Vec::new();
        if base == 14 && matches!(modifier, 0 | 16 | 80) {
            match self.parse_ref()? {
                Ok(r) => references.push(r),
                Err(e) => return Ok(Err(e)),
            }
        }
        let nested = if base == 13 {
            let Some(next_depth) = depth.checked_add(1) else {
                return Ok(Err(SchemaError(
                    "schema field depth or count limit exceeded".into(),
                )));
            };
            let inner = match self.parse_field(next_depth)? {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
            references.extend(inner.references.iter().copied());
            if !inner.references.is_empty() {
                for _ in 1..array_count.unwrap_or(1) {
                    for expected in &inner.references {
                        let actual = match self.parse_ref()? {
                            Ok(r) => r,
                            Err(e) => return Ok(Err(e)),
                        };
                        if actual.tag != expected.tag {
                            return Ok(Err(SchemaError(format!(
                                "composite repeated reference mismatch: {} != {}",
                                actual.tag, expected.tag
                            ))));
                        }
                        references.push(actual);
                    }
                }
                if array_count.is_none() && inner.base == 14 && inner.array_count.is_some() {
                    for expected in &inner.references {
                        let actual = match self.parse_ref()? {
                            Ok(r) => r,
                            Err(e) => return Ok(Err(e)),
                        };
                        if actual.tag != expected.tag {
                            return Ok(Err(SchemaError(format!(
                                "composite trailing reference mismatch: {} != {}",
                                actual.tag, expected.tag
                            ))));
                        }
                        references.push(actual);
                    }
                }
            }
            Some(Box::new(inner))
        } else {
            None
        };
        Ok(Ok(SchemaField {
            name,
            raw_descriptor,
            base,
            modifier,
            flags,
            array_count,
            references,
            nested,
        }))
    }

    fn parse_definition(&mut self) -> Result<Result<(), SchemaError>, CodecError> {
        if self.def_depth >= MAX_SCHEMA_DEPTH
            || self.total_depth >= MAX_SCHEMA_TOTAL_DEPTH
            || self.classes.len() >= MAX_SCHEMA_CLASSES
        {
            return Ok(Err(SchemaError(
                "schema definition depth or count limit exceeded".into(),
            )));
        }
        let (Some(next_def_depth), Some(next_total_depth)) = (
            self.def_depth.checked_add(1),
            self.total_depth.checked_add(1),
        ) else {
            return Ok(Err(SchemaError(
                "schema definition depth or count limit exceeded".into(),
            )));
        };
        self.def_depth = next_def_depth;
        self.total_depth = next_total_depth;
        let res = self.parse_definition_inner();
        self.total_depth = self
            .total_depth
            .checked_sub(1)
            .ok_or_else(|| CodecError::Malformed("schema total depth underflow".into()))?;
        self.def_depth = self
            .def_depth
            .checked_sub(1)
            .ok_or_else(|| CodecError::Malformed("schema definition depth underflow".into()))?;
        res
    }

    fn parse_definition_inner(&mut self) -> Result<Result<(), SchemaError>, CodecError> {
        let at = self.view.read_len();
        let pad = match self.u16() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        if pad != 0 {
            return Ok(Err(SchemaError(format!(
                "nonzero schema definition pad at {at:#x}"
            ))));
        }
        let name_len = match self.u16() {
            Ok(v) => usize::from(v),
            Err(e) => return Ok(Err(e)),
        };
        let name = match self.name(name_len) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        if let Some(ctx) = self.ctx {
            ctx.admit_optional(
                u64_from_index(std::mem::size_of::<SchemaClass>()),
                1,
                "parse Revit schema class",
            )?;
        }
        let ordinal = self.classes.len();
        let Ok(ordinal_u16) = u16::try_from(ordinal) else {
            return Ok(Err(SchemaError("schema class tag overflow".into())));
        };
        let Some(tag) = FIRST_CLASS_TAG.checked_add(ordinal_u16) else {
            return Ok(Err(SchemaError("schema class tag overflow".into())));
        };
        self.classes.push(None);

        let parent_ref = match self.parse_ref()? {
            Ok(r) => r,
            Err(e) => return Ok(Err(e)),
        };
        if parent_ref.tag == tag {
            return Ok(Err(SchemaError(format!(
                "schema class `{name}` (tag {tag}) inherits from itself"
            ))));
        }
        let version = match self.u32() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let fc_u32 = match self.u32() {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let Ok(field_count) = usize::try_from(fc_u32) else {
            return Ok(Err(SchemaError("schema field count overflow".into())));
        };
        if field_count > MAX_SCHEMA_FIELDS {
            return Ok(Err(SchemaError(format!(
                "schema field count {field_count} exceeds limit"
            ))));
        }
        let mut fields = Vec::new();
        for _ in 0..field_count {
            match self.parse_field(0)? {
                Ok(f) => fields.push(f),
                Err(e) => return Ok(Err(e)),
            }
        }
        let guid_count = if self.guid_lists {
            match self.u32() {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            }
        } else {
            0
        };
        if guid_count > MAX_SCHEMA_GUID_ENTRIES {
            return Ok(Err(SchemaError(format!(
                "schema GUID count {guid_count} exceeds limit"
            ))));
        }
        let Some(guid_bytes) = usize::try_from(guid_count)
            .ok()
            .and_then(|c| c.checked_mul(16))
        else {
            return Ok(Err(SchemaError("schema GUID byte length overflow".into())));
        };
        if self.view.take(guid_bytes).is_none() {
            return Ok(Err(SchemaError("truncated schema GUID table".into())));
        }
        let Some(slot) = self.classes.get_mut(ordinal) else {
            return Ok(Err(SchemaError("schema class ordinal out of range".into())));
        };
        *slot = Some(SchemaClass {
            tag,
            name,
            parent_tag: parent_ref.tag,
            version,
            fields,
            guid_count,
        });
        Ok(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::SchemaBuilder;

    fn class_header(name: &str, raw_parent: u16, field_count: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&raw_parent.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&field_count.to_le_bytes());
        out
    }

    #[test]
    fn rejects_self_base_inheritance_during_parse() {
        let mut buf = class_header("SelfBase", FIRST_CLASS_TAG, 0);
        buf.extend_from_slice(&0_u32.to_le_bytes()); // guid_count
        buf.extend_from_slice(&[0_u8; 8]);
        let err = parse(None, &buf).unwrap().unwrap_err();
        assert!(err.0.contains("inherits from itself"), "got {err}");
    }

    #[test]
    fn rejects_deep_inline_nesting_without_overflowing_stack() {
        let depth = MAX_SCHEMA_TOTAL_DEPTH + 16;
        let mut buf = Vec::new();
        for i in 0..depth {
            let name = format!("N{i}");
            buf.extend_from_slice(&class_header(&name, 0, 1));
            buf.extend_from_slice(&3_u32.to_le_bytes());
            buf.extend_from_slice(b"m_c");
            buf.extend_from_slice(&14_u32.to_le_bytes());
            let child_tag = FIRST_CLASS_TAG + u16::try_from(i + 1).unwrap();
            buf.extend_from_slice(&(child_tag | 0x8000).to_le_bytes());
        }
        buf.extend_from_slice(&class_header("Leaf", 0, 0));
        buf.extend_from_slice(&0_u32.to_le_bytes());
        for _ in 0..depth {
            buf.extend_from_slice(&0_u32.to_le_bytes());
        }
        buf.extend_from_slice(&[0_u8; 8]);
        let err = parse(None, &buf).unwrap().unwrap_err();
        assert!(err.0.contains("depth"), "got {err}");
    }

    #[test]
    fn rejects_control_characters_in_class_and_field_names() {
        for bad in ["Bad\x00Name", "Bad\x07Name", "Bad\x7fName"] {
            let mut buf = class_header(bad, 0, 0);
            buf.extend_from_slice(&0_u32.to_le_bytes());
            buf.extend_from_slice(&[0_u8; 8]);
            assert!(parse(None, &buf).unwrap().is_err(), "accepted {bad:?}");
        }
        let mut buf = class_header("Ok", 0, 1);
        let fname = b"m_\x00bad";
        buf.extend_from_slice(&u32::try_from(fname.len()).unwrap().to_le_bytes());
        buf.extend_from_slice(fname);
        buf.extend_from_slice(&4_u32.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&[0_u8; 8]);
        assert!(parse(None, &buf).unwrap().is_err());
    }

    #[test]
    fn composite_fixed_array_with_no_refs_completes_without_ref_loop() {
        let mut buf = class_header("Comp", 0, 1);
        buf.extend_from_slice(&3_u32.to_le_bytes());
        buf.extend_from_slice(b"m_a");
        buf.extend_from_slice(&(0x0d_u32 | (0x10_u32 << 8)).to_le_bytes());
        buf.extend_from_slice(&MAX_SCHEMA_ARRAY_COUNT.to_le_bytes());
        buf.extend_from_slice(&2_u32.to_le_bytes());
        buf.extend_from_slice(b"in");
        buf.extend_from_slice(&4_u32.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&[0_u8; 8]);
        assert!(parse(None, &buf).unwrap().is_ok());
    }

    #[test]
    fn schema_parse_charges_decode_budget_before_allocating() {
        let mut sb = SchemaBuilder::new(true);
        for i in 0..8 {
            sb.add_class(&format!("C{i}"), 0, &[("m_v", 4, None)]);
        }
        let raw = sb.finish();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::default();
        policy.limits.max_retained_bytes = 32;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let err = parse(Some(&ctx), &raw).expect_err("budget refusal");
        assert!(matches!(err, CodecError::ResourceLimit(_)), "got {err:?}");
    }

    #[test]
    fn unresolved_modifier_0x14_is_rejected_by_schema_and_reader() {
        let mut buf = class_header("Mod20", 0, 1);
        buf.extend_from_slice(&3_u32.to_le_bytes());
        buf.extend_from_slice(b"m_a");
        buf.extend_from_slice(&(0x04_u32 | (0x14_u32 << 8)).to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes());
        buf.extend_from_slice(&[0_u8; 8]);
        let err = parse(None, &buf).unwrap().unwrap_err();
        assert!(err.0.contains("unsupported schema descriptor"), "got {err}");

        let mut sb = SchemaBuilder::new(true);
        let tag = sb.add_class("Mod20", 0, &[("m_a", 4, None)]);
        let valid_raw = sb.finish();
        let mut schema = parse(None, &valid_raw).unwrap().unwrap();
        schema.classes[0].fields[0].modifier = 0x14;
        schema.classes[0].fields[0].array_count = Some(2);

        let mut body = Vec::new();
        body.extend_from_slice(&tag.to_le_bytes());
        body.extend_from_slice(&1_i32.to_le_bytes());
        body.extend_from_slice(&2_i32.to_le_bytes());
        let read_err = crate::reader::decode_graph(
            None,
            &body,
            &schema,
            None,
            &crate::reader::GraphLimits::default(),
        )
        .unwrap()
        .unwrap_err();
        assert!(
            read_err.to_string().contains("unsupported field modifier"),
            "got {read_err}"
        );
    }
}
