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
use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::design::expr::{ExpressionDialect, Neutral};
use crate::design::selection::{Members, PickTarget, Picked, Unordered};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, SurfaceGeometry};

pub(crate) struct Schema(Value);

impl Schema {
    fn record(&self, home: &str, field: &str) -> Option<&Value> {
        let (home, _) = self.resolve(self.0.get("properties")?.get(home)?);
        home.get("properties")?.get(field)?.get("items")
    }

    pub(crate) fn holds(&self, home: &str, field: &str) -> bool {
        self.record(home, field).is_some()
    }

    pub(crate) fn cadir() -> Option<&'static Self> {
        static SCHEMA: std::sync::OnceLock<Option<Schema>> = std::sync::OnceLock::new();
        SCHEMA
            .get_or_init(|| {
                serde_json::from_str(crate::CADIR_JSON_SCHEMA)
                    .ok()
                    .map(Self)
            })
            .as_ref()
    }

    fn alternatives<'s>(&'s self, branches: &'s [Value], value: &Value) -> Vec<&'s Value> {
        if let Some(kind) = value.get("kind").and_then(Value::as_str) {
            let tagged = branches.iter().find(|branch| {
                let kind_schema = self
                    .resolve(branch)
                    .0
                    .get("properties")
                    .and_then(|properties| properties.get("kind"));
                kind_schema.and_then(|schema| schema.get("const")) == Some(&Value::from(kind))
            });
            if let Some(tagged) = tagged {
                return vec![tagged];
            }
        }
        let json_type = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        let typed =
            |stated: &Value| stated == json_type || (stated == "integer" && json_type == "number");
        branches
            .iter()
            .filter(|branch| match self.resolve(branch).0.get("type") {
                None => true,
                Some(Value::Array(stated)) => stated.iter().any(typed),
                Some(stated) => typed(stated),
            })
            .collect()
    }

    pub(crate) fn reaches(&self, home: &str, field: &str, definition: &str) -> Option<bool> {
        let defs = self.0.get("$defs").and_then(Value::as_object);
        let mut seen = BTreeSet::new();
        let mut open = vec![self.record(home, field)?];
        while let Some(node) = open.pop() {
            match node {
                Value::Object(map) => {
                    let target = map
                        .get("$ref")
                        .and_then(Value::as_str)
                        .and_then(|link| link.strip_prefix("#/$defs/"));
                    if let Some(target) = target {
                        if family(target) == definition {
                            return Some(true);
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
        if let Some(schema) = self.record(home, field) {
            self.name(schema, record, &mut String::new(), lookup, &mut names);
        }
        names
    }

    fn identity_keyed_values<'s>(&'s self, node: &'s Value) -> (bool, Option<&'s Value>) {
        let patterned = node
            .get("patternProperties")
            .and_then(Value::as_object)
            .filter(|patterns| patterns.len() == 1)
            .and_then(|patterns| patterns.iter().next());
        let keyed_by_ids = patterned.is_some_and(|(pattern, _)| {
            self.0
                .get("$defs")
                .and_then(|defs| defs.get(IDENTITY))
                .and_then(|identity| identity.get("pattern"))
                .and_then(Value::as_str)
                == Some(pattern.as_str())
        });
        let values = node
            .get("additionalProperties")
            .filter(|schema| schema.is_object())
            .or(patterned.map(|(_, schema)| schema));
        (keyed_by_ids, values)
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
            .record(home, field)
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
            .0
            .get("$defs")
            .and_then(|defs| defs.get(def_name))
            .ok_or_else(|| cadmpeg_core::CodecError::malformed("missing CADIR type schema"))?;
        self.rescope_value(ctx, schema, value, identity)
    }

    fn rescope_value(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        schema: &Value,
        value: &mut Value,
        identity: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let moved = |text: &str| {
            crate::ids::is_valid_identity(text)
                .then(|| identity(text))
                .flatten()
        };
        let (node, definition) = self.resolve(schema);
        if definition == Some(TOPOLOGY) {
            // `Topology` wire rows add owner keys (`surface` / `curve`) outside
            // the attached arena item schemas; delegate to its typed rewriter.
            let topology: crate::document::Topology =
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
        if definition == Some(IDENTITY) {
            if let Some(next) = value.as_str().and_then(moved) {
                *value = Value::String(next);
            }
            return Ok(());
        }
        if let Some(branches) = ["oneOf", "anyOf", "allOf"]
            .iter()
            .find_map(|key| node.get(*key).and_then(Value::as_array))
        {
            for branch in self.alternatives(branches, value) {
                self.rescope_value(ctx, branch, value, identity)?;
            }
            return Ok(());
        }
        match value {
            Value::Object(map) => {
                let _depth = ctx.enter_nested("component record rescope")?;
                let properties = node.get("properties").and_then(Value::as_object);
                let (keyed_by_ids, values) = self.identity_keyed_values(node);
                let mut rename_keys = false;
                for (key, child) in map.iter_mut() {
                    let listed = properties.and_then(|properties| properties.get(key));
                    if listed.is_none() && keyed_by_ids && crate::ids::is_valid_identity(key) {
                        rename_keys = true;
                    }
                    if let Some(child_schema) = listed.or(values) {
                        self.rescope_value(ctx, child_schema, child, identity)?;
                    }
                }
                if rename_keys {
                    *map = std::mem::take(map)
                        .into_iter()
                        .map(|(key, child)| {
                            let listed = properties.is_some_and(|p| p.contains_key(&key));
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
                let positions = node.get("prefixItems").and_then(Value::as_array);
                let members = node.get("items").filter(|schema| schema.is_object());
                for (at, item) in items.iter_mut().enumerate() {
                    if let Some(item_schema) = positions
                        .and_then(|positions| positions.get(at))
                        .or(members)
                    {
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
        schema: &Value,
        value: &Value,
        path: &mut String,
        lookup: &impl Fn(&str) -> Option<&'k str>,
        names: &mut Vec<(String, String)>,
    ) {
        let (node, definition) = self.resolve(schema);
        if definition == Some(IDENTITY) {
            if let Some(target) = value.as_str().and_then(lookup) {
                names.push((path.clone(), target.to_owned()));
            }
            return;
        }
        if let Some(branches) = ["oneOf", "anyOf", "allOf"]
            .iter()
            .find_map(|key| node.get(*key).and_then(Value::as_array))
        {
            for branch in self.alternatives(branches, value) {
                self.name(branch, value, path, lookup, names);
            }
            return;
        }
        match value {
            Value::Object(map) => {
                let properties = node.get("properties").and_then(Value::as_object);
                let (keyed_by_ids, values) = self.identity_keyed_values(node);
                for (key, child) in map {
                    if path.is_empty() && key == "id" {
                        continue;
                    }
                    let listed = properties.and_then(|properties| properties.get(key));
                    if listed.is_none() && keyed_by_ids {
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
                    } else if let Some(schema) = listed.or(values) {
                        self.name(schema, child, path, lookup, names);
                    }
                    path.truncate(parent);
                }
            }
            Value::Array(items) => {
                let positions = node.get("prefixItems").and_then(Value::as_array);
                let members = node.get("items").filter(|schema| schema.is_object());
                for (at, item) in items.iter().enumerate() {
                    if let Some(schema) = positions
                        .and_then(|positions| positions.get(at))
                        .or(members)
                    {
                        self.name(schema, item, path, lookup, names);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn resolve<'s>(&'s self, mut node: &'s Value) -> (&'s Value, Option<&'s str>) {
        let Some(defs) = self.0.get("$defs").and_then(Value::as_object) else {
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

pub(super) fn names(value: &Value, gone: &BTreeSet<String>) -> bool {
    match value {
        Value::String(text) => gone.contains(text.as_str()),
        Value::Array(items) => items.iter().any(|item| names(item, gone)),
        Value::Object(map) => map
            .iter()
            .any(|(key, item)| gone.contains(key.as_str()) || names(item, gone)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn reads(expression: &Value) -> bool {
    if expression.get("kind").and_then(Value::as_str) != Some("neutral") {
        return true;
    }
    expression.get("value").is_some_and(|wire| {
        cadmpeg_core::serde_erase::from_json_value::<Neutral<Value>>(wire).is_ok()
    })
}

pub(crate) struct Restate<'a> {
    schema: &'a Schema,
    gone: &'a BTreeSet<String>,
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
        let Some(schema) = self.schema.record(home, field) else {
            return false;
        };
        let mark = self.schema.resolve(schema).0.get("properties");
        let mark = mark.and_then(|properties| properties.get(MARK));
        let mark = mark.and_then(|mark| self.schema.resolve(mark).1);
        self.marks.set(mark == Some(UNSTATED));
        self.removed.set(false);
        if self.walk(schema, record) != Fate::Kept || names(record, self.gone) {
            return false;
        }
        if self.marks.get() && self.removed.get() {
            record[MARK] = Value::from("members");
        }
        true
    }

    fn walk(&self, schema: &Value, value: &mut Value) -> Fate {
        let (node, name) = self.schema.resolve(schema);
        match name.map(family) {
            Some(PICKED) => return self.pick(value),
            Some(EXPRESSION) => return self.expression(value),
            Some(carrier @ (PROCEDURAL_CURVE | PROCEDURAL_SURFACE)) => {
                return self.carrier(carrier, value);
            }
            Some(NAME_ENTRY) => return self.name_entry(value),
            Some(carrier @ (CURVE_GEOMETRY | SURFACE_GEOMETRY)) => {
                return self.carrier_geometry(carrier, value);
            }
            _ => {}
        }
        if let Some(branches) = ["oneOf", "anyOf", "allOf"]
            .iter()
            .find_map(|key| node.get(*key).and_then(Value::as_array))
        {
            let marks = self.marks.replace(false);
            let fate = match self.branch(branches, value) {
                Some(branch) => self.walk(branch, value),
                None => self.opaque(value),
            };
            self.marks.set(marks);
            return fate;
        }
        match value {
            Value::String(text) if self.gone.contains(text.as_str()) => Fate::Lost,
            Value::Array(items) => self.array(node, name, items),
            Value::Object(map) => self.object(node, map),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Fate::Clean,
        }
    }

    fn opaque(&self, value: &Value) -> Fate {
        if names(value, self.gone) {
            Fate::Lost
        } else {
            Fate::Clean
        }
    }

    fn branch<'s>(&'s self, branches: &'s [Value], value: &Value) -> Option<&'s Value> {
        let mut candidates = self.schema.alternatives(branches, value).into_iter();
        let first = candidates.next()?;
        candidates.next().is_none().then_some(first)
    }

    fn object(&self, node: &Value, map: &mut Map<String, Value>) -> Fate {
        let properties = node.get("properties").and_then(Value::as_object);
        let patterned = node
            .get("patternProperties")
            .and_then(Value::as_object)
            .filter(|patterns| patterns.len() == 1)
            .and_then(|patterns| patterns.values().next());
        let values = node
            .get("additionalProperties")
            .filter(|schema| schema.is_object())
            .or(patterned);
        let required = node.get("required").and_then(Value::as_array);
        let mut fate = Fate::Clean;
        let mut lost = Vec::new();
        if values.is_some() {
            let before = map.len();
            map.retain(|key, _| {
                !self.gone.contains(key.as_str())
                    || properties.is_some_and(|properties| properties.contains_key(key))
            });
            if map.len() != before {
                fate = Fate::Kept;
                self.removed.set(true);
            }
        }
        for (key, value) in map.iter_mut() {
            let child = match properties
                .and_then(|properties| properties.get(key))
                .or(values)
            {
                Some(schema) => self.walk(schema, value),
                None => self.opaque(value),
            };
            match child {
                Fate::Lost
                    if self.marks.get()
                        && !required
                            .is_some_and(|keys| keys.contains(&Value::from(key.as_str()))) =>
                {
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

    fn array(&self, node: &Value, name: Option<&str>, items: &mut Vec<Value>) -> Fate {
        let family = name.map(family);
        let positions = node.get("prefixItems").and_then(Value::as_array);
        let members = node.get("items").filter(|schema| schema.is_object());
        let fates: Vec<Fate> = items
            .iter_mut()
            .enumerate()
            .map(|(at, item)| {
                match positions
                    .and_then(|positions| positions.get(at))
                    .or(members)
                {
                    Some(schema) => self.walk(schema, item),
                    None => self.opaque(item),
                }
            })
            .collect();
        if fates.iter().all(|fate| *fate == Fate::Clean) {
            return Fate::Clean;
        }
        if fates.contains(&Fate::Lost) {
            let unordered = family == Some(UNORDERED_MEMBERS)
                || (node.get("uniqueItems") == Some(&Value::Bool(true))
                    && family != Some(ORDERED_MEMBERS));
            let pairs = members
                .is_some_and(|schema| self.schema.resolve(schema).0.get("prefixItems").is_some());
            let removable = |item: &Value| {
                self.marks.get()
                    || unordered
                        && (!pairs
                            || family == Some(NAME_TABLE)
                            || item.get(0).is_some_and(|key| names(key, self.gone)))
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
            let least = node.get("minItems").and_then(Value::as_u64);
            if least.is_some_and(|least| cadmpeg_core::decode::u64_from_index(items.len()) < least)
            {
                return Fate::Lost;
            }
            self.removed.set(true);
        }
        if name == Some(UNORDERED_PICKS) && !Self::sort_picks(items) {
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
        if !names(value, self.gone) {
            return Fate::Clean;
        }
        let Some(pick) = value.as_object_mut() else {
            return Fate::Lost;
        };
        let lost: Vec<String> = pick
            .iter()
            .filter(|(_, item)| names(item, self.gone))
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
        let lost = names(value, self.gone) || (self.past_the_bound && !reads(value));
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
        if !names(value, self.gone) {
            return Fate::Clean;
        }
        let bare = cadmpeg_core::json!({"kind": "unknown"});
        let cached = value
            .get("cache")
            .filter(|cache| !names(cache, self.gone))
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
        if !names(value, self.gone) {
            return Fate::Clean;
        }
        let lost = |field: &str| {
            value
                .get("value")
                .and_then(|procedural| procedural.get(field))
                .is_some_and(|named| names(named, self.gone))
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
        if !names(value, self.gone) {
            return Fate::Clean;
        }
        let Some(entry) = value.as_object_mut() else {
            return Fate::Lost;
        };
        let native = entry
            .get("native")
            .is_some_and(|native| !native.is_null() && !names(native, self.gone));
        let name = entry.get("name").is_some_and(|name| names(name, self.gone));
        if native && name {
            entry.remove("name");
            Fate::Kept
        } else {
            Fate::Lost
        }
    }
}
