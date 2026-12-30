// SPDX-License-Identifier: Apache-2.0
//! The partial forms of a record that names a lost record (§3.3).
//!
//! A record is rewritten through its JSON, typed by the CADIR schema: a pick
//! of a lost record is `Native` (§5.8), an expression that names one is
//! `Source` with no tokens (§5.13), a procedural definition on one is
//! `Unknown`, a curve or surface carrier that names one follows the
//! carrier's own rule (`CurveGeometry::release`), a name that names one
//! leaves its entry's native name alone (§5.7), and a collection whose order
//! carries no meaning loses the member that names one. A record whose type
//! has the mark `unstated` loses each list entry and each optional value that
//! names one, and is marked. A value that is one arm of several needs what it
//! holds, so the mark covers nothing inside it.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value};

use crate::design::expr::{ExpressionDialect, Neutral};
use crate::design::selection::{Members, PickTarget, Picked, Unordered};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, SurfaceGeometry};
use crate::identity_hash::FastBuildHasher;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;
type NodeId = usize;

const TYPE_NULL: u8 = 1 << 0;
const TYPE_BOOL: u8 = 1 << 1;
const TYPE_NUMBER: u8 = 1 << 2;
const TYPE_STRING: u8 = 1 << 3;
const TYPE_ARRAY: u8 = 1 << 4;
const TYPE_OBJECT: u8 = 1 << 5;
const TYPE_ANY: u8 = TYPE_NULL | TYPE_BOOL | TYPE_NUMBER | TYPE_STRING | TYPE_ARRAY | TYPE_OBJECT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecialKind {
    None,
    Identity,
    Topology,
    Picked,
    Expression,
    ProceduralCurve,
    ProceduralSurface,
    CurveGeometry,
    SurfaceGeometry,
    NameEntry,
    UnorderedMembers,
    OrderedMembers,
    NameTable,
    UnorderedPicks,
}

impl SpecialKind {
    fn from_def_name(name: &str) -> Self {
        if name == IDENTITY {
            return Self::Identity;
        }
        if name == TOPOLOGY {
            return Self::Topology;
        }
        if name == UNORDERED_PICKS {
            return Self::UnorderedPicks;
        }
        match family(name) {
            PICKED => Self::Picked,
            EXPRESSION => Self::Expression,
            PROCEDURAL_CURVE => Self::ProceduralCurve,
            PROCEDURAL_SURFACE => Self::ProceduralSurface,
            CURVE_GEOMETRY => Self::CurveGeometry,
            SURFACE_GEOMETRY => Self::SurfaceGeometry,
            NAME_ENTRY => Self::NameEntry,
            UNORDERED_MEMBERS => Self::UnorderedMembers,
            ORDERED_MEMBERS => Self::OrderedMembers,
            NAME_TABLE => Self::NameTable,
            _ => Self::None,
        }
    }

    fn is_unordered_array(self) -> bool {
        matches!(self, Self::UnorderedMembers | Self::UnorderedPicks)
    }

    fn is_ordered_array(self) -> bool {
        self == Self::OrderedMembers
    }
}

const FLAG_UNSTATED_MARK: u8 = 1 << 0;
const FLAG_BRANCHES: u8 = 1 << 1;
const FLAG_KEYED_BY_IDS: u8 = 1 << 2;
const FLAG_PREFIX_ITEMS: u8 = 1 << 3;
const FLAG_ITEMS_PREFIX: u8 = 1 << 4;
const FLAG_UNIQUE_ITEMS: u8 = 1 << 5;

struct CompiledNode {
    special: SpecialKind,
    def_name: Option<String>,
    type_mask: u8,
    flags: u8,
    branches: Box<[NodeId]>,
    kind_branches: FastMap<String, NodeId>,
    properties: FastMap<String, NodeId>,
    values: Option<NodeId>,
    required: FastSet<String>,
    prefix_items: Box<[NodeId]>,
    items: Option<NodeId>,
    min_items: Option<u64>,
}

impl CompiledNode {
    fn empty(def_name: Option<String>) -> Self {
        let special = def_name
            .as_deref()
            .map_or(SpecialKind::None, SpecialKind::from_def_name);
        Self {
            special,
            def_name,
            type_mask: TYPE_ANY,
            flags: 0,
            branches: Box::new([]),
            kind_branches: FastMap::default(),
            properties: FastMap::default(),
            values: None,
            required: FastSet::default(),
            prefix_items: Box::new([]),
            items: None,
            min_items: None,
        }
    }

    fn flag(&self, bit: u8) -> bool {
        (self.flags & bit) != 0
    }

    fn set_flag(&mut self, bit: u8, on: bool) {
        if on {
            self.flags |= bit;
        } else {
            self.flags &= !bit;
        }
    }
}

pub(crate) struct Schema {
    nodes: Vec<CompiledNode>,
    home_records: FastMap<(String, String), NodeId>,
    defs_by_name: FastMap<String, NodeId>,
    reaches_topology: FastSet<(String, String)>,
}

fn value_type_bit(value: &Value) -> u8 {
    match value {
        Value::Null => TYPE_NULL,
        Value::Bool(_) => TYPE_BOOL,
        Value::Number(_) => TYPE_NUMBER,
        Value::String(_) => TYPE_STRING,
        Value::Array(_) => TYPE_ARRAY,
        Value::Object(_) => TYPE_OBJECT,
    }
}

fn schema_type_mask(node: &Value) -> u8 {
    let single = |stated: &Value| match stated.as_str() {
        Some("null") => TYPE_NULL,
        Some("boolean") => TYPE_BOOL,
        Some("number" | "integer") => TYPE_NUMBER,
        Some("string") => TYPE_STRING,
        Some("array") => TYPE_ARRAY,
        Some("object") => TYPE_OBJECT,
        _ => 0,
    };
    match node.get("type") {
        None => TYPE_ANY,
        Some(Value::Array(stated)) => stated.iter().fold(0u8, |mask, s| mask | single(s)),
        Some(stated) => single(stated),
    }
}

fn raw_resolve<'s>(
    defs: Option<&'s Map<String, Value>>,
    mut node: &'s Value,
) -> (&'s Value, Option<&'s str>) {
    let Some(defs) = defs else {
        return (node, None);
    };
    let mut name = None;
    for _ in 0..=defs.len() {
        let Some(target) = node
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|link| link.strip_prefix("#/$defs/"))
        else {
            break;
        };
        let Some(definition) = defs.get(target) else {
            break;
        };
        name = Some(target);
        node = definition;
    }
    (node, name)
}

fn raw_reaches(defs: Option<&Map<String, Value>>, start: &Value, definition: &str) -> bool {
    let mut seen = FastSet::default();
    let mut open = vec![start];
    while let Some(node) = open.pop() {
        match node {
            Value::Object(map) => {
                let target = map
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|link| link.strip_prefix("#/$defs/"));
                if let Some(target) = target {
                    if family(target) == definition {
                        return true;
                    }
                    if seen.insert(target) {
                        open.extend(defs.and_then(|defs| defs.get(target)));
                    }
                }
                open.extend(map.values());
            }
            Value::Array(items) => open.extend(items),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    false
}

struct Compiler<'r> {
    defs: Option<&'r Map<String, Value>>,
    identity_pattern: Option<&'r str>,
    nodes: Vec<CompiledNode>,
    defs_by_name: FastMap<String, NodeId>,
}

impl<'r> Compiler<'r> {
    fn compile(root: &'r Value) -> Schema {
        let defs = root.get("$defs").and_then(Value::as_object);
        let identity_pattern = defs
            .and_then(|defs| defs.get(IDENTITY))
            .and_then(|identity| identity.get("pattern"))
            .and_then(Value::as_str);
        let mut compiler = Self {
            defs,
            identity_pattern,
            nodes: Vec::new(),
            defs_by_name: FastMap::default(),
        };
        let mut def_bodies: Vec<(NodeId, &'r Value)> = Vec::new();
        if let Some(defs_map) = defs {
            compiler.defs_by_name.reserve(defs_map.len());
            compiler.nodes.reserve(defs_map.len() * 2);
            for (name, raw) in defs_map {
                let (resolved, resolved_name) = raw_resolve(defs, raw);
                let node_name = resolved_name.unwrap_or(name.as_str()).to_owned();
                let id = compiler.nodes.len();
                compiler.nodes.push(CompiledNode::empty(Some(node_name)));
                compiler.defs_by_name.insert(name.clone(), id);
                def_bodies.push((id, resolved));
            }
        }
        // Also populate direct lookup for each def's canonical name when compiling refs.
        let mut home_records = FastMap::default();
        let mut reaches_topology = FastSet::default();
        let mut inline_work: Vec<(NodeId, &'r Value)> = def_bodies;
        if let Some(homes) = root.get("properties").and_then(Value::as_object) {
            for (home_name, home_schema) in homes {
                let (home_node, _) = raw_resolve(defs, home_schema);
                let Some(fields) = home_node.get("properties").and_then(Value::as_object) else {
                    continue;
                };
                for (field_name, field_schema) in fields {
                    let Some(items) = field_schema.get("items") else {
                        continue;
                    };
                    let key = (home_name.clone(), field_name.clone());
                    if raw_reaches(defs, items, TOPOLOGY) {
                        reaches_topology.insert(key.clone());
                    }
                    let id = compiler.intern(items, &mut inline_work);
                    home_records.insert(key, id);
                }
            }
        }
        // Drain iteratively so deeply nested schemas cannot overflow the stack.
        let mut cursor = 0;
        while cursor < inline_work.len() {
            let (id, raw) = inline_work[cursor];
            cursor += 1;
            compiler.fill_node(id, raw, &mut inline_work);
        }
        // Second pass for fields derived from target nodes.
        let flags: Vec<(bool, bool)> = (0..compiler.nodes.len())
            .map(|id| {
                let node = &compiler.nodes[id];
                let has_unstated_mark = node.properties.get(MARK).is_some_and(|&mark_id| {
                    compiler.nodes[mark_id].def_name.as_deref() == Some(UNSTATED)
                });
                let items_has_prefix = node
                    .items
                    .is_some_and(|item_id| compiler.nodes[item_id].flag(FLAG_PREFIX_ITEMS));
                (has_unstated_mark, items_has_prefix)
            })
            .collect();
        for (node, (has_unstated_mark, items_has_prefix)) in compiler.nodes.iter_mut().zip(flags) {
            node.set_flag(FLAG_UNSTATED_MARK, has_unstated_mark);
            node.set_flag(FLAG_ITEMS_PREFIX, items_has_prefix);
        }
        // Re-scan raw branch kinds cleanly using the work list we already drained.
        let mut kind_tables: Vec<Option<FastMap<String, NodeId>>> =
            vec![None; compiler.nodes.len()];
        for &(id, raw) in &inline_work {
            let Some(raw_branches) = ["oneOf", "anyOf", "allOf"]
                .iter()
                .find_map(|key| raw.get(*key).and_then(Value::as_array))
            else {
                continue;
            };
            let mut map = FastMap::default();
            for (branch_idx, branch_raw) in raw_branches.iter().enumerate() {
                let (resolved_branch, _) = raw_resolve(defs, branch_raw);
                if let Some(kind) = resolved_branch
                    .get("properties")
                    .and_then(|p| p.get("kind"))
                    .and_then(|k| k.get("const"))
                    .and_then(Value::as_str)
                {
                    let branch_id = compiler.nodes[id].branches[branch_idx];
                    map.entry(kind.to_owned()).or_insert(branch_id);
                }
            }
            if !map.is_empty() {
                kind_tables[id] = Some(map);
            }
        }
        for (node, table) in compiler.nodes.iter_mut().zip(kind_tables) {
            if let Some(table) = table {
                node.kind_branches = table;
            }
        }
        Schema {
            nodes: compiler.nodes,
            home_records,
            defs_by_name: compiler.defs_by_name,
            reaches_topology,
        }
    }

    fn intern(&mut self, schema: &'r Value, work: &mut Vec<(NodeId, &'r Value)>) -> NodeId {
        let (resolved, resolved_name) = raw_resolve(self.defs, schema);
        if let Some(name) = resolved_name {
            if let Some(&id) = self.defs_by_name.get(name) {
                return id;
            }
        }
        let id = self.nodes.len();
        self.nodes
            .push(CompiledNode::empty(resolved_name.map(str::to_owned)));
        work.push((id, resolved));
        id
    }

    fn fill_node(&mut self, id: NodeId, node: &'r Value, work: &mut Vec<(NodeId, &'r Value)>) {
        self.nodes[id].type_mask = schema_type_mask(node);
        self.nodes[id].set_flag(
            FLAG_UNIQUE_ITEMS,
            node.get("uniqueItems") == Some(&Value::Bool(true)),
        );
        self.nodes[id].min_items = node.get("minItems").and_then(Value::as_u64);
        self.nodes[id].set_flag(FLAG_PREFIX_ITEMS, node.get("prefixItems").is_some());

        if let Some(raw_branches) = ["oneOf", "anyOf", "allOf"]
            .iter()
            .find_map(|key| node.get(*key).and_then(Value::as_array))
        {
            let branches: Vec<NodeId> = raw_branches
                .iter()
                .map(|branch| self.intern(branch, work))
                .collect();
            self.nodes[id].set_flag(FLAG_BRANCHES, true);
            self.nodes[id].branches = branches.into_boxed_slice();
        }

        if let Some(properties) = node.get("properties").and_then(Value::as_object) {
            let mut compiled =
                FastMap::with_capacity_and_hasher(properties.len(), FastBuildHasher::default());
            for (key, child) in properties {
                compiled.insert(key.clone(), self.intern(child, work));
            }
            self.nodes[id].properties = compiled;
        }

        let patterned = node
            .get("patternProperties")
            .and_then(Value::as_object)
            .filter(|patterns| patterns.len() == 1)
            .and_then(|patterns| patterns.iter().next());
        let keyed_by_ids =
            patterned.is_some_and(|(pattern, _)| self.identity_pattern == Some(pattern.as_str()));
        let values_schema = node
            .get("additionalProperties")
            .filter(|schema| schema.is_object())
            .or(patterned.map(|(_, schema)| schema));
        self.nodes[id].set_flag(FLAG_KEYED_BY_IDS, keyed_by_ids);
        if let Some(values_schema) = values_schema {
            self.nodes[id].values = Some(self.intern(values_schema, work));
        }

        if let Some(required) = node.get("required").and_then(Value::as_array) {
            let mut req =
                FastSet::with_capacity_and_hasher(required.len(), FastBuildHasher::default());
            for key in required {
                if let Some(key) = key.as_str() {
                    req.insert(key.to_owned());
                }
            }
            self.nodes[id].required = req;
        }

        if let Some(positions) = node.get("prefixItems").and_then(Value::as_array) {
            let compiled: Vec<NodeId> = positions
                .iter()
                .map(|item| self.intern(item, work))
                .collect();
            self.nodes[id].prefix_items = compiled.into_boxed_slice();
        }
        if let Some(items) = node.get("items").filter(|schema| schema.is_object()) {
            self.nodes[id].items = Some(self.intern(items, work));
        }
    }
}

impl Schema {
    fn record_id(&self, home: &str, field: &str) -> Option<NodeId> {
        self.home_records
            .get(&(home.to_owned(), field.to_owned()))
            .copied()
    }

    pub(crate) fn holds(&self, home: &str, field: &str) -> bool {
        self.record_id(home, field).is_some()
    }

    pub(crate) fn cadir() -> Option<&'static Self> {
        static SCHEMA: std::sync::OnceLock<Option<Schema>> = std::sync::OnceLock::new();
        SCHEMA
            .get_or_init(|| {
                let raw: Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).ok()?;
                Some(Compiler::compile(&raw))
            })
            .as_ref()
    }

    fn tagged_branch(node: &CompiledNode, value: &Value) -> Option<NodeId> {
        let kind = value.get("kind").and_then(Value::as_str)?;
        node.kind_branches.get(kind).copied()
    }

    fn single_branch(&self, node: &CompiledNode, value: &Value) -> Option<NodeId> {
        if let Some(tagged) = Self::tagged_branch(node, value) {
            return Some(tagged);
        }
        let bit = value_type_bit(value);
        let mut found = None;
        for &branch in &node.branches {
            if (self.nodes[branch].type_mask & bit) != 0 {
                if found.is_some() {
                    return None;
                }
                found = Some(branch);
            }
        }
        found
    }

    pub(crate) fn reaches(&self, home: &str, field: &str, definition: &str) -> Option<bool> {
        if !self.holds(home, field) {
            return None;
        }
        if definition == TOPOLOGY {
            return Some(
                self.reaches_topology
                    .contains(&(home.to_owned(), field.to_owned())),
            );
        }
        Some(false)
    }

    /// Each name of an id that `lookup` finds in `record`, a record of the
    /// arena `field` of `home`, other than its own top-level `id`, with the
    /// path at which it names it: a value the schema types as an id, the key
    /// of a map keyed by ids, or a `native_ref`, which names the native
    /// record a neutral record projects (§2). A label that equals an id
    /// names nothing. A record of an arena the schema does not hold names
    /// nothing.
    pub(crate) fn references<'k>(
        &self,
        home: &str,
        field: &str,
        record: &Value,
        lookup: &impl Fn(&str) -> Option<&'k str>,
    ) -> Vec<(String, String)> {
        let mut names = Vec::new();
        if let Some(schema) = self.record_id(home, field) {
            self.name(schema, record, &mut String::new(), lookup, &mut names);
        }
        names
    }

    pub(crate) fn rescope_record(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        home: &str,
        field: &str,
        value: &mut Value,
        identity: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let schema = self
            .record_id(home, field)
            .ok_or_else(|| cadmpeg_core::CodecError::malformed("missing CADIR arena schema"))?;
        self.rescope_value(ctx, schema, value, identity)
    }

    pub(crate) fn rescope_def(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        def_name: &str,
        value: &mut Value,
        identity: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let schema = self
            .defs_by_name
            .get(def_name)
            .copied()
            .ok_or_else(|| cadmpeg_core::CodecError::malformed("missing CADIR type schema"))?;
        self.rescope_value(ctx, schema, value, identity)
    }

    fn rescope_value(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        schema: NodeId,
        value: &mut Value,
        identity: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let moved = |text: &str| {
            crate::ids::is_valid_identity(text)
                .then(|| identity(text))
                .flatten()
        };
        let node = &self.nodes[schema];
        if node.special == SpecialKind::Topology {
            // `Topology` wire rows add owner keys (`surface` / `curve`) outside
            // the attached arena item schemas; delegate to its typed rewriter.
            let topology: crate::brep::Topology =
                cadmpeg_core::serde_erase::json::from_value(std::mem::take(value))
                    .map_err(cadmpeg_core::CodecError::malformed)?;
            let mut map = crate::schema::rewrite::typed::IdentityMap::new(|id: &str| {
                Ok(identity(id).unwrap_or_else(|| id.to_owned()))
            });
            let rewritten = crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities(
                topology, ctx, &mut map,
            )?;
            map.finish()?;
            *value = cadmpeg_core::serde_erase::json::to_value(&rewritten)
                .map_err(cadmpeg_core::CodecError::malformed)?;
            return Ok(());
        }
        if node.special == SpecialKind::Identity {
            if let Some(next) = value.as_str().and_then(moved) {
                *value = Value::String(next);
            }
            return Ok(());
        }
        if node.flag(FLAG_BRANCHES) {
            if let Some(tagged) = Self::tagged_branch(node, value) {
                return self.rescope_value(ctx, tagged, value, identity);
            }
            let bit = value_type_bit(value);
            for &branch in &node.branches {
                if (self.nodes[branch].type_mask & bit) != 0 {
                    self.rescope_value(ctx, branch, value, identity)?;
                }
            }
            return Ok(());
        }
        match value {
            Value::Object(map) => {
                let _depth = ctx.enter_nested("component record rescope")?;
                let mut rename_keys = false;
                for (key, child) in map.iter_mut() {
                    let listed = node.properties.get(key.as_str()).copied();
                    if listed.is_none()
                        && node.flag(FLAG_KEYED_BY_IDS)
                        && crate::ids::is_valid_identity(key)
                    {
                        rename_keys = true;
                    }
                    if let Some(child_schema) = listed.or(node.values) {
                        self.rescope_value(ctx, child_schema, child, identity)?;
                    }
                }
                if rename_keys {
                    *map = std::mem::take(map)
                        .into_iter()
                        .map(|(key, child)| {
                            let listed = node.properties.contains_key(key.as_str());
                            let next = if listed {
                                key
                            } else {
                                moved(&key).unwrap_or(key)
                            };
                            (next, child)
                        })
                        .collect();
                }
            }
            Value::Array(items) => {
                let _depth = ctx.enter_nested("component record rescope")?;
                for (at, item) in items.iter_mut().enumerate() {
                    if let Some(item_schema) = node.prefix_items.get(at).copied().or(node.items) {
                        self.rescope_value(ctx, item_schema, item, identity)?;
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
        Ok(())
    }

    fn name<'k>(
        &self,
        schema: NodeId,
        value: &Value,
        path: &mut String,
        lookup: &impl Fn(&str) -> Option<&'k str>,
        names: &mut Vec<(String, String)>,
    ) {
        let node = &self.nodes[schema];
        if node.special == SpecialKind::Identity {
            if let Some(target) = value.as_str().and_then(lookup) {
                names.push((path.clone(), target.to_owned()));
            }
            return;
        }
        if node.flag(FLAG_BRANCHES) {
            if let Some(tagged) = Self::tagged_branch(node, value) {
                self.name(tagged, value, path, lookup, names);
                return;
            }
            let bit = value_type_bit(value);
            for &branch in &node.branches {
                if (self.nodes[branch].type_mask & bit) != 0 {
                    self.name(branch, value, path, lookup, names);
                }
            }
            return;
        }
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    if path.is_empty() && key == "id" {
                        continue;
                    }
                    let listed = node.properties.get(key.as_str()).copied();
                    if listed.is_none() && node.flag(FLAG_KEYED_BY_IDS) {
                        if let Some(target) = lookup(key) {
                            names.push((path.clone(), target.to_owned()));
                        }
                    }
                    let parent = path.len();
                    if parent > 0 {
                        path.push('.');
                    }
                    path.push_str(key);
                    if key == "native_ref" {
                        if let Some(target) = child.as_str().and_then(lookup) {
                            names.push((path.clone(), target.to_owned()));
                        }
                    } else if let Some(child_schema) = listed.or(node.values) {
                        self.name(child_schema, child, path, lookup, names);
                    }
                    path.truncate(parent);
                }
            }
            Value::Array(items) => {
                for (at, item) in items.iter().enumerate() {
                    if let Some(item_schema) = node.prefix_items.get(at).copied().or(node.items) {
                        self.name(item_schema, item, path, lookup, names);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
}

const IDENTITY: &str = "Identity";

const UNSTATED: &str = "Unstated";
const MARK: &str = "unstated";

pub(super) const TOPOLOGY: &str = "Topology";

pub(super) const PICKED: &str = "Picked";
pub(super) const EXPRESSION: &str = "Expression";
pub(super) const PROCEDURAL_CURVE: &str = "ProceduralCurveDefinition";
pub(super) const PROCEDURAL_SURFACE: &str = "ProceduralSurfaceDefinition";
pub(super) const CURVE_GEOMETRY: &str = "CurveGeometry";
pub(super) const SURFACE_GEOMETRY: &str = "SurfaceGeometry";
pub(super) const NAME_ENTRY: &str = "NameEntry";
pub(super) const UNORDERED_MEMBERS: &str = "UnorderedMembers";
pub(super) const ORDERED_MEMBERS: &str = "OrderedMembers";
pub(super) const NAME_TABLE: &str = "NameTable";
pub(super) const UNORDERED_PICKS: &str = "UnorderedMembers_Picked";

pub(super) fn family(name: &str) -> &str {
    name.split('_').next().unwrap_or(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Clean,
    Kept,
    Lost,
}

fn released<T: serde::Serialize + serde::de::DeserializeOwned>(
    value: &Value,
    release: impl FnOnce(&mut T),
) -> Option<Value> {
    let mut geometry = cadmpeg_core::serde_erase::from_json_value::<T>(value).ok()?;
    release(&mut geometry);
    cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| {
        serde::Serialize::serialize(&geometry, adapter)
    })
    .ok()
}

pub(super) fn names_in(value: &Value, contains: &impl Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => contains(text.as_str()),
        Value::Array(items) => items.iter().any(|item| names_in(item, contains)),
        Value::Object(map) => map
            .iter()
            .any(|(key, item)| contains(key.as_str()) || names_in(item, contains)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

pub(super) fn names(value: &Value, gone: &BTreeSet<String>) -> bool {
    names_in(value, &|text| gone.contains(text))
}

fn reads(expression: &Value) -> bool {
    if expression.get("kind").and_then(Value::as_str) != Some("neutral") {
        return true;
    }
    expression.get("value").is_some_and(|wire| {
        cadmpeg_core::serde_erase::from_json_value::<Neutral<Value>>(wire).is_ok()
    })
}

pub(crate) enum Gone<'a> {
    BTree(&'a BTreeSet<String>),
    Fast(&'a FastSet<&'a str>),
}

impl Gone<'_> {
    fn contains(&self, text: &str) -> bool {
        match self {
            Self::BTree(set) => set.contains(text),
            Self::Fast(set) => set.contains(text),
        }
    }

    fn names(&self, value: &Value) -> bool {
        match self {
            Self::BTree(set) => names_in(value, &|text| set.contains(text)),
            Self::Fast(set) => names_in(value, &|text| set.contains(text)),
        }
    }
}

pub(crate) struct Restate<'a> {
    schema: &'a Schema,
    gone: Gone<'a>,
    /// Whether an expression whose tree passes its bound (§2.5) is lost.
    past_the_bound: bool,
    dialect: Option<Value>,
    native: Value,
    marks: Cell<bool>,
    removed: Cell<bool>,
}

impl<'a> Restate<'a> {
    pub(crate) fn new(
        schema: &'a Schema,
        gone: &'a BTreeSet<String>,
        holder: &str,
        process: bool,
    ) -> Option<Self> {
        Self::with_gone(schema, Gone::BTree(gone), holder, process)
    }

    pub(crate) fn new_fast(
        schema: &'a Schema,
        gone: &'a FastSet<&'a str>,
        holder: &str,
        process: bool,
    ) -> Option<Self> {
        Self::with_gone(schema, Gone::Fast(gone), holder, process)
    }

    fn with_gone(schema: &'a Schema, gone: Gone<'a>, holder: &str, process: bool) -> Option<Self> {
        let codec = holder.split(':').next().unwrap_or_default();
        Some(Self {
            schema,
            gone,
            past_the_bound: false,
            dialect: ExpressionDialect::of_codec(codec, process).and_then(|dialect| {
                cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| {
                    serde::Serialize::serialize(&dialect, adapter)
                })
                .ok()
            }),
            native: cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| {
                serde::Serialize::serialize(&PickTarget::Native { within: None }, adapter)
            })
            .ok()?,
            marks: Cell::new(false),
            removed: Cell::new(false),
        })
    }

    /// The rewrite that also states `Source` each expression whose tree
    /// passes the bound of an expression (§2.5): its text does not read.
    pub(crate) fn past_the_bound(mut self) -> Self {
        self.past_the_bound = true;
        self
    }

    pub(crate) fn record(&self, home: &str, field: &str, record: &mut Value) -> bool {
        let Some(schema) = self.schema.record_id(home, field) else {
            return false;
        };
        self.marks
            .set(self.schema.nodes[schema].flag(FLAG_UNSTATED_MARK));
        self.removed.set(false);
        if self.walk(schema, record) != Fate::Kept || self.gone.names(record) {
            return false;
        }
        if self.marks.get() && self.removed.get() {
            record[MARK] = Value::from("members");
        }
        true
    }

    fn walk(&self, schema: NodeId, value: &mut Value) -> Fate {
        let node = &self.schema.nodes[schema];
        match node.special {
            SpecialKind::Picked => return self.pick(value),
            SpecialKind::Expression => return self.expression(value),
            SpecialKind::ProceduralCurve => return self.carrier(PROCEDURAL_CURVE, value),
            SpecialKind::ProceduralSurface => return self.carrier(PROCEDURAL_SURFACE, value),
            SpecialKind::NameEntry => return self.name_entry(value),
            SpecialKind::CurveGeometry => return self.carrier_geometry(CURVE_GEOMETRY, value),
            SpecialKind::SurfaceGeometry => return self.carrier_geometry(SURFACE_GEOMETRY, value),
            _ => {}
        }
        if node.flag(FLAG_BRANCHES) {
            let marks = self.marks.replace(false);
            let fate = match self.schema.single_branch(node, value) {
                Some(branch) => self.walk(branch, value),
                None => self.opaque(value),
            };
            self.marks.set(marks);
            return fate;
        }
        match value {
            Value::String(text) if self.gone.contains(text.as_str()) => Fate::Lost,
            Value::Array(items) => self.array(node, items),
            Value::Object(map) => self.object(node, map),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Fate::Clean,
        }
    }

    fn opaque(&self, value: &Value) -> Fate {
        if self.gone.names(value) {
            Fate::Lost
        } else {
            Fate::Clean
        }
    }

    fn object(&self, node: &CompiledNode, map: &mut Map<String, Value>) -> Fate {
        let mut fate = Fate::Clean;
        let mut lost = Vec::new();
        if node.values.is_some() {
            let before = map.len();
            map.retain(|key, _| {
                !self.gone.contains(key.as_str()) || node.properties.contains_key(key.as_str())
            });
            if map.len() != before {
                fate = Fate::Kept;
                self.removed.set(true);
            }
        }
        for (key, value) in map.iter_mut() {
            let child = match node.properties.get(key.as_str()).copied().or(node.values) {
                Some(schema) => self.walk(schema, value),
                None => self.opaque(value),
            };
            match child {
                Fate::Lost if self.marks.get() && !node.required.contains(key.as_str()) => {
                    lost.push(key.clone());
                }
                Fate::Lost => return Fate::Lost,
                Fate::Kept => fate = Fate::Kept,
                Fate::Clean => {}
            }
        }
        if !lost.is_empty() {
            for key in lost {
                map.remove(&key);
            }
            fate = Fate::Kept;
            self.removed.set(true);
        }
        fate
    }

    fn array(&self, node: &CompiledNode, items: &mut Vec<Value>) -> Fate {
        let fates: Vec<Fate> = items
            .iter_mut()
            .enumerate()
            .map(
                |(at, item)| match node.prefix_items.get(at).copied().or(node.items) {
                    Some(schema) => self.walk(schema, item),
                    None => self.opaque(item),
                },
            )
            .collect();
        if fates.iter().all(|fate| *fate == Fate::Clean) {
            return Fate::Clean;
        }
        if fates.contains(&Fate::Lost) {
            let unordered = node.special.is_unordered_array()
                || (node.flag(FLAG_UNIQUE_ITEMS) && !node.special.is_ordered_array());
            let pairs = node.flag(FLAG_ITEMS_PREFIX);
            let removable = |item: &Value| {
                self.marks.get()
                    || unordered
                        && (!pairs
                            || node.special == SpecialKind::NameTable
                            || item.get(0).is_some_and(|key| self.gone.names(key)))
            };
            if items
                .iter()
                .zip(&fates)
                .any(|(item, fate)| *fate == Fate::Lost && !removable(item))
            {
                return Fate::Lost;
            }
            let mut fates = fates.iter();
            items.retain(|_| fates.next() != Some(&Fate::Lost));
            if node
                .min_items
                .is_some_and(|least| cadmpeg_core::decode::u64_from_index(items.len()) < least)
            {
                return Fate::Lost;
            }
            self.removed.set(true);
        }
        if node.special == SpecialKind::UnorderedPicks && !Self::sort_picks(items) {
            return Fate::Lost;
        }
        Fate::Kept
    }

    fn sort_picks(items: &mut Vec<Value>) -> bool {
        let Ok(picks) = cadmpeg_core::serde_erase::from_json_value::<Vec<Picked>>(&Value::Array(
            std::mem::take(items),
        )) else {
            return false;
        };
        let Ok(members) = Members::<Picked, Unordered>::new(picks) else {
            return false;
        };
        match cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| {
            serde::Serialize::serialize(&members, adapter)
        }) {
            Ok(Value::Array(sorted)) => {
                *items = sorted;
                true
            }
            _ => false,
        }
    }

    /// A pick whose target or `resolved` names a lost id: `resolved`, a
    /// cache, is removed, and the target is `Native` where the pick keeps a
    /// native name or a witness (§5.8).
    fn pick(&self, value: &mut Value) -> Fate {
        if !self.gone.names(value) {
            return Fate::Clean;
        }
        let Some(pick) = value.as_object_mut() else {
            return Fate::Lost;
        };
        let lost: Vec<String> = pick
            .iter()
            .filter(|(_, item)| self.gone.names(item))
            .map(|(key, _)| key.clone())
            .collect();
        if lost.iter().any(|key| key != "target" && key != "resolved") {
            return Fate::Lost;
        }
        if lost.iter().any(|key| key == "target") {
            let stated = |key: &str| pick.get(key).is_some_and(|item| !item.is_null());
            if !stated("native") && !stated("witness") {
                return Fate::Lost;
            }
            pick.insert("target".to_owned(), self.native.clone());
        }
        if lost.iter().any(|key| key == "resolved") {
            pick.remove("resolved");
        }
        Fate::Kept
    }

    /// An expression that names a lost id, or that does not read where
    /// `past_the_bound`, is `Source` with no tokens, an expression of which
    /// nothing is read (§5.13). A `Source` keeps its dialect.
    fn expression(&self, value: &mut Value) -> Fate {
        let lost = self.gone.names(value) || (self.past_the_bound && !reads(value));
        if !lost {
            return Fate::Clean;
        }
        match value.get("kind").and_then(Value::as_str) {
            Some("source") => {
                for list in ["/value/tokens", "/value/unplaced"] {
                    let Some(list) = value.pointer_mut(list) else {
                        return Fate::Lost;
                    };
                    *list = Value::Array(Vec::new());
                }
                Fate::Kept
            }
            Some("neutral") => match &self.dialect {
                Some(dialect) => {
                    *value = cadmpeg_core::json!({
                        "kind": "source",
                        "value": {"dialect": dialect, "tokens": [], "unplaced": []}
                    });
                    Fate::Kept
                }
                None => Fate::Lost,
            },
            _ => Fate::Lost,
        }
    }

    fn carrier(&self, carrier: &str, value: &mut Value) -> Fate {
        if !self.gone.names(value) {
            return Fate::Clean;
        }
        let bare = cadmpeg_core::json!({"kind": "unknown"});
        let cached = value
            .get("cache")
            .filter(|cache| !self.gone.names(cache))
            .map(|cache| cadmpeg_core::json!({"kind": "unknown", "cache": cache}))
            .filter(|unknown| {
                if carrier == PROCEDURAL_CURVE {
                    cadmpeg_core::serde_erase::from_json_value::<ProceduralCurveDefinition>(unknown)
                        .is_ok()
                } else {
                    cadmpeg_core::serde_erase::from_json_value::<ProceduralSurfaceDefinition>(
                        unknown,
                    )
                    .is_ok()
                }
            });
        *value = cached.unwrap_or(bare);
        Fate::Kept
    }

    fn carrier_geometry(&self, carrier: &str, value: &mut Value) -> Fate {
        if !self.gone.names(value) {
            return Fate::Clean;
        }
        let lost = |field: &str| {
            value
                .get("value")
                .and_then(|procedural| procedural.get(field))
                .is_some_and(|named| self.gone.names(named))
        };
        let (construction, held) =
            if value.get("kind").and_then(Value::as_str) == Some("procedural") {
                (lost("construction"), lost("cache"))
            } else {
                (false, true)
            };
        let restated = if carrier == CURVE_GEOMETRY {
            released::<CurveGeometry>(value, |geometry| geometry.release(construction, held))
        } else {
            released::<SurfaceGeometry>(value, |geometry| geometry.release(construction, held))
        };
        match restated {
            Some(restated) => {
                *value = restated;
                Fate::Kept
            }
            None => Fate::Lost,
        }
    }

    /// A name-table entry whose name names a lost id keeps its native name
    /// alone (§5.7).
    fn name_entry(&self, value: &mut Value) -> Fate {
        if !self.gone.names(value) {
            return Fate::Clean;
        }
        let Some(entry) = value.as_object_mut() else {
            return Fate::Lost;
        };
        let native = entry
            .get("native")
            .is_some_and(|native| !native.is_null() && !self.gone.names(native));
        let name = entry.get("name").is_some_and(|name| self.gone.names(name));
        if native && name {
            entry.remove("name");
            Fate::Kept
        } else {
            Fate::Lost
        }
    }
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    #[test]
    fn compiled_schema_matches_cadir_homes_and_special_kinds() {
        let schema = Schema::cadir().expect("compiled schema");
        let raw: Value = serde_json::from_str(crate::CADIR_JSON_SCHEMA).expect("raw schema");
        let defs = raw.get("$defs").and_then(Value::as_object);
        let homes = raw
            .get("properties")
            .and_then(Value::as_object)
            .expect("homes");
        for (home_name, home_val) in homes {
            let (home_node, _) = raw_resolve(defs, home_val);
            let Some(fields) = home_node.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for (field_name, field_val) in fields {
                let has_items = field_val.get("items").is_some();
                assert_eq!(
                    schema.holds(home_name, field_name),
                    has_items,
                    "holds mismatch for {home_name}.{field_name}"
                );
                if let Some(items) = field_val.get("items") {
                    assert_eq!(
                        schema.reaches(home_name, field_name, TOPOLOGY),
                        Some(raw_reaches(defs, items, TOPOLOGY)),
                        "reaches(TOPOLOGY) mismatch for {home_name}.{field_name}"
                    );
                }
            }
        }
        assert!(!schema.holds("design", "nonexistent_arena"));
        assert_eq!(
            schema.reaches("design", "nonexistent_arena", TOPOLOGY),
            None
        );
        assert!(schema
            .nodes
            .iter()
            .any(|n| n.special == SpecialKind::Identity));
        assert!(schema
            .nodes
            .iter()
            .any(|n| n.special == SpecialKind::Picked));
        assert!(schema
            .nodes
            .iter()
            .any(|n| n.special == SpecialKind::Expression));
        assert!(schema.nodes.iter().any(|n| !n.kind_branches.is_empty()));
        assert!(schema.nodes.iter().any(|n| n.flag(FLAG_KEYED_BY_IDS)));
        assert!(schema.nodes.iter().any(|n| n.flag(FLAG_UNSTATED_MARK)));
    }
}
