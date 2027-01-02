// SPDX-License-Identifier: Apache-2.0
//! Writes the design records and the records with no `OpenUSD` form as prims
//! of the CAD design schemas (spec §19).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{release_records, ReleasedRecords};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::physics::material_data::MaterialData;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

use super::text::{float, floats, quoted, real, Names, Reals};
use super::{FastMap, Writer};
use crate::design::record::{encode, Data, Element, Link, Property, Targets};
use crate::design::table::{self, Form, Operand};
use crate::design::{
    exponents, factor, sketch, view, Arena, ARENAS, DESIGN, FEATURE, HISTORY, MATERIAL_DATA,
    OPERANDS, PARAMETER, RECORD, REFERENCES, SKETCH, TOPOLOGY_NAMES,
};

use crate::design::{CONSTRAINT, DEFINITION, ENTITY};
use crate::loss::UsdLossCode;

const DESIGN_NAME: &str = "Design";
const STAGE_DESIGN: &str = "/Design";
const RECORDS: &str = "Records";
const PARAMETERS: &str = "Parameters";

/// The prims that hold the records of the scene.
#[derive(Debug, Default)]
pub(super) struct Scene {
    /// The prim of each record, and its part of the prim.
    prims: FastMap<String, Place>,
    /// The first prim that places each shared definition, by its prototype.
    placements: FastMap<String, String>,
    /// The definition that is the stage and no prim.
    stage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    path: String,
    element: Option<Element>,
}

impl Scene {
    pub(super) fn hold(&mut self, id: &str, path: &str, kind: &str, index: Option<usize>) {
        let index = index.and_then(|index| i64::try_from(index).ok());
        self.prims.entry(id.to_owned()).or_insert_with(|| Place {
            path: path.to_owned(),
            element: Some(Element {
                kind: kind.to_owned(),
                index,
            }),
        });
    }

    /// Holds the definition of the stage, which has no prim but its design.
    pub(super) fn hold_stage(&mut self, id: &str) {
        self.stage = Some(id.to_owned());
        self.hold(id, STAGE_DESIGN, DEFINITION, None);
    }

    pub(super) fn hold_prim(&mut self, id: &str, path: &str) {
        self.prims.insert(
            id.to_owned(),
            Place {
                path: path.to_owned(),
                element: None,
            },
        );
    }

    pub(super) fn place(&mut self, prototype: &str, path: &str) {
        self.placements
            .entry(prototype.to_owned())
            .or_insert_with(|| path.to_owned());
    }

    /// The path of a prim in the scene: of a prim below a prototype, the
    /// path below the first prim that places the prototype.
    fn in_scene(&self, path: &str) -> Option<String> {
        let prefix = format!("/{}/", super::PROTOTYPES);
        let mut path = path.to_owned();
        for _ in 0..=self.placements.len() {
            let Some(below) = path.strip_prefix(&prefix) else {
                return Some(path);
            };
            let (name, rest) = match below.split_once('/') {
                Some((name, rest)) => (name, Some(rest)),
                None => (below, None),
            };
            let placed = self.placements.get(name)?;
            path = match rest {
                Some(rest) => format!("{placed}/{rest}"),
                None => placed.clone(),
            };
        }
        None
    }

    fn resolve(&mut self) {
        let resolved = self
            .prims
            .iter()
            .filter_map(|(id, place)| {
                let path = self.in_scene(&place.path)?;
                let element = place.element.clone();
                Some((id.clone(), Place { path, element }))
            })
            .collect();
        self.prims = resolved;
    }
}

/// One prim of the design layer.
struct Prim {
    /// The path of the parent, which is a prim of the scene, of this layer,
    /// or the layer root.
    parent: String,
    name: String,
    type_name: &'static str,
    display_name: Option<String>,
    lines: Vec<Line>,
    schemas: BTreeSet<String>,
}

enum Line {
    Text(String),
    Paths(String, Vec<String>),
    Array(String, Data),
}

/// The design prims, in the order of the layer.
pub(super) struct Layer {
    prims: Vec<Prim>,
}

/// What the writer left out of the design records.
#[derive(Debug, Default)]
pub(super) struct LeftOut {
    /// Whether the design prims leave out the stored states.
    states: bool,
    /// The records that need a record with no prim.
    dropped: BTreeSet<String>,
    /// The records that lost a member that has no prim.
    marked: BTreeSet<String>,
    failed: Option<String>,
}

const LISTED: usize = 8;

/// Width in millimetres of a guide curve whose record states none.
const GUIDE_WIDTH: f64 = 0.5;
/// Width of the image of a camera for one unit of its height.
const IMAGE_ASPECT: f64 = 1.5;
/// Near and far clipping distances for one unit of the focus distance.
const CLIPPING: [f64; 2] = [1e-2, 1e3];

fn listed(ids: &BTreeSet<String>) -> String {
    let first: Vec<&str> = ids.iter().take(LISTED).map(String::as_str).collect();
    let more = if ids.len() > LISTED {
        ", and others"
    } else {
        ""
    };
    format!("{}{more}", first.join(", "))
}

impl LeftOut {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = Vec::new();
        if let Some(reason) = &self.failed {
            notes.push(UsdLossCode::ExportDesignNotWritten.note(format!(
                "the design, drawing, and process records were not written: {reason}"
            )));
        }
        if self.states {
            notes.push(
                UsdLossCode::ExportDesignNotWritten
                    .note("the stored states of the features have no prim and were not written"),
            );
        }
        if !self.dropped.is_empty() {
            notes.push(UsdLossCode::ExportDesignNotWritten.note(format!(
                "{} design, drawing, or process records need a record that has no prim, and were \
                 not written: {}",
                self.dropped.len(),
                listed(&self.dropped)
            )));
        }
        if !self.marked.is_empty() {
            notes.push(UsdLossCode::ExportDesignNotWritten.note(format!(
                "{} design, drawing, or process records were written without the members that \
                 have no prim: {}",
                self.marked.len(),
                listed(&self.marked)
            )));
        }
        notes
    }
}

/// Whether `ir` holds a record that only the design schemas hold.
pub(super) fn holds_records(ir: &CadIr) -> bool {
    let design = &ir.design;
    design
        .features
        .iter()
        .any(|feature| !matches!(feature.definition.operation, FeatureOperation::Joint(_)))
        || design
            .containers
            .iter()
            .any(|container| !matches!(container, Container::Unordered { name: None, .. }))
        || design.scopes.iter().any(|scope| {
            scope.active_configuration.is_some()
                || !scope.active_arrangements.is_empty()
                || !scope.occurrences.is_empty()
        })
        || !design.parameters.is_empty()
        || !design.configurations.is_empty()
        || !design.arrangements.is_empty()
        || !design.publications.is_empty()
        || !design.names.entries().is_empty()
        || !design.spreadsheets.is_empty()
        || !design.sheet_metal_rules.is_empty()
        || !design.programs.is_empty()
        || !design.configuration_rules.is_empty()
        || !design.welds.is_empty()
        || !design.cable_routes.is_empty()
        || !design.motion_studies.is_empty()
        || !design.motion_traces.is_empty()
        || !design.contact_sets.is_empty()
        || !ir.model.saved_views.is_empty()
        || !ir.model.pmi.is_empty()
        || !ir.model.attributes.is_empty()
        || !ir.model.presentation_layers.is_empty()
        || !ir.model.drawings.is_empty()
        || !ir.model.declared_measures.is_empty()
        || ir.process != cadmpeg_ir::document::Process::default()
}

fn clone_design_without_evaluations(
    design: &cadmpeg_ir::document::Design,
    scene: &Scene,
) -> cadmpeg_ir::document::Design {
    let cadmpeg_ir::document::Design {
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations: _,
        welds,
        cable_routes,
        motion_studies,
        motion_traces,
        contact_sets,
        configuration_rules,
        names,
    } = design;
    cadmpeg_ir::document::Design {
        scopes: scopes.clone(),
        containers: containers.clone(),
        features: features
            .iter()
            .filter(|feature| !scene.prims.contains_key(feature.id.as_str()))
            .cloned()
            .collect(),
        sketches: sketches.clone(),
        sketch_entities: sketch_entities.clone(),
        sketch_constraints: sketch_constraints.clone(),
        spatial_sketches: spatial_sketches.clone(),
        spatial_sketch_entities: spatial_sketch_entities.clone(),
        spatial_sketch_constraints: spatial_sketch_constraints.clone(),
        parameters: parameters.clone(),
        spreadsheets: spreadsheets.clone(),
        sheet_metal_rules: sheet_metal_rules.clone(),
        programs: programs.clone(),
        configurations: configurations.clone(),
        arrangements: arrangements.clone(),
        publications: publications.clone(),
        evaluations: Vec::new(),
        welds: welds.clone(),
        cable_routes: cable_routes.clone(),
        motion_studies: motion_studies.clone(),
        motion_traces: motion_traces.clone(),
        contact_sets: contact_sets.clone(),
        configuration_rules: configuration_rules.clone(),
        names: names.clone(),
    }
}

/// The records that the design prims hold: those of `ir` whose references
/// each have a prim.
fn kept_records(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    scene: &Scene,
    left_out: &mut LeftOut,
) -> Result<CadIr, CodecError> {
    let mut kept = CadIr::empty();
    kept.design = clone_design_without_evaluations(&ir.design, scene);
    kept.process = ir.process.clone();
    kept.model.attributes.clone_from(&ir.model.attributes);
    kept.model.pmi.clone_from(&ir.model.pmi);
    kept.model
        .presentation_layers
        .clone_from(&ir.model.presentation_layers);
    kept.model.drawings.clone_from(&ir.model.drawings);
    kept.model.saved_views.clone_from(&ir.model.saved_views);
    kept.model
        .declared_measures
        .clone_from(&ir.model.declared_measures);
    let (has_states, gone_states, gone_missing) =
        ReleasedRecords::partition_absent_ids(ir, &kept, |id| scene.prims.contains_key(id));
    left_out.states = has_states;
    if !gone_states.is_empty() {
        release_records(ctx, &mut kept, gone_states)?;
    }
    if !gone_missing.is_empty() {
        let released = release_records(ctx, &mut kept, gone_missing.clone())?;
        left_out.dropped = released
            .dropped
            .difference(&gone_missing)
            .cloned()
            .collect();
        left_out.marked = released.marked;
    }
    Ok(kept)
}

/// The references of one prim.
struct Links<'s> {
    scene: &'s Scene,
    drivers: &'s FastMap<String, (f64, String)>,
    paths: Vec<String>,
    path_index: FastMap<&'s str, usize>,
}

/// The texts of a record that names no other record.
struct Unlinked;

impl Targets for Unlinked {
    fn link(&mut self, _: &str) -> Option<Link> {
        None
    }

    fn driver(&mut self, _: &str) -> Option<(f64, String)> {
        None
    }
}

impl Targets for Links<'_> {
    fn link(&mut self, text: &str) -> Option<Link> {
        let place = self.scene.prims.get(text)?;
        let path_key = place.path.as_str();
        let at = match self.path_index.get(path_key).copied() {
            Some(at) => at,
            None => {
                let at = self.paths.len();
                self.paths.push(place.path.clone());
                self.path_index.insert(path_key, at);
                at
            }
        };
        Some(Link {
            prim: i64::try_from(at).ok()?,
            element: place.element.clone(),
        })
    }

    fn driver(&mut self, id: &str) -> Option<(f64, String)> {
        self.drivers.get(id).cloned()
    }
}

/// The entities of one sketch and the parameters of its dimensions.
struct Entities<'s> {
    scene: &'s Scene,
    drivers: &'s FastMap<String, (f64, String)>,
    path: &'s str,
}

impl sketch::Names for Entities<'_> {
    fn entity(&self, id: &str) -> Option<i64> {
        let place = self.scene.prims.get(id)?;
        let element = place.element.as_ref()?;
        (place.path == self.path && element.kind == ENTITY)
            .then_some(element.index)
            .flatten()
    }

    fn parameter(&self, id: &str) -> Option<(f64, String)> {
        self.drivers.get(id).cloned()
    }
}

fn data_lines(property: Property, out: &mut Vec<Line>) {
    let Property { name, data } = property;
    let scalar =
        |ty: &str, text: String| Line::Text(format!("custom uniform {ty} {name} = {text}"));
    let tuple = |values: &[f64]| {
        let values: Vec<String> = values.iter().map(|value| real(*value)).collect();
        format!("({})", values.join(", "))
    };
    if let Data::Driven(value, path) = &data {
        out.push(Line::Text(format!(
            "custom double {name} = {}",
            real(*value)
        )));
        out.push(Line::Text(format!(
            "custom double {name}.connect = <{path}>"
        )));
        return;
    }
    out.push(match data {
        Data::Bool(value) => scalar("bool", value.to_string()),
        Data::Integer(value) => scalar("int64", value.to_string()),
        Data::Unsigned(value) => scalar("uint64", value.to_string()),
        Data::Real(value) => scalar("double", real(value)),
        Data::Text(text) => scalar("string", quoted(&text)),
        Data::Vector(values) => scalar(&format!("double{}", values.len()), tuple(&values)),
        data => {
            let ty = match &data {
                Data::Bools(_) => "bool[]".to_owned(),
                Data::Integers(_) => "int64[]".to_owned(),
                Data::Reals(_) => "double[]".to_owned(),
                Data::Vectors(width, _) => format!("double{width}[]"),
                _ => "string[]".to_owned(),
            };
            Line::Array(format!("custom uniform {ty} {name}"), data)
        }
    });
}

struct Builder {
    scene: Scene,
    drivers: FastMap<String, (f64, String)>,
    millimetres: f64,
    prims: Vec<Prim>,
    names: BTreeMap<String, Names>,
    order: Vec<Pending>,
    /// The definitions that have a design prim.
    designed: BTreeSet<String>,
    /// The definition whose coordinates the parent of the design prims has.
    framed: Option<String>,
    /// Whether that parent has the coordinates of the document.
    unmoved: bool,
    /// The design format that the source states for each system.
    formats: BTreeMap<String, String>,
}

/// A record with a prim and no properties yet.
struct Pending {
    path: String,
    parent: String,
    name: String,
    display_name: Option<String>,
    type_name: &'static str,
    record: Value,
    /// The definition whose design holds the prim.
    owner: Option<String>,
    /// The identity of the record, when the prim states it.
    source: Option<String>,
}

fn text<'v>(value: &'v Value, path: &str) -> Option<&'v str> {
    table::at(value, path)?.as_str()
}

/// Whether `text` is a name that the design layer can use for a prim with
/// no display name.
fn prim_name(base: &str, names: &mut Names) -> (String, Option<String>) {
    let name = names.unique(base);
    let display = (name != base).then(|| base.to_owned());
    (name, display)
}

impl Builder {
    /// Adds a prim for `record` below `parent`. `named` is the place of the
    /// name in the record.
    fn prim(
        &mut self,
        parent: &str,
        type_name: &'static str,
        mut record: Value,
        (id_at, name_at): (Option<&str>, Option<&str>),
        fallback: &str,
        owner: Option<&str>,
    ) -> String {
        let id = id_at
            .and_then(|path| table::take(&mut record, path))
            .and_then(|id| id.as_str().map(str::to_owned));
        let stated = name_at.and_then(|path| match table::at(&record, path) {
            Some(Value::String(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        });
        let names = self.names.entry(parent.to_owned()).or_default();
        let (name, display_name) = match (&stated, name_at) {
            (Some(stated), Some(path)) => {
                table::take(&mut record, path);
                prim_name(stated, names)
            }
            (None, Some(path)) => {
                if table::at(&record, path).is_none() {
                    table::put(&mut record, path, Value::Null);
                }
                (names.unique(fallback), None)
            }
            _ => (names.unique(fallback), None),
        };
        let path = format!("{parent}/{name}");
        if let Some(id) = &id {
            self.scene.hold_prim(id, &path);
        }
        self.order.push(Pending {
            path: path.clone(),
            parent: parent.to_owned(),
            name,
            display_name,
            type_name,
            record,
            owner: owner.map(str::to_owned),
            source: id.filter(|_| crate::ids::sourced_kind(type_name).is_some()),
        });
        path
    }

    fn scope(&mut self, parent: &str, name: &str) -> String {
        let name = self
            .names
            .entry(parent.to_owned())
            .or_default()
            .unique(name);
        let path = format!("{parent}/{name}");
        self.order.push(Pending {
            path: path.clone(),
            parent: parent.to_owned(),
            name,
            display_name: None,
            type_name: "Scope",
            record: Value::Object(Map::new()),
            owner: None,
            source: None,
        });
        path
    }
}

/// Whether a text of `value` is `id`.
fn names(value: &Value, id: &str) -> bool {
    match value {
        Value::String(text) => text == id,
        Value::Array(items) => items.iter().any(|item| names(item, id)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, value)| key == id || names(value, id)),
        _ => false,
    }
}

fn records(value: &mut Value, home: &str, field: &str) -> Vec<Value> {
    match table::take(value, &format!("{home}/{field}")) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// The definition whose design holds each container and feature, by the
/// roots of the scopes.
fn owners(ir: &CadIr) -> BTreeMap<String, String> {
    use cadmpeg_ir::design::refs::Member;
    let mut containers: BTreeMap<&str, &Container> = BTreeMap::new();
    for container in &ir.design.containers {
        containers
            .entry(container.id().as_str())
            .or_insert(container);
    }
    let mut owners = BTreeMap::new();
    for scope in &ir.design.scopes {
        let mut open: Vec<&str> = scope.roots.iter().map(ContainerId::as_str).collect();
        while let Some(id) = open.pop() {
            if owners
                .insert(id.to_owned(), scope.definition.as_str().to_owned())
                .is_some()
            {
                continue;
            }
            for member in containers
                .get(id)
                .map(|container| container.members())
                .unwrap_or_default()
            {
                match member {
                    Member::Feature(feature) => {
                        owners.insert(
                            feature.as_str().to_owned(),
                            scope.definition.as_str().to_owned(),
                        );
                    }
                    Member::Container(container) => open.push(container.as_str()),
                }
            }
        }
    }
    owners
}

/// The evaluated number of each numeric parameter, in the units of its value
/// property.
fn parameter_value(record: &Value, millimetres: f64) -> Option<f64> {
    let value = table::at(record, "value/value")?.as_f64()?;
    (text(record, "value/kind") == Some("number"))
        .then(|| value / factor(exponents(record), millimetres))
}

impl Writer<'_> {
    /// Builds the design prims. `root` is the root prim and its definition,
    /// where the layer has one root prim. `unmoved` tells whether the parent
    /// of the prims has the coordinates of the document.
    pub(super) fn design_layer(
        &mut self,
        root: Option<(&str, &ProductDefinitionId)>,
        unmoved: bool,
        taken: &Names,
    ) {
        if !self.tracks {
            return;
        }
        let mut scene = std::mem::take(&mut self.scene);
        scene.resolve();
        let kept = match kept_records(self.ctx, self.ir, &scene, &mut self.left_out) {
            Ok(kept) => kept,
            Err(error) => {
                self.left_out.failed = Some(error.to_string());
                return;
            }
        };
        let mut document = cadmpeg_core::json!({});
        let workers = cadmpeg_core::parallelism::parallelism();
        let (design, model, process) = if workers <= 1 {
            (
                cadmpeg_core::serde_erase::json::to_value(&kept.design).map_err(|e| e.to_string()),
                cadmpeg_core::serde_erase::json::to_value(&kept.model).map_err(|e| e.to_string()),
                cadmpeg_core::serde_erase::json::to_value(&kept.process).map_err(|e| e.to_string()),
            )
        } else {
            let homes = Schedule::at_once(workers).map(3, |idx| match idx {
                0 => serialize_design_parallel(&kept.design, workers),
                1 => cadmpeg_core::serde_erase::json::to_value(&kept.model)
                    .map_err(|e| e.to_string()),
                _ => cadmpeg_core::serde_erase::json::to_value(&kept.process)
                    .map_err(|e| e.to_string()),
            });
            let mut iter = homes.into_iter();
            let design = iter
                .next()
                .unwrap_or_else(|| Err("missing design home".to_owned()));
            let model = iter
                .next()
                .unwrap_or_else(|| Err("missing model home".to_owned()));
            let process = iter
                .next()
                .unwrap_or_else(|| Err("missing process home".to_owned()));
            (design, model, process)
        };
        let (Ok(design), Ok(model), Ok(process)) = (design, model, process) else {
            self.left_out.failed = Some("a record has no JSON form".to_owned());
            return;
        };
        document["design"] = design;
        document["model"] = model;
        document["process"] = process;
        let mut builder = Builder {
            scene,
            drivers: FastMap::default(),
            millimetres: self.millimetres_per_unit,
            prims: Vec::new(),
            names: BTreeMap::new(),
            order: Vec::new(),
            designed: BTreeSet::new(),
            framed: root.map(|(_, id)| id.to_string()),
            unmoved,
            formats: (self.ir.source.iter())
                .flat_map(|source| &source.attributes)
                .filter_map(|(name, format)| {
                    let system = name.as_str().strip_prefix(table::DESIGN_FORMAT)?;
                    Some((system.to_owned(), format.clone()))
                })
                .collect(),
        };
        let inside = root.map(|(name, _)| format!("/{name}")).unwrap_or_default();
        builder.names.insert(inside.clone(), taken.clone());
        if root.is_some() {
            let mut names = Names::default();
            names.reserve(root.map(|(name, _)| name).unwrap_or_default());
            names.reserve(super::PROTOTYPES);
            names.reserve(super::LOOKS);
            builder.names.insert(String::new(), names);
        }
        builder.plan(&mut document, root, &inside, &owners(&kept));
        self.design = Some(builder.finish());
    }

    /// Writes the design prims whose parent has path `parent`.
    pub(super) fn design_prims(&mut self, parent: &str) {
        let Some(layer) = self.design.take() else {
            return;
        };
        let mut children: BTreeMap<&str, Vec<&Prim>> = BTreeMap::new();
        for prim in &layer.prims {
            children.entry(&prim.parent).or_default().push(prim);
        }
        self.design_children(parent, &children);
        drop(children);
        self.design = Some(layer);
        self.drain_stream();
    }

    fn design_children(&mut self, parent: &str, children: &BTreeMap<&str, Vec<&Prim>>) {
        for prim in children.get(parent).into_iter().flatten() {
            let mut metadata = Vec::new();
            if !prim.schemas.is_empty() {
                let schemas: Vec<String> =
                    prim.schemas.iter().map(|schema| quoted(schema)).collect();
                metadata.push(format!("prepend apiSchemas = [{}]", schemas.join(", ")));
            }
            if let Some(name) = &prim.display_name {
                metadata.push(format!("displayName = {}", quoted(name)));
            }
            self.prim_head(&format!("def {}", prim.type_name), &prim.name, &metadata);
            self.out.open();
            self.lines(&prim.lines);
            let path = format!("{parent}/{}", prim.name);
            self.design_children(&path, children);
            self.out.close();
            self.drain_stream();
        }
    }

    fn lines(&mut self, lines: &[Line]) {
        for line in lines {
            match line {
                Line::Text(text) => self.out.line(text),
                Line::Paths(head, paths) => match paths.as_slice() {
                    [path] => self.out.line(&format!("{head} = {path}")),
                    paths => self.out.array(head, paths, ""),
                },
                Line::Array(head, data) => self.data_array(head, data),
            }
        }
    }

    /// Writes the engineering data of a physical material (spec §16.6).
    pub(super) fn material_data(&mut self, data: &MaterialData) {
        let Ok(mut record) = to_value(data) else {
            return;
        };
        let mut lines = Vec::new();
        for (field, ty, name) in MATERIAL_DATA {
            if let Some(text) = table::take(&mut record, field)
                .as_ref()
                .and_then(Value::as_str)
            {
                lines.push(Line::Text(format!(
                    "uniform {ty} {name} = {}",
                    quoted(text)
                )));
            }
        }
        for list in ["other_designations", "similar_to", "sources", "properties"] {
            let empty = |list: &Value| list.as_array().is_some_and(Vec::is_empty);
            if table::at(&record, list).is_some_and(empty) {
                table::take(&mut record, list);
            }
        }
        if !record.as_object().is_some_and(Map::is_empty) {
            let mut properties = Vec::new();
            encode(&record, OPERANDS, &mut Unlinked, &mut properties);
            for property in properties {
                data_lines(property, &mut lines);
            }
        }
        self.lines(&lines);
    }

    fn data_array(&mut self, head: &str, data: &Data) {
        let bools = super::text::BoolToken("true", "false");
        match data {
            Data::Bools(values) => self.out.values(head, values, "", &bools),
            Data::Integers(values) => self.out.integers(head, values, ""),
            Data::Reals(values) => self.out.values(head, values, "", &Reals),
            Data::Texts(values) => self.out.texts(head, values, ""),
            Data::Vectors(2, values) => self.out.values(head, &chunks::<2>(values), "", &Reals),
            Data::Vectors(3, values) => self.out.values(head, &chunks::<3>(values), "", &Reals),
            Data::Vectors(4, values) => self.out.values(head, &chunks::<4>(values), "", &Reals),
            _ => {}
        }
    }
}

fn serialize_design_parallel(
    design: &cadmpeg_ir::document::Design,
    workers: usize,
) -> Result<Value, String> {
    let cadmpeg_ir::document::Design {
        sketch_entities,
        sketch_constraints,
        features,
        parameters,
        sketches,
        containers,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        spatial_sketches,
        names,
        scopes,
        spreadsheets,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations,
        welds,
        cable_routes,
        motion_studies,
        motion_traces,
        contact_sets,
        configuration_rules,
    } = design;
    let mut map = Map::new();
    let results: Vec<(&'static str, Result<Value, String>)> =
        Schedule::at_once(workers).map(10, |idx| match idx {
            0 => (
                "sketch_entities",
                serialize_slice_parallel(sketch_entities, workers),
            ),
            1 => (
                "sketch_constraints",
                serialize_slice_parallel(sketch_constraints, workers),
            ),
            2 => ("features", serialize_slice_parallel(features, workers)),
            3 => ("parameters", serialize_slice_parallel(parameters, workers)),
            4 => ("sketches", serialize_slice_parallel(sketches, workers)),
            5 => ("containers", serialize_slice_parallel(containers, workers)),
            6 => (
                "spatial_sketch_entities",
                serialize_slice_parallel(spatial_sketch_entities, workers),
            ),
            7 => (
                "spatial_sketch_constraints",
                serialize_slice_parallel(spatial_sketch_constraints, workers),
            ),
            8 => (
                "spatial_sketches",
                serialize_slice_parallel(spatial_sketches, workers),
            ),
            _ => ("names", to_value(names).map_err(|e| e.to_string())),
        });
    for (key, value) in results {
        let value = value?;
        map.insert(key.to_owned(), value);
    }
    for (key, value) in [
        ("scopes", to_value(scopes)),
        ("spreadsheets", to_value(spreadsheets)),
        ("sheet_metal_rules", to_value(sheet_metal_rules)),
        ("programs", to_value(programs)),
        ("configurations", to_value(configurations)),
        ("arrangements", to_value(arrangements)),
        ("publications", to_value(publications)),
        ("evaluations", to_value(evaluations)),
        ("welds", to_value(welds)),
        ("cable_routes", to_value(cable_routes)),
        ("motion_studies", to_value(motion_studies)),
        ("motion_traces", to_value(motion_traces)),
        ("contact_sets", to_value(contact_sets)),
        ("configuration_rules", to_value(configuration_rules)),
    ] {
        map.insert(key.to_owned(), value.map_err(|e| e.to_string())?);
    }
    Ok(Value::Object(map))
}

fn serialize_slice_parallel<T: serde::Serialize + Sync>(
    items: &[T],
    workers: usize,
) -> Result<Value, String> {
    if workers <= 1 || items.len() < 128 {
        return to_value(items).map_err(|e| e.to_string());
    }
    let chunk_len = (items.len() / (workers * 4)).clamp(32, 256);
    let chunks: Vec<&[T]> = items.chunks(chunk_len).collect();
    let encoded: Vec<Result<Vec<Value>, String>> =
        Schedule::at_once(workers).map(chunks.len(), |ci| {
            chunks[ci]
                .iter()
                .map(|item| to_value(item).map_err(|e| e.to_string()))
                .collect()
        });
    let mut out = Vec::with_capacity(items.len());
    for chunk in encoded {
        out.extend(chunk?);
    }
    Ok(Value::Array(out))
}

fn chunks<const N: usize>(values: &[f64]) -> Vec<[f64; N]> {
    values
        .chunks_exact(N)
        .filter_map(|chunk| chunk.try_into().ok())
        .collect()
}

impl Builder {
    fn plan(
        &mut self,
        document: &mut Value,
        root: Option<(&str, &ProductDefinitionId)>,
        inside: &str,
        owners: &BTreeMap<String, String>,
    ) {
        let mut designs: BTreeMap<String, String> = BTreeMap::new();
        let mut parameters: BTreeMap<String, String> = BTreeMap::new();
        for mut record in records(document, "design", "scopes") {
            let Some(definition) = table::take(&mut record, "definition") else {
                continue;
            };
            let definition = definition.as_str().unwrap_or_default().to_owned();
            let of_stage = self.scene.stage.as_ref() == Some(&definition);
            let of_root = root.is_some_and(|(_, id)| id.as_str() == definition);
            let parent = if of_stage { "" } else { inside };
            if !of_stage && !of_root {
                table::put(&mut record, "_component", Value::from(definition.clone()));
            }
            let path = self.prim(
                parent,
                DESIGN,
                record,
                (None, None),
                DESIGN_NAME,
                Some(&definition),
            );
            if of_stage {
                self.scene.prims.remove(&definition);
                self.scene.hold(&definition, &path, DEFINITION, None);
            }
            self.designed.insert(definition.clone());
            designs.insert(definition, path);
        }
        let stage = self.scene.stage.clone();
        if let Some(stage) = stage.filter(|stage| !self.designed.contains(stage)) {
            if names(document, &stage) {
                let record = cadmpeg_core::json!({});
                self.prim("", DESIGN, record, (None, None), DESIGN_NAME, Some(&stage));
                self.designed.insert(stage);
            }
        }
        let mut loose: Option<String> = None;
        let mut home = |builder: &mut Self, owner: Option<&str>| -> String {
            match owner.and_then(|owner| designs.get(owner)) {
                Some(path) => path.clone(),
                None => loose
                    .get_or_insert_with(|| builder.scope(inside, RECORDS))
                    .clone(),
            }
        };
        for record in records(document, "design", "parameters") {
            let owner = text(&record, "scope").map(str::to_owned);
            let design = home(self, owner.as_deref());
            let parent = match parameters.get(&design) {
                Some(path) => path.clone(),
                None => {
                    let path = self.scope(&design, PARAMETERS);
                    parameters.insert(design.clone(), path.clone());
                    path
                }
            };
            let id = text(&record, "id").map(str::to_owned);
            let value = parameter_value(&record, self.millimetres);
            let path = self.prim(
                &parent,
                PARAMETER,
                record,
                (Some("id"), Some("name")),
                "Parameter",
                owner.as_deref(),
            );
            if let (Some(id), Some(value)) = (id, value) {
                self.drivers
                    .insert(id, (value, format!("{path}.cadmpeg:parameter:value")));
            }
        }
        for record in records(document, "design", "containers") {
            let owner = text(&record, "value/id").and_then(|id| owners.get(id));
            let parent = home(self, owner.map(String::as_str));
            self.prim(
                &parent,
                HISTORY,
                record,
                (Some("value/id"), Some("value/name")),
                "History",
                owner.map(String::as_str),
            );
        }
        let mut sketches = Vec::new();
        for (field, spatial) in [("sketches", false), ("spatial_sketches", true)] {
            let prefix = if spatial { "spatial_" } else { "" };
            let mut entities = grouped(records(
                document,
                "design",
                &format!("{prefix}sketch_entities"),
            ));
            let mut constraints = grouped(records(
                document,
                "design",
                &format!("{prefix}sketch_constraints"),
            ));
            for record in records(document, "design", field) {
                let id = text(&record, "id").unwrap_or_default().to_owned();
                let owner = text(&record, "owner")
                    .and_then(|id| owners.get(id))
                    .cloned();
                sketches.push((
                    record,
                    entities.remove(&id).unwrap_or_default(),
                    constraints.remove(&id).unwrap_or_default(),
                    owner,
                    spatial,
                ));
            }
        }
        for (mut record, entities, constraints, owner, spatial) in sketches {
            let parent = home(self, owner.as_deref());
            let mut parts = Vec::new();
            for (kind, held) in [(ENTITY, entities), (CONSTRAINT, constraints)] {
                let mut ids = Vec::new();
                let mut kept = Vec::new();
                for mut item in held {
                    if let Some(Value::String(id)) = table::take(&mut item, "id") {
                        ids.push(id);
                    }
                    table::take(&mut item, "sketch");
                    kept.push(item);
                }
                parts.push((kind, ids, kept));
            }
            let mut held = Vec::new();
            for (kind, ids, kept) in parts {
                let (field, sources) = if kind == ENTITY {
                    (sketch::ENTITIES, sketch::ENTITY_SOURCES)
                } else {
                    (sketch::CONSTRAINTS, sketch::CONSTRAINT_SOURCES)
                };
                if ids.len() == kept.len() {
                    let ids = ids.iter().map(|id| Value::from(id.as_str())).collect();
                    table::put(&mut record, sources, Value::Array(ids));
                }
                held.push((kind, ids));
                table::put(&mut record, field, Value::Array(kept));
            }
            table::put(&mut record, sketch::SPATIAL, Value::Bool(spatial));
            let path = self.prim(
                &parent,
                SKETCH,
                record,
                (Some("id"), Some("name")),
                "Sketch",
                owner.as_deref(),
            );
            for (kind, ids) in held {
                for (index, id) in ids.iter().enumerate() {
                    self.scene.prims.remove(id);
                    self.scene.hold(id, &path, kind, Some(index));
                }
            }
        }
        for record in records(document, "design", "features") {
            let owner = text(&record, "id").and_then(|id| owners.get(id));
            let parent = home(self, owner.map(String::as_str));
            let kind =
                table::camel(text(&record, "definition/operation/kind").unwrap_or("feature"));
            let mut fallback = kind;
            if let Some(first) = fallback.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            self.prim(
                &parent,
                FEATURE,
                record,
                (Some("id"), Some("name")),
                &fallback,
                owner.map(String::as_str),
            );
        }
        for arena in ARENAS {
            for mut record in records(document, arena.home, arena.field) {
                let owner = text(&record, "scope").map(str::to_owned);
                let parent = home(self, owner.as_deref());
                table::put(&mut record, "_domain", Value::from(arena.domain));
                table::put(&mut record, "_type", Value::from(arena.record_type));
                let shown = self.shown(arena, &mut record);
                let path = self.prim(
                    &parent,
                    RECORD,
                    record,
                    (Some("id"), arena.named.then_some("name")),
                    arena.prim_name,
                    owner.as_deref(),
                );
                if let Some((type_name, record)) = shown {
                    self.prim(&path, type_name, record, (None, None), type_name, None);
                }
            }
        }
        if let Some(names) = table::take(document, "design/names") {
            if names.as_array().is_some_and(|names| !names.is_empty()) {
                let parent = home(self, None);
                self.prim(
                    &parent,
                    TOPOLOGY_NAMES,
                    cadmpeg_core::json!({ "names": names }),
                    (None, None),
                    "Names",
                    None,
                );
            }
        }
    }

    /// The prim that shows `record` in a viewer, where the parent of the design
    /// prims has the coordinates of the record. The camera of a saved view is
    /// in its prim only.
    fn shown(&self, arena: &Arena, record: &mut Value) -> Option<(&'static str, Value)> {
        let views = arena.field == "saved_views";
        let definition = text(record, if views { "definition" } else { "scope" });
        let framed = match definition {
            None => self.unmoved,
            Some(id) if self.scene.stage.as_deref() == Some(id) => self.unmoved,
            Some(id) => self.framed.as_deref() == Some(id),
        };
        if !framed {
            return None;
        }
        if views {
            view::Camera::of(record.get("camera")?, self.millimetres)?;
            return Some((view::CAMERA, table::take(record, "camera")?));
        }
        if !matches!(arena.field, "cable_routes" | "motion_traces") {
            return None;
        }
        let lines = view::polylines(record);
        (!lines.is_empty()).then(|| {
            let width = view::width(record).unwrap_or(GUIDE_WIDTH);
            let lines: Vec<Vec<Vec<f64>>> = lines
                .iter()
                .map(|line| line.iter().map(|point| point.to_vec()).collect())
                .collect();
            (
                view::CURVES,
                cadmpeg_core::json!({ "lines": lines, "width": width }),
            )
        })
    }

    fn camera_properties(&self, prim: &mut Prim, record: &mut Value) {
        let Some(camera) = view::Camera::of(record, self.millimetres) else {
            return;
        };
        let row = |[a, b, c]: [f64; 3], last: f64| {
            format!("({}, {}, {}, {})", real(a), real(b), real(c), real(last))
        };
        let [right, up, back, eye] = camera.rows;
        prim.lines.extend(
            [
                format!(
                    "matrix4d xformOp:transform = ({}, {}, {}, {})",
                    row(right, 0.0),
                    row(up, 0.0),
                    row(back, 0.0),
                    row(eye, 1.0)
                ),
                "uniform token[] xformOpOrder = [\"xformOp:transform\"]".to_owned(),
                format!(
                    "token projection = \"{}\"",
                    if camera.perspective {
                        "perspective"
                    } else {
                        "orthographic"
                    }
                ),
                format!("float focalLength = {}", float(camera.focal_length)),
                format!("float focusDistance = {}", float(camera.focus_distance)),
                format!(
                    "float horizontalAperture = {}",
                    float(camera.vertical_aperture * IMAGE_ASPECT)
                ),
                format!(
                    "float verticalAperture = {}",
                    float(camera.vertical_aperture)
                ),
                format!(
                    "float2 clippingRange = ({}, {})",
                    float(camera.focus_distance * CLIPPING[0]),
                    float(camera.focus_distance * CLIPPING[1])
                ),
            ]
            .map(Line::Text),
        );
        *record = Value::Object(Map::new());
    }

    fn curve_properties(&self, prim: &mut Prim, record: &mut Value) {
        let width = record.get("width").and_then(Value::as_f64);
        let width = width.unwrap_or(GUIDE_WIDTH) / self.millimetres;
        let mut counts = Vec::new();
        let mut points = Vec::new();
        for line in record
            .get("lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let line = line.as_array().map(Vec::as_slice).unwrap_or_default();
            counts.push(line.iter().fold(0, |count, _| count + 1));
            let values = line.iter().filter_map(Value::as_array).flatten();
            points.extend(
                values
                    .filter_map(Value::as_f64)
                    .map(|value| value / self.millimetres),
            );
        }
        let corner = |least: f64, pick: fn(f64, f64) -> f64| {
            let mut corner = [least; 3];
            for point in points.as_chunks::<3>().0 {
                for (held, value) in corner.iter_mut().zip(point) {
                    *held = pick(*held, *value);
                }
            }
            corner
        };
        let low = corner(f64::INFINITY, f64::min).map(|value| value - width / 2.0);
        let high = corner(f64::NEG_INFINITY, f64::max).map(|value| value + width / 2.0);
        prim.lines
            .push(Line::Text("uniform token type = \"linear\"".to_owned()));
        prim.lines
            .push(Line::Text("uniform token purpose = \"guide\"".to_owned()));
        prim.lines.push(Line::Text(format!(
            "float3[] extent = [{}, {}]",
            floats(&low),
            floats(&high)
        )));
        prim.lines.push(Line::Text(format!(
            "float[] widths = [{}] (\n    interpolation = \"constant\"\n)",
            float(width)
        )));
        prim.lines.push(Line::Array(
            "int[] curveVertexCounts".to_owned(),
            Data::Integers(counts),
        ));
        prim.lines.push(Line::Array(
            "point3f[] points".to_owned(),
            Data::Vectors(3, points),
        ));
        *record = Value::Object(Map::new());
    }

    fn finish(mut self) -> Layer {
        let order = std::mem::take(&mut self.order);
        let workers = cadmpeg_core::parallelism::parallelism();
        let prims = if workers <= 1 || order.len() < 16 {
            order
                .into_iter()
                .map(|pending| self.properties(pending))
                .collect()
        } else {
            let chunk_len = (order.len() / (workers * 4)).clamp(4, 64);
            let mut chunks = Vec::with_capacity(order.len().div_ceil(chunk_len));
            let mut iter = order.into_iter();
            loop {
                let chunk: Vec<Pending> = iter.by_ref().take(chunk_len).collect();
                if chunk.is_empty() {
                    break;
                }
                chunks.push(chunk);
            }
            Schedule::at_once(workers)
                .map_owned(chunks, |chunk| {
                    chunk
                        .into_iter()
                        .map(|pending| self.properties(pending))
                        .collect::<Vec<Prim>>()
                })
                .into_iter()
                .flatten()
                .collect()
        };
        self.prims = prims;
        Layer { prims: self.prims }
    }

    fn path_of(&self, id: &str, element: Option<&str>) -> Option<&str> {
        let place = self.scene.prims.get(id)?;
        (place.element.as_ref().map(|element| element.kind.as_str()) == element)
            .then_some(place.path.as_str())
    }

    fn relationship(&self, record: &mut Value, path: &str, property: &str, out: &mut Vec<Line>) {
        let target = text(record, path)
            .and_then(|id| self.path_of(id, None))
            .map(str::to_owned);
        if let Some(target) = target {
            table::take(record, path);
            out.push(Line::Text(format!("rel {property} = <{target}>")));
        }
    }

    /// Writes the list at `path` as a relationship, where each item names a
    /// prim and no two name one prim.
    fn relationships(
        &self,
        record: &mut Value,
        path: &str,
        item: &str,
        element: Option<&str>,
        property: &str,
        out: &mut Vec<Line>,
    ) {
        let targets: Option<Vec<&str>> = table::at(record, path)
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .map(|value| {
                        let id = if item.is_empty() {
                            value.as_str()
                        } else {
                            text(value, item)
                        }?;
                        self.path_of(id, element)
                    })
                    .collect()
            });
        let Some(targets) = targets else { return };
        let distinct: BTreeSet<&&str> = targets.iter().collect();
        if distinct.len() != targets.len() {
            return;
        }
        let targets: Vec<String> = targets.iter().map(|path| format!("<{path}>")).collect();
        out.push(Line::Paths(format!("rel {property}"), targets));
        table::take(record, path);
    }

    fn operands(&self, prim: &mut Prim, record: &mut Value, base: &str, operation: &str) {
        let Some(mut value) = table::take(record, base) else {
            return;
        };
        let mut selectors: BTreeMap<String, String> = BTreeMap::new();
        for row in table::rows(operation, &value) {
            let sets = if row.path.contains('#') {
                table::at(&value, row.path.split('/').next().unwrap_or_default())
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len)
            } else {
                1
            };
            for index in 0..sets {
                let named = |text: &str| text.replace('#', &index.to_string());
                if let Some((path, kind)) = row.when {
                    let path = named(path);
                    let held = table::at(&value, &path).and_then(Value::as_str);
                    let written = selectors.get(&path).map(String::as_str);
                    if held.or(written) != Some(kind) {
                        continue;
                    }
                }
                let path = named(row.path);
                let Some(held) = table::at(&value, &path) else {
                    continue;
                };
                let kind = held.as_str().map(str::to_owned);
                let Some(operand) = table::operand(row.form, held, self.millimetres) else {
                    continue;
                };
                let property = named(row.property);
                if !self.operand(&property, row.form, operand, &mut prim.lines) {
                    continue;
                }
                table::take(&mut value, &path);
                if let Some(kind) = kind {
                    selectors.insert(path, kind);
                }
                prim.schemas.insert(named(row.schema));
            }
        }
        table::put(record, base, value);
    }

    fn operand(&self, property: &str, form: Form, operand: Operand, out: &mut Vec<Line>) -> bool {
        let tuple = |values: [f64; 3]| {
            format!(
                "({}, {}, {})",
                real(values[0]),
                real(values[1]),
                real(values[2])
            )
        };
        let line = match operand {
            Operand::Token(token) => format!("uniform token {property} = {}", quoted(&token)),
            Operand::Text(text) => format!("uniform string {property} = {}", quoted(&text)),
            Operand::Real(value) => format!("double {property} = {}", real(value)),
            Operand::Count(value) => match i32::try_from(value) {
                Ok(value) => format!("int {property} = {value}"),
                Err(_) => return false,
            },
            Operand::Bool(value) => format!("bool {property} = {value}"),
            Operand::Driven(id) => {
                let Some((value, path)) = self.drivers.get(&id) else {
                    return false;
                };
                if form == Form::CountDimension {
                    return false;
                }
                out.push(Line::Text(format!("double {property} = {}", real(*value))));
                format!("double {property}.connect = <{path}>")
            }
            Operand::Point(point) => format!("uniform point3d {property} = {}", tuple(point)),
            Operand::Direction(direction) => {
                format!("uniform vector3d {property} = {}", tuple(direction))
            }
        };
        out.push(Line::Text(line));
        true
    }

    fn token(
        record: &mut Value,
        path: &str,
        property: &str,
        allowed: &[&str],
        out: &mut Vec<Line>,
    ) {
        let token = text(record, path).map(table::camel);
        if let Some(token) = token.filter(|token| {
            allowed.contains(&token.as_str())
                && text(record, path) == Some(table::snake(token).as_str())
        }) {
            table::take(record, path);
            out.push(Line::Text(format!(
                "uniform token {property} = {}",
                quoted(&token)
            )));
        }
    }

    fn properties(&self, pending: Pending) -> Prim {
        let Pending {
            path,
            parent,
            name,
            display_name,
            type_name,
            mut record,
            owner,
            source,
        } = pending;
        let mut prim = Prim {
            parent,
            name,
            type_name,
            display_name,
            lines: Vec::new(),
            schemas: BTreeSet::new(),
        };
        if type_name == "Scope" {
            return prim;
        }
        if let Some(owner) = &owner {
            if self.designed.contains(owner) && text(&record, "scope") == Some(owner) {
                table::take(&mut record, "scope");
            }
        }
        if let Some((format, scope, kind, key)) = source.as_deref().and_then(crate::ids::foreign) {
            let instance = table::source_instance(format);
            let at = format!("{}:{instance}", table::SOURCE_ID);
            prim.schemas
                .insert(format!("{}:{instance}", table::SOURCE_ID_API));
            prim.lines.push(Line::Array(
                format!("uniform string[] {at}:fieldNames"),
                Data::Texts(vec!["scope".to_owned(), "kind".to_owned()]),
            ));
            prim.lines.push(Line::Array(
                format!("uniform string[] {at}:fieldValues"),
                Data::Texts(vec![scope.to_owned(), kind.to_owned()]),
            ));
            for (name, text) in [("system", format), ("value", key)] {
                prim.lines.push(Line::Text(format!(
                    "uniform string {at}:{name} = {}",
                    quoted(text)
                )));
            }
            // The history states the design format of its source, so that a
            // writer of that system can state the format again.
            if let Some(version) = self.formats.get(format).filter(|_| type_name == HISTORY) {
                prim.lines.push(Line::Text(format!(
                    "uniform string {at}:version = {}",
                    quoted(version)
                )));
            }
        }
        match type_name {
            DESIGN => self.design_properties(&mut prim, &mut record),
            HISTORY => self.history_properties(&mut prim, &mut record),
            PARAMETER => self.parameter_properties(&mut prim, &mut record),
            FEATURE => self.feature_properties(&mut prim, &mut record),
            SKETCH => {
                let entities = Entities {
                    scene: &self.scene,
                    drivers: &self.drivers,
                    path: &path,
                };
                self.sketch_plane(&mut prim, &mut record);
                for (held, name) in [
                    (sketch::ENTITY_SOURCES, "entitySourceIds"),
                    (sketch::CONSTRAINT_SOURCES, "constraintSourceIds"),
                ] {
                    let Some(Value::Array(ids)) = table::take(&mut record, held) else {
                        continue;
                    };
                    let ids: Vec<String> = ids
                        .iter()
                        .map(|id| {
                            id.as_str()
                                .filter(|id| crate::ids::foreign(id).is_some())
                                .unwrap_or_default()
                                .to_owned()
                        })
                        .collect();
                    if ids.iter().any(|id| !id.is_empty()) {
                        prim.lines.push(Line::Array(
                            format!("uniform string[] {}{name}", sketch::PREFIX),
                            Data::Texts(ids),
                        ));
                    }
                }
                let packed = sketch::pack(&mut record, self.millimetres, &entities);
                for (ty, name, data) in packed.properties {
                    prim.lines.push(match data {
                        Data::Text(text) => Line::Text(format!("{ty} {name} = {}", quoted(&text))),
                        data => Line::Array(format!("{ty} {name}"), data),
                    });
                }
                if !packed.parameters.is_empty() {
                    let targets = packed
                        .parameters
                        .iter()
                        .map(|path| format!("<{}>", path.split('.').next().unwrap_or(path)))
                        .collect();
                    prim.lines
                        .push(Line::Paths(format!("rel {}", sketch::PARAMETERS), targets));
                }
            }
            view::CAMERA => self.camera_properties(&mut prim, &mut record),
            view::CURVES => self.curve_properties(&mut prim, &mut record),
            RECORD => {
                for (path, property) in [
                    ("_domain", "cadmpeg:record:domain"),
                    ("_type", "cadmpeg:record:recordType"),
                ] {
                    if let Some(Value::String(token)) = table::take(&mut record, path) {
                        prim.lines.push(Line::Text(format!(
                            "uniform token {property} = {}",
                            quoted(&token)
                        )));
                    }
                }
            }
            _ => {}
        }
        self.record(&mut prim, &record);
        prim
    }

    /// Writes what is left of `record` by the record encoding.
    fn record(&self, prim: &mut Prim, record: &Value) {
        if record.as_object().is_some_and(Map::is_empty) {
            return;
        }
        let mut links = Links {
            scene: &self.scene,
            drivers: &self.drivers,
            paths: Vec::new(),
            path_index: FastMap::default(),
        };
        let mut properties = Vec::new();
        encode(record, OPERANDS, &mut links, &mut properties);
        if !links.paths.is_empty() {
            let targets = links.paths.iter().map(|path| format!("<{path}>")).collect();
            prim.lines
                .push(Line::Paths(format!("custom rel {REFERENCES}"), targets));
        }
        for property in properties {
            data_lines(property, &mut prim.lines);
        }
    }

    /// Writes the solved plane of a planar sketch as the transform of the
    /// prim.
    fn sketch_plane(&self, prim: &mut Prim, record: &mut Value) {
        let Some(frame) = table::at(record, "plane/resolved") else {
            return;
        };
        let axis = |name: &str| table::triple(table::at(frame, name)?);
        let (Some(x), Some(y), Some(z), Some(origin)) = (
            axis("x_axis"),
            axis("y_axis"),
            axis("z_axis"),
            axis("origin"),
        ) else {
            return;
        };
        let row = |[a, b, c]: [f64; 3], last: f64| {
            format!("({}, {}, {}, {})", real(a), real(b), real(c), real(last))
        };
        prim.lines.push(Line::Text(format!(
            "matrix4d xformOp:transform = ({}, {}, {}, {})",
            row(x, 0.0),
            row(y, 0.0),
            row(z, 0.0),
            row(origin.map(|value| value / self.millimetres), 1.0),
        )));
        prim.lines.push(Line::Text(
            "uniform token[] xformOpOrder = [\"xformOp:transform\"]".to_owned(),
        ));
        table::take(record, "plane/resolved");
    }

    fn design_properties(&self, prim: &mut Prim, record: &mut Value) {
        if let Some(definition) = table::take(record, "_component") {
            let place = definition
                .as_str()
                .and_then(|id| self.scene.prims.get(id))
                .map(|place| place.path.clone());
            if let Some(path) = place {
                prim.lines.push(Line::Text(format!(
                    "rel cadmpeg:design:component = <{path}>"
                )));
            }
        }
        let lines = &mut prim.lines;
        self.relationships(record, "roots", "", None, "cadmpeg:design:histories", lines);
        self.relationships(
            record,
            "unproduced",
            "",
            Some("body"),
            "cadmpeg:design:unproducedBodies",
            lines,
        );
    }

    fn history_properties(&self, prim: &mut Prim, record: &mut Value) {
        if text(record, "kind") == Some("ordered") && table::at(record, "value/rollback").is_none()
        {
            table::put(record, "value/rollback", Value::Null);
        }
        let lines = &mut prim.lines;
        Self::token(
            record,
            "kind",
            "cadmpeg:history:order",
            &["ordered", "unordered", "unstated"],
            lines,
        );
        Self::token(
            record,
            "value/kind",
            "cadmpeg:history:role",
            &["timeline", "body", "geometricalSet", "group"],
            lines,
        );
        self.relationships(
            record,
            "value/members",
            "value",
            None,
            "cadmpeg:history:members",
            lines,
        );
        self.relationship(
            record,
            "value/rollback/value/value",
            "cadmpeg:history:rollbackBefore",
            lines,
        );
    }

    fn parameter_properties(&self, prim: &mut Prim, record: &mut Value) {
        let factor = factor(exponents(record), self.millimetres);
        let lines = &mut prim.lines;
        let kind = text(record, "value/kind").map(str::to_owned);
        let value = table::at(record, "value/value").cloned();
        let line = match (kind.as_deref(), value) {
            (Some("number"), Some(Value::Number(number))) => number
                .as_f64()
                .map(|value| format!("double cadmpeg:parameter:value = {}", real(value / factor))),
            (Some("integer"), Some(Value::Number(number))) => number
                .as_i64()
                .map(|value| format!("int64 cadmpeg:parameter:integerValue = {value}")),
            (Some("boolean"), Some(Value::Bool(value))) => {
                Some(format!("bool cadmpeg:parameter:booleanValue = {value}"))
            }
            (Some("text"), Some(Value::String(text))) => Some(format!(
                "string cadmpeg:parameter:textValue = {}",
                quoted(&text)
            )),
            _ => None,
        };
        if let Some(line) = line {
            table::take(record, "value");
            lines.push(Line::Text(line));
        }
        if let Some(symbol) = table::at(record, "unit").and_then(table::unit_symbol) {
            table::take(record, "unit");
            lines.push(Line::Text(format!(
                "uniform string cadmpeg:parameter:displayUnit = {}",
                quoted(&symbol)
            )));
        }
        if let Some(exponents) = exponents(record) {
            table::take(record, "kind/value");
            let [length, mass, angle, time] = exponents;
            lines.push(Line::Text(format!(
                "uniform int4 cadmpeg:parameter:dimension = ({length}, {mass}, {angle}, {time})"
            )));
        }
        Self::token(
            record,
            "kind/kind",
            "cadmpeg:parameter:kind",
            &["quantity", "integer", "boolean", "text", "native"],
            lines,
        );
        self.expression(prim, record);
        Self::token(
            record,
            "definition/kind",
            "cadmpeg:parameter:definition",
            &["expression", "driven", "assigned", "unset"],
            &mut prim.lines,
        );
        self.relationship(
            record,
            "owner/value",
            "cadmpeg:parameter:owner",
            &mut prim.lines,
        );
        if let Some(Value::String(comment)) = table::take(record, "comment") {
            prim.lines.push(Line::Text(format!(
                "uniform string cadmpeg:parameter:comment = {}",
                quoted(&comment)
            )));
        }
    }

    /// Writes a neutral formula that measures nothing as
    /// `CadmpegExpressionAPI`.
    fn expression(&self, prim: &mut Prim, record: &mut Value) {
        let Some(held) = table::at(record, "definition/value") else {
            return;
        };
        let inputs: Option<Vec<&str>> = (text(held, "kind") == Some("neutral"))
            .then(|| table::at(held, "value/refs")?.as_array())
            .flatten()
            .and_then(|refs| {
                refs.iter()
                    .map(|input| {
                        let plain = input.as_object()?.len() == 1
                            && text(input, "target/kind") == Some("parameter");
                        self.path_of(text(input, "target/value").filter(|_| plain)?, None)
                    })
                    .collect()
            });
        let measures = table::at(held, "value/measures").and_then(Value::as_array);
        let (Some(inputs), Some(formula), Some(true)) = (
            inputs,
            text(held, "value/text"),
            measures.map(Vec::is_empty),
        ) else {
            return;
        };
        let distinct: BTreeSet<&&str> = inputs.iter().collect();
        if distinct.len() != inputs.len() {
            return;
        }
        prim.schemas.insert(table::EXPRESSION_API.to_owned());
        prim.lines.push(Line::Text(format!(
            "uniform string cadmpeg:expression:value:text = {}",
            quoted(formula)
        )));
        prim.lines.push(Line::Text(
            "uniform token cadmpeg:expression:value:language = \"cadmpeg\"".to_owned(),
        ));
        if !inputs.is_empty() {
            let targets = inputs.iter().map(|path| format!("<{path}>")).collect();
            prim.lines.push(Line::Paths(
                "rel cadmpeg:expression:value:inputs".to_owned(),
                targets,
            ));
        }
        table::take(record, "definition/value");
    }

    fn feature_properties(&self, prim: &mut Prim, record: &mut Value) {
        if let Some(operand) = table::at(record, "suppressed")
            .and_then(|held| table::operand(Form::BooleanDimension, held, self.millimetres))
        {
            if self.operand(
                "cadmpeg:feature:suppressed",
                Form::BooleanDimension,
                operand,
                &mut prim.lines,
            ) {
                table::take(record, "suppressed");
            }
        }
        self.relationship(
            record,
            "driven_by/value",
            "cadmpeg:feature:drivenBy",
            &mut prim.lines,
        );
        let component = text(record, "component")
            .and_then(|id| self.path_of(id, Some(DEFINITION)))
            .map(str::to_owned);
        if let Some(path) = component {
            table::take(record, "component");
            prim.lines.push(Line::Text(format!(
                "rel cadmpeg:feature:component = <{path}>"
            )));
        }
        let Some(operation) = text(record, "definition/operation/kind").map(str::to_owned) else {
            return;
        };
        if operation == "native" {
            if let Some(Value::String(kind)) =
                table::take(record, "definition/operation/value/kind")
            {
                prim.lines.push(Line::Text(format!(
                    "uniform string cadmpeg:feature:sourceType = {}",
                    quoted(&kind)
                )));
            }
        }
        if table::at(record, "unstated").is_none() {
            if let Some(value) = record.pointer_mut("/definition/operation/value") {
                table::mark_unstated(&operation, value);
            }
        }
        self.operands(prim, record, table::OPERATION, &operation);
        if let Some(operands) = table::take(record, table::OPERATION) {
            table::put(record, table::ENCODED_OPERATION, operands);
        }
        if table::snake(&table::camel(&operation)) == operation {
            table::take(record, "definition/operation/kind");
            prim.lines.insert(
                0,
                Line::Text(format!(
                    "uniform token cadmpeg:feature:operation = {}",
                    quoted(&table::camel(&operation))
                )),
            );
        }
    }
}

/// The items of a sketch arena, by their sketch.
fn grouped(items: Vec<Value>) -> BTreeMap<String, Vec<Value>> {
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for item in items {
        let sketch = text(&item, "sketch").unwrap_or_default().to_owned();
        out.entry(sketch).or_default().push(item);
    }
    out
}

#[cfg(test)]
mod design_writer_tests {
    use super::*;

    #[test]
    fn links_deduplicates_paths_in_first_seen_order() {
        let mut scene = Scene::default();
        scene.hold("id:a", "/Root/A", "face", Some(0));
        scene.hold("id:b", "/Root/B", "edge", Some(1));
        scene.hold("id:a2", "/Root/A", "face", Some(2));
        scene.hold("id:c", "/Root/C", "vertex", None);
        let drivers = FastMap::default();
        let mut links = Links {
            scene: &scene,
            drivers: &drivers,
            paths: Vec::new(),
            path_index: FastMap::default(),
        };
        assert_eq!(links.link("id:a").map(|l| l.prim), Some(0));
        assert_eq!(links.link("id:b").map(|l| l.prim), Some(1));
        assert_eq!(links.link("id:a2").map(|l| l.prim), Some(0));
        assert_eq!(links.link("id:a").map(|l| l.prim), Some(0));
        assert_eq!(links.link("id:c").map(|l| l.prim), Some(2));
        assert!(links.link("id:missing").is_none());
        assert_eq!(links.paths, vec!["/Root/A", "/Root/B", "/Root/C"]);
    }
}
