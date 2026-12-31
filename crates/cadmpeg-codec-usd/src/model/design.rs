// SPDX-License-Identifier: Apache-2.0
//! Reads the prims of the CAD design schemas into the design, drawing, and
//! process records (spec §19).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_core::read_session::{self, Repair};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::release_records;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::physics::material_data::MaterialData;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Builder;
use crate::design::record::{decode, Data, Element, Held, Link, Property, Sources};
use crate::design::table::{self, Form, Operand};
use crate::design::{
    factor, sketch, view, Arena, APPEARANCE, ARENAS, BODY, CONSTRAINT, DEFINITION, DESIGN, EDGE,
    ENTITY, FACE, FEATURE, HISTORY, MATERIAL, MATERIAL_DATA, MATERIAL_DATA_API, MESH, OCCURRENCE,
    OPERANDS, PARAMETER, PRIM_TYPES, REFERENCES, SKETCH, TOPOLOGY_NAMES, VERTEX,
};
use crate::schema::Issues;
use crate::stage::{Prim, Stage};
use crate::text::value::{Components, Typed};

const COMPONENT: &str = "cadmpeg:design:component";
const UNPRODUCED: &str = "cadmpeg:design:unproducedBodies";

/// The records of the elements of one B-rep prim.
#[derive(Debug, Default)]
pub(super) struct Elements {
    faces: BTreeMap<usize, String>,
    edges: BTreeMap<usize, String>,
    vertices: BTreeMap<usize, String>,
    pub(super) body: Option<String>,
}

impl Elements {
    pub(super) fn add(&mut self, key: &str, brep: &crate::brep::solid::Places) {
        let ids = |places: &[usize], id: &dyn Fn(usize) -> String| -> Vec<(usize, String)> {
            places
                .iter()
                .enumerate()
                .map(|(record, place)| (*place, id(record)))
                .collect()
        };
        self.faces.extend(ids(&brep.faces, &|record| {
            crate::ids::brep::face(key, record).to_string()
        }));
        self.edges.extend(ids(&brep.edges, &|record| {
            crate::ids::brep::edge(key, record).to_string()
        }));
        self.vertices.extend(ids(&brep.vertices, &|record| {
            crate::ids::brep::vertex(key, record).to_string()
        }));
    }
}

pub(super) fn is_design_type(name: Option<&str>) -> bool {
    name.is_some_and(|name| PRIM_TYPES.contains(&name))
}

/// Whether `prim` only groups prims of the design schemas.
pub(super) fn holds_only_design(stage: &Stage<'_>, prim: &Prim<'_>) -> bool {
    prim.type_name() == Some("Scope")
        && !prim.children.is_empty()
        && prim.children.iter().all(|child| {
            stage.prims.get(*child).is_some_and(|child| {
                is_design_type(child.type_name()) || holds_only_design(stage, child)
            })
        })
}

/// The identity of a reference that names no record.
fn unresolved(path: &str, element: Option<&Element>) -> String {
    let element = element.map_or_else(String::new, |element| {
        let index = element
            .index
            .map(|index| format!(":{index}"))
            .unwrap_or_default();
        format!("#{}{index}", element.kind)
    });
    crate::ids::unresolved(&format!("{path}{element}")).to_string()
}

struct Resolver<'r, 's, 'l> {
    stage: &'s Stage<'l>,
    /// The identity of the record of each design prim and joint prim.
    records: BTreeMap<&'s str, String>,
    /// The definition of each design.
    designs: BTreeMap<&'s str, String>,
    /// The path of the first prim of each definition key.
    first: &'r BTreeMap<String, String>,
    keys: &'r dyn Fn(&Prim<'_>) -> String,
    elements: &'r BTreeMap<String, Elements>,
    meshes: &'r BTreeMap<String, String>,
    /// Each identity that the record in hand names, and where.
    named: RefCell<BTreeMap<String, String>>,
    /// Each path that the record in hand names and that is no prim.
    missing: RefCell<BTreeSet<String>>,
}

impl Resolver<'_, '_, '_> {
    fn identity(&self, path: &str, element: Option<&Element>) -> String {
        if self.stage.find(path).is_none() {
            self.missing.borrow_mut().insert(path.to_owned());
        }
        let id = self
            .find(path, element)
            .unwrap_or_else(|| unresolved(path, element));
        self.named
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| path.to_owned());
        id
    }

    fn find(&self, path: &str, element: Option<&Element>) -> Option<String> {
        let Some(element) = element else {
            return self.records.get(path).cloned();
        };
        if element.kind == DEFINITION {
            if let Some(definition) = self.designs.get(path) {
                return Some(definition.clone());
            }
        }
        let prim = self.stage.find(path)?;
        let key = (self.keys)(prim);
        let first = self.first.get(&key).map_or(path, String::as_str);
        let index = || usize::try_from(element.index?).ok();
        let elements = || self.elements.get(first);
        Some(match element.kind.as_str() {
            DEFINITION => crate::ids::definition(&key).to_string(),
            OCCURRENCE if prim.in_instance.is_some() => crate::ids::occurrence(first).to_string(),
            OCCURRENCE => crate::ids::occurrence(path).to_string(),
            BODY => elements()
                .and_then(|elements| elements.body.clone())
                .or_else(|| {
                    let child = prim
                        .children
                        .iter()
                        .filter_map(|child| self.stage.prims.get(*child))
                        .find(|child| crate::brep::solid::is_brep_type(child.type_name()))?;
                    let key = (self.keys)(child);
                    let first = self.first.get(&key).unwrap_or(&child.path);
                    self.elements.get(first)?.body.clone()
                })
                .unwrap_or_else(|| crate::ids::body(&key).to_string()),
            FACE => match index() {
                Some(index) => elements()?.faces.get(&index)?.clone(),
                None => crate::ids::face(&key).to_string(),
            },
            EDGE => elements()?.edges.get(&index()?)?.clone(),
            VERTEX => elements()?.vertices.get(&index()?)?.clone(),
            MESH => self
                .meshes
                .get(first)
                .cloned()
                .unwrap_or_else(|| crate::ids::tessellation(&key).to_string()),
            APPEARANCE => crate::ids::appearance(path).to_string(),
            MATERIAL => crate::ids::physical_material(path).to_string(),
            ENTITY | CONSTRAINT => {
                crate::ids::sketch_part(&element.kind, path, index()?).to_string()
            }
            _ => return None,
        })
    }
}

/// The references of one prim.
struct Links<'r> {
    resolver: &'r Resolver<'r, 'r, 'r>,
    targets: Vec<String>,
}

impl Sources for Links<'_> {
    fn identity(&mut self, link: &Link) -> Result<String, String> {
        let path = usize::try_from(link.prim)
            .ok()
            .and_then(|index| self.targets.get(index))
            .ok_or_else(|| format!("{REFERENCES} has no target {}", link.prim))?;
        Ok(self.resolver.identity(path, link.element.as_ref()))
    }

    fn parameter(&mut self, path: &str) -> Result<String, String> {
        let (prim, _) = path
            .rsplit_once('.')
            .ok_or_else(|| format!("{path} names no property"))?;
        Ok(self.resolver.identity(prim, None))
    }
}

struct SketchIds<'r> {
    resolver: &'r Resolver<'r, 'r, 'r>,
    path: &'r str,
    parameters: Vec<String>,
}

impl sketch::Identities for SketchIds<'_> {
    fn entity(&self, place: usize) -> String {
        crate::ids::sketch_part(ENTITY, self.path, place).to_string()
    }

    fn parameter(&self, place: usize) -> Option<String> {
        Some(self.resolver.identity(self.parameters.get(place)?, None))
    }
}

fn data(typed: Typed) -> Option<Data> {
    let width = typed.width();
    let array = typed.array;
    let one = |count: usize| !array && count == 1;
    Some(match typed.components {
        Components::Bools(values) if one(values.len()) => Data::Bool(values[0]),
        Components::Bools(values) => Data::Bools(values),
        Components::Integers(values) if one(values.len()) => match i64::try_from(values[0]) {
            Ok(value) => Data::Integer(value),
            Err(_) => Data::Unsigned(u64::try_from(values[0]).ok()?),
        },
        Components::Integers(values) => Data::Integers(
            values
                .into_iter()
                .map(i64::try_from)
                .collect::<Result<_, _>>()
                .ok()?,
        ),
        Components::Reals(values) if one(values.len()) => Data::Real(values[0]),
        Components::Reals(values) if array && width > 1 => Data::Vectors(width, values),
        Components::Reals(values) if array => Data::Reals(values),
        Components::Reals(values) => Data::Vector(values),
        Components::Texts(values) if one(values.len()) => {
            Data::Text(values.into_iter().next().unwrap_or_default())
        }
        Components::Texts(values) => Data::Texts(values),
    })
}

/// The operand that the property holds, or the reason that it holds none.
fn operand(form: Form, data: &Data, resolver: &Resolver<'_, '_, '_>) -> Option<Operand> {
    let triple = |values: &[f64]| <[f64; 3]>::try_from(values).ok();
    Some(match (form, data) {
        (Form::Token(allowed), Data::Text(token)) if allowed.contains(&token.as_str()) => {
            Operand::Token(token.clone())
        }
        (Form::Text, Data::Text(text)) => Operand::Text(text.clone()),
        (Form::CountDimension, Data::Integer(value)) => Operand::Count(*value),
        (Form::BooleanDimension, Data::Bool(value)) => Operand::Bool(*value),
        (
            Form::LengthDimension | Form::AngleDimension | Form::RatioDimension,
            Data::Real(value),
        ) => Operand::Real(*value),
        (
            Form::LengthDimension | Form::AngleDimension | Form::RatioDimension,
            Data::Driven(_, path),
        ) => Operand::Driven(resolver.identity(path.rsplit_once('.')?.0, None)),
        (Form::Point, Data::Vector(values)) => Operand::Point(triple(values)?),
        (Form::Direction, Data::Vector(values)) => Operand::Direction(triple(values)?),
        _ => return None,
    })
}

/// The values of the properties of `prim` that a design schema can state, and
/// the names of its own properties and relationships.
fn held<'p>(prim: &'p Prim<'_>, issues: &mut Issues) -> (Held, Vec<&'p str>) {
    let mut held = Held::default();
    let mut stated = Vec::new();
    for name in prim.property_names() {
        let own = name.starts_with("cadmpeg:");
        if !own && name != "xformOp:transform" {
            continue;
        }
        let Some(typed) = crate::schema::attribute(prim, name, issues) else {
            if own && !prim.relationship_targets(name).is_empty() {
                stated.push(name);
            }
            continue;
        };
        if own {
            stated.push(name);
        }
        let mut data = data(typed);
        if let Some(path) = prim.connections(name).into_iter().next() {
            data = Some(match data {
                Some(Data::Real(value)) => Data::Driven(value, path),
                _ => Data::Driven(f64::NAN, path),
            });
        }
        if let Some(data) = data {
            held.insert(name, data);
        }
    }
    (held, stated)
}

/// The operands of a prim whose records name no prim.
struct Unlinked;

impl Sources for Unlinked {
    fn identity(&mut self, _: &Link) -> Result<String, String> {
        Err("material data names no prim".to_owned())
    }

    fn parameter(&mut self, path: &str) -> Result<String, String> {
        Err(format!("{path} drives no value of material data"))
    }
}

fn operands(held: &Held, sources: &mut dyn Sources) -> Result<Value, String> {
    let prefix = format!("{OPERANDS}:");
    let properties = held.names().filter_map(|name| {
        Some(Property {
            name: name.strip_prefix(&prefix)?.to_owned(),
            data: held.take(name, |data| Some(data.clone()))?,
        })
    });
    decode(properties, sources)
}

/// The engineering data of a physical material (spec §16.6), and the names of
/// the properties of the prim that it does not hold.
pub(super) fn material_data(
    prim: &Prim<'_>,
    issues: &mut Issues,
) -> Result<Option<(MaterialData, Vec<String>)>, String> {
    if !prim.api_schemas().contains(MATERIAL_DATA_API) {
        return Ok(None);
    }
    let (held, stated) = held(prim, issues);
    let mut record = operands(&held, &mut Unlinked)?;
    for (field, _, name) in MATERIAL_DATA {
        if let Some(text) = held.text(name) {
            table::put(&mut record, field, Value::from(text));
        }
    }
    for list in ["other_designations", "similar_to", "sources", "properties"] {
        if table::at(&record, list).is_none() {
            table::put(&mut record, list, Value::Array(Vec::new()));
        }
    }
    let unread = stated.into_iter().filter(|name| !held.is_taken(name));
    let unread = unread.map(str::to_owned).collect();
    Ok(Some((typed(record)?, unread)))
}

fn put_token(record: &mut Value, held: &Held, name: &str, path: &str) {
    if let Some(token) = held.text(name) {
        table::put(record, path, Value::from(table::snake(token)));
    }
}

struct Reading<'r> {
    prim: &'r Prim<'r>,
    held: Held,
    resolver: &'r Resolver<'r, 'r, 'r>,
    /// The definition whose design holds the prim.
    owner: String,
    units: f64,
    /// The first `Camera` prim below the prim.
    camera: Option<&'r Prim<'r>>,
    camera_issues: RefCell<Issues>,
    camera_unread: RefCell<Vec<String>>,
}

impl Reading<'_> {
    fn targets(&self, name: &str) -> Vec<String> {
        self.held.note(name);
        self.prim.relationship_targets(name)
    }

    /// The identities of the prims of relationship `name`, where each is
    /// `element` of its prim.
    fn identities(&self, name: &str, element: Option<&str>) -> Vec<Value> {
        let element = element.map(|kind| Element {
            kind: kind.to_owned(),
            index: None,
        });
        self.targets(name)
            .iter()
            .map(|path| Value::from(self.resolver.identity(path, element.as_ref())))
            .collect()
    }

    fn first(&self, name: &str, element: Option<&str>) -> Option<Value> {
        self.identities(name, element).into_iter().next()
    }

    fn record(&self) -> Result<Value, String> {
        operands(
            &self.held,
            &mut Links {
                resolver: self.resolver,
                targets: self.targets(REFERENCES),
            },
        )
    }

    fn view_camera(&self, camera: &Prim<'_>) -> Result<Value, String> {
        let mut issues = self.camera_issues.borrow_mut();
        let mut unread = self.camera_unread.borrow_mut();
        let read = view::read(camera, self.units, &mut issues, &mut unread)?;
        if issues.malformed.is_empty() {
            return Ok(read);
        }
        let malformed = issues.malformed.iter();
        Err(super::joined(
            malformed.map(|(property, reason)| format!("{property}: {reason}")),
        ))
    }

    fn name(&self, record: &mut Value, path: &str) {
        match table::at(record, path) {
            Some(Value::Null) => {
                table::take(record, path);
            }
            Some(_) => {}
            None => {
                let name = self
                    .prim
                    .metadata_text("displayName")
                    .unwrap_or(&self.prim.name);
                table::put(record, path, Value::from(name));
            }
        }
    }

    fn scope(&self, record: &mut Value) {
        if table::at(record, "scope").is_none() {
            table::put(record, "scope", Value::from(self.owner.clone()));
        }
    }

    fn members(&self, name: &str) -> Vec<Value> {
        self.targets(name)
            .iter()
            .map(|path| {
                let kind = match self.resolver.stage.find(path).and_then(Prim::type_name) {
                    Some(HISTORY) => "container",
                    _ => "feature",
                };
                json!({ "kind": kind, "value": self.resolver.identity(path, None) })
            })
            .collect()
    }

    fn design(&self, record: &mut Value) {
        self.held.note(COMPONENT);
        table::put(record, "definition", Value::from(self.owner.clone()));
        for (name, field, element) in [
            ("cadmpeg:design:histories", "roots", None),
            (UNPRODUCED, "unproduced", Some(BODY)),
        ] {
            if table::at(record, field).is_none() {
                table::put(record, field, Value::Array(self.identities(name, element)));
            }
        }
        for (field, empty) in [
            ("active_arrangements", json!([])),
            ("current", json!([])),
            ("occurrences", json!({})),
        ] {
            if table::at(record, field).is_none() {
                table::put(record, field, empty);
            }
        }
    }

    fn history(&self, record: &mut Value) {
        put_token(record, &self.held, "cadmpeg:history:order", "kind");
        put_token(record, &self.held, "cadmpeg:history:role", "value/kind");
        self.name(record, "value/name");
        if table::at(record, "value/members").is_none() {
            let members = self.members("cadmpeg:history:members");
            table::put(record, "value/members", Value::Array(members));
        }
        if let Some(first) = self.first("cadmpeg:history:rollbackBefore", None) {
            table::put(record, "value/rollback/value/value", first);
        }
        if table::at(record, "kind").and_then(Value::as_str) == Some("ordered") {
            for (field, value) in [
                ("value/rollback", json!({ "kind": "end" })),
                ("value/folders", json!([])),
            ] {
                match table::at(record, field) {
                    None => {
                        table::put(record, field, value);
                    }
                    Some(Value::Null) => {
                        table::take(record, field);
                    }
                    Some(_) => {}
                }
            }
        }
    }

    fn parameter(&self, record: &mut Value) -> Result<(), String> {
        self.name(record, "name");
        self.scope(record);
        let held = &self.held;
        put_token(record, held, "cadmpeg:parameter:kind", "kind/kind");
        let mut exponents = None;
        let dimension = held.take("cadmpeg:parameter:dimension", |data| match data {
            Data::Integers(dimension) => <[i64; 4]>::try_from(dimension.as_slice()).ok(),
            _ => None,
        });
        if let Some([length, mass, angle, time]) = dimension {
            table::put(
                record,
                "kind/value",
                json!({ "length": length, "mass": mass, "angle": angle, "time": time }),
            );
            exponents = crate::design::exponents(record);
        }
        if table::at(record, "unit").is_none() {
            let unit = held.take("cadmpeg:parameter:displayUnit", |data| match data {
                Data::Text(symbol) => table::display_unit(symbol, exponents?),
                _ => None,
            });
            if let Some(unit) = unit {
                table::put(record, "unit", unit);
            }
        }
        let factor = factor(exponents, self.units);
        for (name, kind) in [
            ("value", "number"),
            ("integerValue", "integer"),
            ("booleanValue", "boolean"),
            ("textValue", "text"),
        ] {
            let value = held.take(&format!("cadmpeg:parameter:{name}"), |data| {
                Some(match (kind, data) {
                    ("number", Data::Real(value)) => Value::from(value * factor),
                    ("integer", Data::Integer(value)) => Value::from(*value),
                    ("boolean", Data::Bool(value)) => Value::from(*value),
                    ("text", Data::Text(text)) => Value::from(text.clone()),
                    _ => return None,
                })
            });
            if let Some(value) = value {
                table::put(record, "value", json!({ "kind": kind, "value": value }));
            }
        }
        let unset = matches!(held.peek("cadmpeg:parameter:definition"),
            Some(Data::Text(definition)) if definition == "unset");
        if !(unset && table::at(record, "value").is_some()) {
            put_token(
                record,
                held,
                "cadmpeg:parameter:definition",
                "definition/kind",
            );
        }
        if held
            .text("cadmpeg:expression:value:language")
            .is_some_and(|name| name != "cadmpeg")
        {
            return Err("the formula is in a language that has no reading".to_owned());
        }
        if let Some(text) = held.text("cadmpeg:expression:value:text") {
            let refs: Vec<Value> = self
                .identities("cadmpeg:expression:value:inputs", None)
                .into_iter()
                .map(|id| json!({ "target": { "kind": "parameter", "value": id } }))
                .collect();
            table::put(
                record,
                "definition/value",
                json!({
                    "kind": "neutral",
                    "value": { "text": text, "refs": refs, "measures": [] },
                }),
            );
        }
        if table::at(record, "definition").is_none() {
            table::put_literal_definition(record)?;
        }
        if let Some(owner) = self.first("cadmpeg:parameter:owner", None) {
            table::put(record, "owner/value", owner);
        }
        if let Some(comment) = held.text("cadmpeg:parameter:comment") {
            table::put(record, "comment", Value::from(comment));
        }
        for field in ["native_options", "source_settings"] {
            if table::at(record, field).is_none() {
                table::put(record, field, json!({}));
            }
        }
        Ok(())
    }

    fn feature(&self, record: &mut Value) {
        if let Some(operands) = table::take(record, table::ENCODED_OPERATION) {
            table::put(record, table::OPERATION, operands);
        }
        self.name(record, "name");
        let held = &self.held;
        let suppressed = held.take("cadmpeg:feature:suppressed", |data| match data {
            Data::Bool(suppressed) => Some(suppressed),
            _ => None,
        });
        if let Some(suppressed) = suppressed {
            let value = table::restored(
                Form::BooleanDimension,
                Operand::Bool(*suppressed),
                self.units,
            );
            table::put(record, "suppressed", value);
        }
        if let Some(driver) = self.first("cadmpeg:feature:drivenBy", None) {
            table::put(record, "driven_by/value", driver);
        }
        if let Some(component) = self.first("cadmpeg:feature:component", Some(DEFINITION)) {
            table::put(record, "component", component);
        }
        let Some(operation) = held.text("cadmpeg:feature:operation").map(table::snake) else {
            return;
        };
        table::put(
            record,
            "definition/operation/kind",
            Value::from(operation.clone()),
        );
        if let Some(kind) = held.text("cadmpeg:feature:sourceType") {
            table::put(record, "definition/operation/value/kind", Value::from(kind));
        }
        let base = table::OPERATION;
        let mut value = table::take(record, base).unwrap_or_else(|| json!({}));
        if let Some(row) = table::selector(&operation) {
            self.row(&mut value, row, 0);
        }
        if self
            .held
            .names()
            .any(|name| name == "cadmpeg:extrude:symmetry")
            && table::at(&value, "span").is_none()
        {
            table::put(&mut value, "span/kind", Value::from("symmetric"));
        }
        let sets = self.sets(&operation);
        if table::at(record, "unstated").is_none() {
            table::complete(&operation, sets, &mut value);
        }
        self.rows(&operation, &mut value);
        table::complete_sets(&operation, &mut value);
        // A member that the sets imply selects more rows.
        self.rows(&operation, &mut value);
        if operation == "fillet" {
            self.stations(&mut value, sets);
        }
        if value != json!({}) {
            table::put(record, base, value);
        }
    }

    fn rows(&self, operation: &str, value: &mut Value) {
        for row in table::rows(operation, value) {
            let sets = if row.path.contains('#') {
                table::at(value, row.path.split('/').next().unwrap_or_default())
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len)
            } else {
                1
            };
            for index in 0..sets {
                self.row(value, row, index);
            }
        }
    }

    /// Reads the stations of the variable fillet sets.
    fn stations(&self, value: &mut Value, sets: usize) {
        for index in 0..sets {
            let name = |member: &str| format!("cadmpeg:fillet:set{index}:{member}");
            let reals = |member: &str| {
                self.held.peek(&name(member)).and_then(|data| match data {
                    Data::Reals(values) => Some(values.as_slice()),
                    _ => None,
                })
            };
            let (Some(stations), Some(radii)) = (reals("stations"), reals("stationRadii")) else {
                continue;
            };
            let radii: Vec<f64> = radii.iter().map(|radius| radius * self.units).collect();
            if table::put_stations(value, index, stations, &radii) {
                self.held.note(&name("stations"));
                self.held.note(&name("stationRadii"));
            }
        }
    }

    /// The number of instances of the schema of the sets of `operation`.
    fn sets(&self, operation: &str) -> usize {
        let named = |index: usize| {
            let prefix = format!("cadmpeg:{operation}:set{index}:");
            self.held.names().any(|name| name.starts_with(&prefix))
        };
        let mut count = 0_usize;
        while named(count) {
            let Some(next) = count.checked_add(1) else {
                break;
            };
            count = next;
        }
        count
    }

    fn row(&self, value: &mut Value, row: &table::Row, index: usize) {
        let named = |text: &str| text.replace('#', &index.to_string());
        if let Some((path, kind)) = row.when {
            if table::at(value, &named(path)).and_then(Value::as_str) != Some(kind) {
                return;
            }
        }
        let held = self.held.take(&named(row.property), |data| {
            operand(row.form, data, self.resolver)
        });
        if let Some(operand) = held {
            table::put(
                value,
                &named(row.path),
                table::restored(row.form, operand, self.units),
            );
        }
    }

    /// Puts the transform of the prim back as the solved plane of a planar
    /// sketch.
    fn sketch_plane(&self, record: &mut Value) {
        let mut identity = vec![0.0; 16];
        for at in [0, 5, 10, 15] {
            identity[at] = 1.0;
        }
        let stated = table::at(record, "plane").is_some();
        let matrix = match self.held.peek("xformOp:transform") {
            Some(Data::Vector(matrix)) => matrix,
            _ if stated => return,
            _ => &identity,
        };
        if !stated {
            let plane = json!({ "kind": "placed", "after": [], "inputs": [], "resolved_in": {} });
            table::put(record, "plane", plane);
        }
        let row = |at: usize, factor: f64| {
            let row_start = at.checked_mul(4)?;
            let row_end = row_start.checked_add(3)?;
            let row = matrix.get(row_start..row_end)?;
            Some(json!({ "x": row[0] * factor, "y": row[1] * factor, "z": row[2] * factor }))
        };
        if let (Some(x), Some(y), Some(z), Some(origin)) =
            (row(0, 1.0), row(1, 1.0), row(2, 1.0), row(3, self.units))
        {
            table::put(
                record,
                "plane/resolved",
                json!({ "origin": origin, "x_axis": x, "y_axis": y, "z_axis": z }),
            );
        }
    }

    fn sketch(&self, record: &mut Value) -> Result<bool, String> {
        // The feature that owns a sketch has the name.
        if table::at(record, "owner").is_none() || table::at(record, "name").is_some() {
            self.name(record, "name");
        }
        if self.held.text("cadmpeg:sketch:space") != Some("spatial") {
            self.sketch_plane(record);
        }
        let ids = SketchIds {
            resolver: self.resolver,
            path: &self.prim.path,
            parameters: self.targets(sketch::PARAMETERS),
        };
        sketch::unpack(record, &self.held, self.units, &ids)
    }
}

/// Reads `value` as a record. The members of a set stand in the order of the
/// identities of the source document, so the read sorts them again.
fn typed<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    let (record, repairs) =
        read_session::run(|| cadmpeg_core::serde_erase::json::from_value(value));
    match repairs
        .into_iter()
        .find(|repaired| repaired.repair != Repair::Spelling)
    {
        Some(repaired) => Err(repaired.what),
        None => record.map_err(|error| error.to_string()),
    }
}

/// Whether a container below `roots` lists `feature`.
fn lists(containers: &[Container], roots: &[ContainerId], feature: &FeatureId) -> bool {
    let mut open: Vec<&ContainerId> = roots.iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        let members = containers
            .iter()
            .filter(|container| container.id() == id)
            .flat_map(Container::members);
        for member in members {
            match member {
                Member::Feature(listed) if listed == feature => return true,
                Member::Feature(_) => {}
                Member::Container(container) => open.push(container),
            }
        }
    }
    false
}

/// A design record that the decode has not, and the ids that went with it.
struct Lost {
    id: Identity,
    path: String,
    reason: String,
    gone: BTreeSet<String>,
}

/// What the read of the design prims leaves for the whole design.
#[derive(Default)]
struct Pass {
    lost: Vec<Lost>,
    /// Each identity that a record names, and where.
    named: BTreeMap<String, String>,
    /// The definitions whose design does not state its unproduced bodies.
    open: Vec<ProductDefinitionId>,
    /// The features that name the component of their own design.
    own: BTreeSet<String>,
}

impl Builder<'_, '_, '_, '_> {
    /// Whether the stage has a design prim that the depth of the decode
    /// asks for.
    pub(super) fn reads_design(&self) -> bool {
        self.ctx.depth() >= DecodeDepth::Design
    }

    /// Reads the design prims, and groups the joints that no history lists.
    pub(super) fn design(&mut self) -> Result<(), CodecError> {
        let joints = std::mem::take(&mut self.ir.design.features);
        let stage = self.stage;
        let prims: Vec<&Prim<'_>> = stage
            .prims
            .iter()
            .filter(|prim| is_design_type(prim.type_name()))
            .collect();
        let pass = if prims.is_empty() {
            Pass::default()
        } else {
            self.design_prims(&prims)?
        };
        let listed: BTreeSet<&str> = self
            .ir
            .design
            .containers
            .iter()
            .flat_map(Container::members)
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature.as_str()),
                Member::Container(_) => None,
            })
            .collect();
        let (mut held, loose): (Vec<_>, Vec<_>) = joints
            .into_iter()
            .partition(|joint| listed.contains(joint.id.as_str()));
        // The design of a definition lists the joints of that definition.
        for joint in &mut held {
            let owner = self.ir.design.scopes.iter().find(|scope| {
                joint.component.as_ref() == Some(&scope.definition)
                    && lists(&self.ir.design.containers, &scope.roots, &joint.id)
            });
            if owner.is_some() {
                joint.component = None;
            }
        }
        self.ir.design.features.extend(held);
        if !loose.is_empty() {
            self.ir
                .add_scope_group(&crate::ids::stage(), crate::ids::joint_group(), loose);
            self.admit("usd_joint_scope")?;
        }
        self.release_lost(pass.lost, pass.named)?;
        self.settle_designs(pass.open, &pass.own);
        Ok(())
    }

    fn design_prims(&mut self, prims: &[&Prim<'_>]) -> Result<Pass, CodecError> {
        let stage = self.stage;
        let mut keys: BTreeMap<String, String> = BTreeMap::new();
        for prim in &stage.prims {
            let key = self.definition_key(prim);
            keys.insert(prim.path.clone(), key);
        }
        let key = |prim: &Prim<'_>| keys.get(&prim.path).cloned().unwrap_or_default();
        let mut records: BTreeMap<&str, String> = self
            .joint_paths
            .iter()
            .map(|(path, feature)| (path.as_str(), feature.to_string()))
            .collect();
        for prim in prims {
            let kind = prim.type_name().unwrap_or_default();
            if let Some(id) = crate::ids::design(kind, &prim.path) {
                records.insert(&prim.path, id.to_string());
            }
        }
        let mut designs: BTreeMap<&str, String> = BTreeMap::new();
        for prim in prims {
            if prim.type_name() != Some(DESIGN) {
                continue;
            }
            let component = prim
                .relationship_targets(COMPONENT)
                .into_iter()
                .next()
                .and_then(|path| stage.find(&path))
                .or_else(|| stage.prims.get(prim.parent?));
            let definition: ProductDefinitionId = match component {
                Some(component) => crate::ids::definition(&key(component)),
                None => crate::ids::stage(),
            };
            designs.insert(&prim.path, definition.to_string());
        }
        let resolver = Resolver {
            stage,
            records,
            designs,
            first: &self.first_paths,
            keys: &key,
            elements: &self.elements,
            meshes: &self.fallback_ids,
            named: RefCell::default(),
            missing: RefCell::default(),
        };
        let mut pass = Pass::default();
        let mut named = BTreeMap::new();
        for prim in prims {
            let since = self.issues.malformed.len();
            let (held, stated) = held(prim, &mut self.issues);
            let mut owner = None;
            let mut above = Some(*prim);
            while let Some(at) = above {
                if let Some(definition) = resolver.designs.get(at.path.as_str()) {
                    owner = Some(definition.clone());
                    break;
                }
                above = at.parent.and_then(|parent| stage.prims.get(parent));
            }
            let owner = owner.unwrap_or_else(|| crate::ids::stage().to_string());
            let camera = prim
                .children
                .iter()
                .filter_map(|child| stage.prims.get(*child))
                .find(|child| child.type_name() == Some(view::CAMERA));
            let reading = Reading {
                prim,
                held,
                resolver: &resolver,
                owner: owner.clone(),
                units: self.scale,
                camera,
                camera_issues: RefCell::default(),
                camera_unread: RefCell::default(),
            };
            let malformed = self.issues.malformed.get(since..).unwrap_or_default();
            let outcome = if malformed.is_empty() {
                reading.read()
            } else {
                Err(super::joined(
                    malformed
                        .iter()
                        .map(|(property, reason)| format!("{property}: {reason}")),
                ))
            };
            self.issues.extend(reading.camera_issues.take());
            for name in reading.camera_unread.take() {
                let entry = self.tallies.unread_properties.entry(name).or_default();
                *entry = entry.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("unread property count overflows")
                })?;
            }
            let names = resolver.named.take();
            let missing = resolver.missing.take();
            let outcome = outcome.and_then(|record| match missing.first() {
                Some(path) => Err(format!("a reference names {path}, which is no prim")),
                None => Ok(record),
            });
            if let Ok(Record::Feature(record)) = &outcome {
                let text = |path: &str| table::at(record, path).and_then(Value::as_str);
                if text("component") == Some(owner.as_str()) {
                    pass.own.extend(text("id").map(str::to_owned));
                }
            }
            let outcome = outcome.and_then(|record| record.add(self.ir, &mut pass.open));
            match outcome {
                Ok(()) => {
                    self.transferred = true;
                    named.extend(names);
                    for name in stated {
                        if !reading.held.is_taken(name) {
                            let entry = self
                                .tallies
                                .unread_properties
                                .entry(name.to_owned())
                                .or_default();
                            if let Some(next) = entry.checked_add(1) {
                                *entry = next;
                            }
                        }
                    }
                    self.tallies.schemas(prim, table::reads_schema);
                }
                Err(reason) => {
                    let id = crate::ids::design(prim.type_name().unwrap_or_default(), &prim.path)
                        .unwrap_or_else(|| crate::ids::unresolved(&prim.path));
                    pass.lost.push(Lost {
                        path: prim.path.clone(),
                        gone: BTreeSet::from([id.to_string()]),
                        id,
                        reason,
                    });
                }
            }
        }
        pass.named = named;
        self.admit("usd_design")?;
        Ok(pass)
    }

    /// Gives up the records of `lost` and the ids of `named` that no record
    /// has, with the records that need one of them (CADIR §3.3).
    fn release_lost(
        &mut self,
        mut lost: Vec<Lost>,
        named: BTreeMap<String, String>,
    ) -> Result<(), CodecError> {
        let mut held = cadmpeg_ir::codec::write::record_ids(self.ir);
        held.extend(self.joint_paths.values().map(ToString::to_string));
        for (id, path) in named {
            if held.contains(&id) {
                continue;
            }
            if let Some(lost) = lost.iter_mut().find(|lost| lost.path == path) {
                lost.gone.insert(id);
            } else if let Ok(record) = Identity::new(id.clone()) {
                lost.push(Lost {
                    id: record,
                    reason: format!(
                        "a design record names a part of {path} that the decode has no record for"
                    ),
                    path,
                    gone: BTreeSet::from([id]),
                });
            }
        }
        let gone: Vec<BTreeSet<String>> = lost.iter().map(|lost| lost.gone.clone()).collect();
        let released =
            release_records(self.ctx, self.ir, gone.iter().flatten().cloned().collect())?;
        for (lost, share) in lost.into_iter().zip(released.shares(&gone)) {
            let ids = |ids: BTreeSet<String>| ids.into_iter().flat_map(Identity::new);
            self.tallies.given_up.push(
                GivenUpRecord::new(lost.id, Cause::Undecoded, lost.reason)
                    .dropping(ids(share.dropped))
                    .marking(ids(share.marked)),
            );
        }
        Ok(())
    }

    /// States the unproduced bodies of the designs of `open`, and takes the
    /// component of a feature of `own` whose design has one component.
    fn settle_designs(&mut self, open: Vec<ProductDefinitionId>, own: &BTreeSet<String>) {
        // The span of a design ends at a definition with a design of its own, so
        // this needs each design of the stage.
        for definition in open {
            let Some(at) =
                (self.ir.design.scopes.iter()).position(|scope| scope.definition == definition)
            else {
                continue;
            };
            let bodies = self.ir.unproduced_bodies(&self.ir.design.scopes[at]);
            self.ir.design.scopes[at].unproduced = bodies;
        }
        if !own.is_empty() {
            // A feature names a component only in a design of more than one.
            let spans = self.ir.spanned_definitions_of_scopes();
            for feature in &mut self.ir.design.features {
                let alone = feature.component.as_ref().is_some_and(|component| {
                    spans
                        .get(component.as_str())
                        .is_some_and(|span| span.len() == 1)
                });
                if alone && own.contains(feature.id.as_str()) {
                    feature.component = None;
                }
            }
        }
    }
}

/// A record in the form of its arena.
enum Record {
    /// A design that only names its definition.
    Bare,
    Design {
        record: Value,
        /// Whether the prim tells which bodies no feature produces.
        bodies: bool,
    },
    History(Value),
    Parameter(Value),
    Feature(Value),
    Sketch {
        path: String,
        record: Value,
        spatial: bool,
    },
    Names(Value),
    Arena(&'static Arena, Value),
}

impl Reading<'_> {
    fn read(&self) -> Result<Record, String> {
        let kind = self.prim.type_name().unwrap_or_default();
        let mut record = self.record()?;
        let id = crate::ids::design(kind, &self.prim.path);
        let id = Value::from(id.map(|id| id.to_string()).unwrap_or_default());
        Ok(match kind {
            DESIGN => {
                let bare = record == json!({}) && self.prim.children.is_empty();
                self.design(&mut record);
                let holds = ["roots", "unproduced"].iter().any(|field| {
                    record
                        .get(*field)
                        .and_then(Value::as_array)
                        .is_some_and(|held| !held.is_empty())
                });
                if bare && !holds {
                    Record::Bare
                } else {
                    let bodies = !self.targets(UNPRODUCED).is_empty()
                        || self
                            .held
                            .names()
                            .any(|name| name.starts_with("cadmpeg:op:unproduced"));
                    Record::Design { record, bodies }
                }
            }
            HISTORY => {
                self.history(&mut record);
                table::put(&mut record, "value/id", id);
                Record::History(record)
            }
            PARAMETER => {
                self.parameter(&mut record)?;
                table::put(&mut record, "id", id);
                Record::Parameter(record)
            }
            FEATURE => {
                self.feature(&mut record);
                table::put(&mut record, "id", id);
                Record::Feature(record)
            }
            SKETCH => {
                let spatial = self.sketch(&mut record)?;
                table::put(&mut record, "id", id);
                Record::Sketch {
                    path: self.prim.path.clone(),
                    record,
                    spatial,
                }
            }
            TOPOLOGY_NAMES => {
                Record::Names(table::take(&mut record, "names").unwrap_or_else(|| json!([])))
            }
            _ => {
                let domain = self.held.text("cadmpeg:record:domain").unwrap_or_default();
                let record_type = self
                    .held
                    .text("cadmpeg:record:recordType")
                    .unwrap_or_default();
                let arena = ARENAS
                    .iter()
                    .find(|arena| arena.domain == domain && arena.record_type == record_type)
                    .ok_or_else(|| {
                        format!("no record of domain {domain:?} has the type {record_type:?}")
                    })?;
                if arena.named {
                    self.name(&mut record, "name");
                }
                if arena.scoped {
                    self.scope(&mut record);
                }
                if arena.field == "saved_views" && table::at(&record, "camera").is_none() {
                    if let Some(camera) = self.camera {
                        table::put(&mut record, "camera", self.view_camera(camera)?);
                    }
                }
                table::put(&mut record, "id", id);
                Record::Arena(arena, record)
            }
        })
    }
}

impl Record {
    /// Adds the record to `ir`, and the definition of a design that does not
    /// state its unproduced bodies to `open`.
    fn add(
        self,
        ir: &mut cadmpeg_ir::CadIr,
        open: &mut Vec<ProductDefinitionId>,
    ) -> Result<(), String> {
        if let Self::Design { record, bodies } = self {
            let scope: DesignScope = typed(record)?;
            if !bodies {
                open.push(scope.definition.clone());
            }
            ir.design.scopes.push(scope);
            return Ok(());
        }
        let design = &mut ir.design;
        match self {
            Self::Bare | Self::Design { .. } => {}
            Self::History(value) => design.containers.push(typed(value)?),
            Self::Parameter(value) => design.parameters.push(typed(value)?),
            Self::Feature(value) => design.features.push(typed(value)?),
            Self::Sketch {
                path,
                mut record,
                spatial,
            } => {
                let id = record.get("id").cloned().unwrap_or_default();
                let mut parts = |field: &str, kind: &str| -> Vec<Value> {
                    let Some(Value::Array(mut items)) = table::take(&mut record, field) else {
                        return Vec::new();
                    };
                    for (place, item) in items.iter_mut().enumerate() {
                        let part = crate::ids::sketch_part(kind, &path, place);
                        table::put(item, "id", Value::from(part.to_string()));
                        table::put(item, "sketch", id.clone());
                    }
                    items
                };
                let entities = Value::Array(parts(sketch::ENTITIES, ENTITY));
                let constraints = Value::Array(parts(sketch::CONSTRAINTS, CONSTRAINT));
                if spatial {
                    let entities: Vec<_> = typed(entities)?;
                    let constraints: Vec<_> = typed(constraints)?;
                    design.spatial_sketches.push(typed(record)?);
                    design.spatial_sketch_entities.extend(entities);
                    design.spatial_sketch_constraints.extend(constraints);
                } else {
                    let entities: Vec<_> = typed(entities)?;
                    let constraints: Vec<_> = typed(constraints)?;
                    design.sketches.push(typed(record)?);
                    design.sketch_entities.extend(entities);
                    design.sketch_constraints.extend(constraints);
                }
            }
            Self::Names(value) => design.names = typed(value)?,
            Self::Arena(arena, value) => add_record(ir, arena, value)?,
        }
        Ok(())
    }
}

macro_rules! arenas {
    ($ir:ident, $arena:ident, $value:ident, $($home:ident.$field:ident)*) => {
        match ($arena.home, $arena.field) {
            $((stringify!($home), stringify!($field)) => {
                $ir.$home.$field.push(typed($value)?);
            })*
            (home, field) => return Err(format!("no arena {home}.{field}")),
        }
    };
}

fn add_record(ir: &mut cadmpeg_ir::CadIr, arena: &Arena, value: Value) -> Result<(), String> {
    arenas!(ir, arena, value,
        design.spreadsheets design.sheet_metal_rules design.programs design.configurations
        design.arrangements design.publications design.configuration_rules
        design.welds design.cable_routes design.motion_studies design.motion_traces
        design.contact_sets model.saved_views
        model.pmi model.attributes model.presentation_layers model.drawings
        model.declared_measures
        process.setups process.operations process.features process.groups process.tools
        process.presets process.machines process.programs process.parameters
        process.toolpaths process.states
    );
    Ok(())
}
