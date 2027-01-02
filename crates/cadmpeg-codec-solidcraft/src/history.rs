// SPDX-License-Identifier: Apache-2.0
//! The feature history: features, sketches, and their order.
//!
//! Each feature record becomes one neutral feature, in document order, with
//! its name and suppression, on the one timeline of the root definition's
//! design scope. A sketch becomes a neutral sketch on its plane with its
//! points and curves as entities. Extrude, revolve, and the box, cylinder,
//! cone, sphere, and torus primitives carry their operation: profile,
//! direction, extent, axis, dimensions, placement, and boolean. A length or
//! count that is one parameter stays bound to it. Every other length and
//! angle is its expression evaluated over the design's parameters.
//! Every other feature, and one whose inputs do not resolve, is a native
//! operation of its type that keeps its scalar fields; its record stays in
//! the retained document. A feature that made a body of the final cached
//! state names that body; a body no feature made is unproduced.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod assembly;
mod bind;
mod constraints;
mod expr;
mod fabrication;
mod fields;
pub(crate) mod make;
mod motion;
pub(crate) mod names;
mod operations;
mod records;
mod routes;
mod rules;
mod sketch;
mod welds;

pub(crate) fn is_reserved_name(name: &str) -> bool {
    expr::is_reserved_name(name)
}

pub(crate) fn origin_plane(name: &str) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let frame = sketch::origin_plane(name)?;
    Some((frame.origin, frame.x, frame.normal()))
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec_id;
use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, FrameValue};
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, NativeGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{NameEntry, NameTable, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, RadialDimension, Span};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Planar, PlanarCurve, Sketch, SketchEntity,
    SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, HoleDraft, Primitive,
    PrimitiveShape, Revolve,
};
use cadmpeg_ir::design::options::{BooleanOp, NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::parameter::{
    listed_positions, name_is_free, DesignParameter, ParameterDefinition, ParameterOwner,
    ParameterValue,
};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::regions::linear_form::LinearForm;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::stated_relation::{CurvePoint, EntityClass};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::Exactness;
use serde_json::{Map, Value};

use crate::document::{is_list, list};
use crate::loss::SolidcraftLossCode;
use constraints::DimensionParameter;
use expr::{Kind, Scope};
use records::{Decoded, Records};
use sketch::{Frame, V3};

fn malformed(error: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!("solidcraft history record: {error}"))
}

/// The lists whose parameters one feature can own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ParameterList {
    Records,
    Formulas,
    Dimensions,
}

#[derive(Default)]
struct Tally {
    /// Feature records without an id of their own.
    nameless: usize,
    native: BTreeMap<String, usize>,
    unresolved: usize,
    curves: usize,
    selections: usize,
    planes: usize,
    native_constraints: usize,
    dropped_constraints: usize,
    parameters_undecoded: usize,
    unlinked_parameters: usize,
    rounded_counts: usize,
    unit_param_assumed: bool,
    power_sign_assumed: bool,
    revolve_side_assumed: bool,
    omitted: Vec<Omitted>,
}

#[derive(Debug)]
struct Omitted {
    owner: String,
    fields: Vec<String>,
}

struct SketchUse {
    frame: Frame,
    points: Vec<Option<sketch::SketchPoint>>,
    body: Value,
    entities: BTreeSet<String>,
}

struct Walk<'w, 'c> {
    ctx: &'w DecodeContext<'c>,
    scope: Scope,
    ir: &'w mut CadIr,
    annotations: &'w mut AnnotationBuilder,
    tally: Tally,
    sketches: BTreeMap<u64, SketchUse>,
    planes: BTreeMap<u64, Frame>,
    axes: assembly::ResolvedAxes,
    owners: BTreeMap<String, u64>,
    dimension_parameters: Vec<(u64, DimensionParameter)>,
    formulas: Vec<expr::Owned>,
    features: Vec<(u64, u64, Feature)>,
    faces: BTreeMap<u64, names::ExtrudeFace>,
    order: BTreeMap<u64, usize>,
    /// The names of the bodies that the features so far make.
    bodies: bind::BodyNames,
    integers: BTreeSet<String>,
    replays: BTreeMap<u64, crate::seed_replay::SeedReplay>,
    migrated: &'w crate::migrate::MigratedDefaults,
}

/// What decoding the product structure and the feature history gave.
#[derive(Default)]
pub(crate) struct History {
    /// The annotations of the feature history.
    pub(crate) annotations: AnnotationBuilder,
    /// The classes of the content that no neutral record states, beside that
    /// of the joints.
    pub(crate) unread: BTreeSet<ArenaClass>,
    /// Whether the `assembly` section holds content that no neutral record
    /// states.
    pub(crate) unread_joints: bool,
    /// The sections of the design's other records that hold content that no
    /// neutral record states.
    pub(crate) unread_sections: BTreeSet<&'static str>,
    /// Whether the `timeline_groups` section holds content that no neutral
    /// folder states.
    pub(crate) unread_timeline_groups: bool,
    /// Persistent face-name catalog from the decoded timeline.
    pub(crate) face_names: names::FaceNameCatalog,
}

/// Decodes the product structure of `document` into `ir` and, at design depth,
/// its feature history. The history is one part: where it does not decode, the
/// product structure and the model stand. `outputs` maps a feature id to the
/// bodies of the final state that it made, and `components` a component id to
/// the bodies it owns.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    document: &Map<String, Value>,
    migrated: &crate::migrate::MigratedDefaults,
    outputs: &BTreeMap<u64, Vec<BodyId>>,
    components: &BTreeMap<u64, Vec<BodyId>>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<History, CodecError> {
    let mut history = History::default();
    let features = list(document, "features");
    let params = list(document, "params");
    for (names, class) in [
        (["features", "params"], ArenaClass::Design),
        (["components", "occurrences"], ArenaClass::Model),
    ] {
        if !names.iter().all(|name| is_list(document, name)) {
            history.unread.insert(class);
        }
    }
    ctx.charge_entities(u64_from_index(features.len()), "solidcraft feature history")?;
    let mut structure = assembly::Assembly { ctx, ir }.decode_structure(document, components)?;
    losses.append(&mut structure.losses);
    if structure.unread_occurrences {
        history.unread.insert(ArenaClass::Model);
    }
    if ctx.depth() < DecodeDepth::Design {
        let mut assembled = assembly::Assembly { ctx, ir }.decode_joints(
            document,
            &assembly::ResolvedAxes::default(),
            None,
        )?;
        losses.append(&mut assembled.losses);
        history.unread_joints = assembled.unread_joints || !assembled.joints.is_empty();
        if !(features.is_empty() && params.is_empty()) {
            history.unread.insert(ArenaClass::Design);
        }
        return Ok(history);
    }
    let has_joints = document
        .get("assembly")
        .and_then(|assembly| assembly.get("joints"))
        .and_then(Value::as_array)
        .is_some_and(|joints| !joints.is_empty());
    let projected = project_layer(ctx, &codec_id!("solidcraft"), ir, losses, |ir, losses| {
        let mut annotations = AnnotationBuilder::new();
        let scope = Scope::of(params);
        let integers = bind::integer_names(&scope, features);
        let mut unread_sections = BTreeSet::new();
        let (reserved_names, unread_reserved_body_names) = parse_reserved_body_names(document);
        let mut bodies = bind::BodyNames::default();
        bodies.reserve_names(reserved_names);
        if unread_reserved_body_names {
            unread_sections.insert("reserved_body_names");
            losses.push(SolidcraftLossCode::DocumentSectionUndecoded.note(
                "document section reserved_body_names is not a list of strings and stays in the \
                 retained section",
            ));
        }
        let mut walk = Walk {
            ctx,
            scope,
            ir,
            tally: Tally::default(),
            sketches: BTreeMap::new(),
            planes: BTreeMap::new(),
            axes: assembly::ResolvedAxes::default(),
            owners: BTreeMap::new(),
            dimension_parameters: Vec::new(),
            formulas: Vec::new(),
            features: Vec::new(),
            faces: BTreeMap::new(),
            order: BTreeMap::new(),
            bodies,
            integers,
            replays: BTreeMap::new(),
            migrated,
            annotations: &mut annotations,
        };
        let mut seen = BTreeSet::new();
        for record in features {
            let feature_id = record.get("id").and_then(Value::as_u64);
            let Some(feature_id) = feature_id.filter(|id| seen.insert(*id)) else {
                walk.tally.nameless = walk
                    .tally
                    .nameless
                    .checked_add(1)
                    .ok_or_else(|| malformed("nameless feature count overflow"))?;
                walk.bodies.read(None, record);
                continue;
            };
            walk.feature(feature_id, record)?;
            walk.bodies.read(Some(feature_id), record);
        }
        let records = Records {
            root: make::product_id("0"),
            scope: &walk.scope,
            faces: names::FaceCatalog {
                faces: &walk.faces,
                order: &walk.order,
                bodies: &walk.bodies,
            },
            sketches: &walk.sketches,
            bodies: &walk.bodies,
            occurrences: walk
                .ir
                .model
                .occurrences
                .iter()
                .map(|occurrence| occurrence.id.clone())
                .collect(),
        };
        let mut assembled = assembly::Assembly { ctx, ir: walk.ir }.decode_joints(
            document,
            &walk.axes,
            Some(&records),
        )?;
        losses.append(&mut assembled.losses);
        let mut kept = Kept {
            losses,
            omitted: &mut walk.tally.omitted,
            unread_sections: &mut unread_sections,
        };
        let motions = std::mem::take(&mut assembled.motions);
        let motion = SolidcraftLossCode::MotionUndecoded;
        walk.formulas.extend(motions.formulas);
        assembled
            .joints
            .extend(kept.keep(motion, motions.couplings, |link| link.id.as_str()));
        let design = &mut walk.ir.design;
        design.motion_studies = kept.keep(motion, motions.studies, |study| study.id.as_str());
        design.motion_traces = kept.keep(motion, motions.traces, |trace| trace.id.as_str());
        design.contact_sets = kept.keep(motion, motions.contacts, |set| set.id.as_str());
        design.welds = kept.keep(
            SolidcraftLossCode::WeldUndecoded,
            welds::decode(&records, document),
            |weld| weld.id.as_str(),
        );
        design.cable_routes = kept.keep(
            SolidcraftLossCode::CableRouteUndecoded,
            routes::decode(&records, document),
            |route| route.id.as_str(),
        );
        let (rules, unread_rules) = rules::decode(&records, document);
        design.configuration_rules.extend(rules);
        kept.keep(
            SolidcraftLossCode::ConfigurationUndecoded,
            unread_rules,
            |()| "a configuration rule",
        );
        let design_records = [
            design.welds.len(),
            design.cable_routes.len(),
            design.motion_studies.len(),
            design.motion_traces.len(),
            design.contact_sets.len(),
        ]
        .into_iter()
        .try_fold(0_u64, |acc, len| acc.checked_add(u64_from_index(len)))
        .ok_or_else(|| malformed("solidcraft design record count overflow"))?;
        ctx.charge_entities(design_records, "solidcraft design records")?;
        let unread_joints = assembled.unread_joints || unread_sections.remove("assembly");
        let (folders, unread_timeline_groups) = timeline_folders(document, &walk.order);
        if unread_timeline_groups {
            losses.push(SolidcraftLossCode::DocumentSectionUndecoded.note(
                "some timeline_groups entries cannot be represented as contiguous timeline \
                 folders and stay in the retained section",
            ));
        }
        walk.design(params, outputs, assembled, folders)?;
        losses.extend(walk.tally.losses());
        let unread = walk.tally.unread();
        let face_names = names::FaceNameCatalog::new(walk.faces, walk.order, walk.bodies);
        Ok(Projected {
            annotations,
            unread,
            unread_joints,
            unread_timeline_groups,
            unread_sections,
            face_names,
        })
    })?;
    let unread = match projected {
        Some(projected) => {
            history.annotations = projected.annotations;
            history.unread_joints = projected.unread_joints;
            history.unread_timeline_groups = projected.unread_timeline_groups;
            history.unread_sections = projected.unread_sections;
            history.face_names = projected.face_names;
            projected.unread
        }
        None => {
            history.unread_joints |= has_joints;
            history.unread_timeline_groups |= document.contains_key("timeline_groups");
            if document.contains_key("reserved_body_names") {
                history.unread_sections.insert("reserved_body_names");
            }
            history.unread_sections.extend(RECORD_SECTIONS);
            true
        }
    };
    if unread {
        history.unread.insert(ArenaClass::Design);
    }
    Ok(history)
}

/// The sections whose records decode only at design depth, beside the
/// timeline.
pub(crate) const RECORD_SECTIONS: &[&str] = &[
    "welds",
    "weld_bodies",
    "weld_sequence",
    "cable_routes",
    "configs",
];

/// What the feature history gave where it decoded.
struct Projected {
    annotations: AnnotationBuilder,
    unread: bool,
    unread_joints: bool,
    unread_timeline_groups: bool,
    unread_sections: BTreeSet<&'static str>,
    face_names: names::FaceNameCatalog,
}

/// Where the parts of design records that no neutral record states go.
struct Kept<'a> {
    losses: &'a mut Vec<LossNote>,
    omitted: &'a mut Vec<Omitted>,
    unread_sections: &'a mut BTreeSet<&'static str>,
}

impl Kept<'_> {
    /// The records of `decoded`, with a loss of `code` for the rest.
    fn keep<T>(
        &mut self,
        code: SolidcraftLossCode,
        decoded: Decoded<T>,
        owner: impl Fn(&T) -> &str,
    ) -> Vec<T> {
        self.unread_sections.extend(decoded.unread_sections);
        if !decoded.dropped.is_empty() {
            self.losses.push(code.note(format!(
                "{} have no neutral form and stay in the retained section",
                decoded.dropped.join(", ")
            )));
        }
        let mut records = Vec::new();
        for (record, fields) in decoded.records {
            if !fields.is_empty() {
                self.omitted.push(Omitted {
                    owner: owner(&record).to_owned(),
                    fields,
                });
            }
            records.push(record);
        }
        records
    }
}

impl Tally {
    /// Whether the document holds history content that no record of the design
    /// states.
    fn unread(&self) -> bool {
        self.nameless > 0
            || !self.omitted.is_empty()
            || self.curves > 0
            || self.dropped_constraints > 0
            || self.planes > 0
            || self.parameters_undecoded > 0
            || self.unlinked_parameters > 0
    }

    fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if self.nameless > 0 {
            losses.push(SolidcraftLossCode::HistoryUndecoded.note(format!(
                "{} feature records have no id that reads, or that of an earlier record, and stay \
                 in the retained document",
                self.nameless
            )));
        }
        if !self.native.is_empty() {
            let total: usize = self.native.values().sum();
            losses.push(SolidcraftLossCode::HistoryUndecoded.note(format!(
                "{total} feature records are native operations without neutral semantics{}: {}",
                if self.unresolved > 0 {
                    format!(
                        ", {} of them because their inputs do not resolve",
                        self.unresolved
                    )
                } else {
                    String::new()
                },
                self.native
                    .iter()
                    .map(|(kind, count)| format!("{count} {kind}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        for Omitted { owner, fields } in &self.omitted {
            losses.push(SolidcraftLossCode::NativeValueOmitted.note(format!(
                "{owner}: {} have no native option and stay in the retained document",
                fields.join(", ")
            )));
        }
        if self.curves > 0 {
            losses.push(SolidcraftLossCode::SketchCurveUntyped.note(format!(
                "{} sketch curves (periodic splines, splines with tangent handles, arcs that do \
                 not end on their circle) have no neutral entity and stay in the retained document",
                self.curves
            )));
        }
        if self.selections > 0 {
            losses.push(SolidcraftLossCode::SelectionUnread.note(format!(
                "{} selections hold a name that is not read, or no name",
                self.selections
            )));
        }
        if self.native_constraints > 0 || self.dropped_constraints > 0 {
            losses.push(SolidcraftLossCode::SketchConstraintNative.note(format!(
                "{} sketch constraints have no neutral family and are native relations{}",
                self.native_constraints,
                if self.dropped_constraints > 0 {
                    format!(
                        "; {} more refer to geometry without a neutral entity and stay in the \
                         retained document",
                        self.dropped_constraints
                    )
                } else {
                    String::new()
                }
            )));
        }
        if self.planes > 0 {
            losses.push(SolidcraftLossCode::SketchPlaneUnresolved.note(format!(
                "{} sketches lie on a plane that depends on the model (a datum or a midplane); \
                 their placement is unresolved",
                self.planes
            )));
        }
        if self.parameters_undecoded > 0 {
            losses.push(SolidcraftLossCode::ParametersUndecoded.note(format!(
                "{} parameter expressions did not evaluate and keep no cached value",
                self.parameters_undecoded
            )));
        }
        if self.unlinked_parameters > 0 {
            losses.push(SolidcraftLossCode::ParametersUndecoded.note(format!(
                "{} sketch dimensions name a parameter that could not be linked because its \
                 quantity does not match or it did not evaluate",
                self.unlinked_parameters
            )));
        }
        if self.rounded_counts > 0 {
            losses.push(SolidcraftLossCode::HistoryPatternCountRounded.note(format!(
                "{} pattern count expressions were not whole and were rounded to the nearest \
                 integer",
                self.rounded_counts
            )));
        }
        if self.unit_param_assumed {
            losses.push(SolidcraftLossCode::HistoryUnitParamAssumed.note(
                "a parameter with the name of a unit was read as the parameter both alone and \
                 after a number",
            ));
        }
        if self.power_sign_assumed {
            losses.push(
                SolidcraftLossCode::HistoryPowerSignAssumed
                    .note("an unparenthesized minus before a power operator was read as (-a)^b"),
            );
        }
        if self.revolve_side_assumed {
            losses.push(SolidcraftLossCode::HistoryRevolveSideAssumed.note(
                "a partial revolve profile spanned the axis, so its side was chosen from the \
                 mean of its bounding curve endpoints",
            ));
        }
        losses
    }
}

pub(crate) const PROFILE_ON_AXIS_MM: f64 = 1.0e-9;

/// The fields of one run of a rectangular pattern record.
pub(crate) struct RunFields {
    pub(crate) direction: &'static str,
    pub(crate) count: &'static str,
    pub(crate) spacing: &'static str,
    /// [`COUNT_EXTENT`] where `extent` states the run instead of `spacing`.
    pub(crate) distance: &'static str,
    pub(crate) extent: &'static str,
    pub(crate) alignment: &'static str,
    pub(crate) reversed: &'static str,
}

pub(crate) const RUN_FIELDS: [RunFields; 2] = [
    RunFields {
        direction: "dir1",
        count: "count1",
        spacing: "spacing1",
        distance: "distance1",
        extent: "extent1",
        alignment: "alignment",
        reversed: "reversed",
    },
    RunFields {
        direction: "dir2",
        count: "count2",
        spacing: "spacing2",
        distance: "distance2",
        extent: "extent2",
        alignment: "alignment2",
        reversed: "reversed2",
    },
];
pub(crate) const COUNT_EXTENT: &str = "count_extent";
pub(crate) mod pattern_keys {
    pub(crate) const RECTANGULAR: &str = "rectangular";
    pub(crate) const CIRCULAR: &str = "circular";
    pub(crate) const PATH: &str = "path";
    pub(crate) const ORIGIN: &str = "origin";
    pub(crate) const AXIS: &str = "axis";
    pub(crate) const COUNT: &str = "count";
    pub(crate) const ANGLE: &str = "angle";
    pub(crate) const ALIGNMENT: &str = "alignment";
    pub(crate) const REVERSED: &str = "reversed";
}

const BOOLEAN_OPS: [(&str, BooleanOp); 3] = [
    ("join", BooleanOp::Join),
    ("cut", BooleanOp::Cut),
    ("intersect", BooleanOp::Intersect),
];

/// The name of `operation` in a record. `None` for one that no record states.
pub(crate) fn boolean_name(operation: &BooleanOp) -> Option<&'static str> {
    let mut operations = BOOLEAN_OPS.iter();
    operations
        .find(|(_, op)| op == operation)
        .map(|(name, _)| *name)
}

/// How far a sketch point may lie from the end or centre of the curve that it
/// defines.
pub(crate) const POINT_ROLE_AGREEMENT_MM: f64 = 1.0e-5;

/// How far, in radians, the rounding of its source moves a full turn.
/// `writer::expr::turn_degrees` uses the tighter 1e-9 deg band so bound angles near `TAU` stay parameterized; literal and bound spans give the same result in sketch and body patterns.
const FULL_TURN_ROUNDING: f64 = 1.0e-9;

/// Adds the side that one curve gives to `key`. Curves of two sides give "both".
pub(crate) fn note_side<K: Ord>(sides: &mut BTreeMap<K, &'static str>, key: K, side: &'static str) {
    sides
        .entry(key)
        .and_modify(|held| {
            if *held != side {
                *held = "both";
            }
        })
        .or_insert(side);
}

/// The angle, in radians, of one side of a revolve: more than nothing and at
/// most a full turn.
pub(crate) fn stated_turn(angle: f64) -> Option<f64> {
    let angle = rounded_turn(angle);
    (angle > 0.0 && angle <= TAU).then_some(angle)
}

pub(crate) fn curve_side(geometry: Option<&PlanarCurve>, reversed: bool) -> Option<&'static str> {
    match geometry {
        Some(PlanarCurve::Line { .. }) => Some(if reversed { "right" } else { "left" }),
        Some(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }) => {
            Some(if reversed { "outside" } else { "inside" })
        }
        _ => None,
    }
}

pub(crate) fn is_full_turn(angle: f64) -> bool {
    cadmpeg_ir::scalar::is_full_turn(angle, FULL_TURN_ROUNDING)
}

/// `angle`, in radians, with a full turn made exact.
pub(crate) fn rounded_turn(angle: f64) -> f64 {
    if is_full_turn(angle) {
        TAU.copysign(angle)
    } else {
        angle
    }
}

const TYPED: &[&str] = &[
    "sketch",
    "extrude",
    "revolve",
    "box",
    "cylinder",
    "cone",
    "sphere",
    "torus",
    "fillet",
    "chamfer",
    "shell",
    "move",
    "remove",
    "combine",
    "scale",
    "pattern",
    "mirror",
    "sweep",
    "loft",
    "construction_plane",
    "construction_axis",
    "sheet_contour",
    "coil",
    "offset_face",
    "delete_face",
    "hole",
    "split_body",
    "split_face",
    "draft",
    "thread",
    "cell_grid",
    "living_hinge",
    "finger_joint",
    "tab_slot",
];

impl Walk<'_, '_> {
    fn feature(&mut self, feature_id: u64, record: &Value) -> Result<(), CodecError> {
        self.order.insert(feature_id, self.order.len());
        self.scope.enter(feature_id.to_string());
        let kind = record
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let key = feature_id.to_string();
        for name in record
            .get("param_names")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            if let Some(name) = name.as_str() {
                self.owners.entry(name.to_owned()).or_insert(feature_id);
            }
        }
        if let Some(object) = record.as_object() {
            for (field, value) in object {
                if field != "sketch" {
                    self.claim(value, feature_id);
                }
            }
        }
        if kind == "construction_plane" {
            if let Some(frame) = record
                .get("plane")
                .and_then(|plane| sketch::plane(plane, &self.scope, &self.planes, 0))
            {
                self.planes.insert(feature_id, frame);
            }
        }
        if kind == "construction_axis" {
            if let Some(line) = record
                .get("def")
                .and_then(|def| sketch::construction_axis(def, &self.scope, &self.planes))
            {
                let component = record.get("component").and_then(Value::as_u64).unwrap_or(0);
                self.axes.insert(
                    feature_id,
                    component,
                    record.get("name").and_then(Value::as_str),
                    line,
                );
            }
        }
        let operation = match kind {
            "sketch" => self.sketch(record, &key, feature_id)?,
            "extrude" => extrude(
                record,
                &self.scope,
                &self.sketches,
                &self.bodies,
                &self.ir.design.sketch_entities,
            ),
            "revolve" => revolve(
                record,
                &self.scope,
                &self.sketches,
                &self.bodies,
                &self.ir.design.sketch_entities,
                &mut self.tally.revolve_side_assumed,
            ),
            "box" | "cylinder" | "cone" | "sphere" | "torus" => {
                primitive(kind, record, &self.scope, &self.bodies)
            }
            _ => {
                let inputs = operations::Inputs {
                    scope: &self.scope,
                    planes: &self.planes,
                    sketches: &self.sketches,
                    faces: names::FaceCatalog {
                        faces: &self.faces,
                        order: &self.order,
                        bodies: &self.bodies,
                    },
                    integers: &self.integers,
                    replays: &self.replays,
                    bodies: &self.bodies,
                    sketch_entities: &self.ir.design.sketch_entities,
                    unread: Cell::new(0),
                    omitted: RefCell::new(Vec::new()),
                };
                let operation = inputs.operation(kind, record);
                if operation.is_some() {
                    self.tally.selections = self
                        .tally
                        .selections
                        .checked_add(inputs.unread.get())
                        .ok_or_else(|| malformed("selection count overflow"))?;
                    let omitted = inputs.omitted.into_inner();
                    if !omitted.is_empty() {
                        self.tally.omitted.push(Omitted {
                            owner: format!("feature {feature_id}"),
                            fields: omitted,
                        });
                    }
                }
                operation
            }
        };
        let (rounded, unit_param, power_sign) = self.scope.take_assumptions();
        self.tally.rounded_counts = self
            .tally
            .rounded_counts
            .checked_add(rounded)
            .ok_or_else(|| malformed("rounded count overflow"))?;
        self.tally.unit_param_assumed |= unit_param;
        self.tally.power_sign_assumed |= power_sign;
        let formulas = self.scope.take_formulas();
        let unread_bodies = self.bodies.take_unread();
        let operation = match operation {
            Some(operation) => {
                if make::unknown_operation(record) {
                    self.tally.omitted.push(Omitted {
                        owner: format!("feature {feature_id}"),
                        fields: vec!["operation".to_owned()],
                    });
                }
                let unread_profile = match &operation {
                    FeatureOperation::Extrude(extrude) => Some(&extrude.profile.picks),
                    FeatureOperation::Revolve(revolve) => Some(&revolve.profile.picks),
                    _ => None,
                }
                .map_or(0, |picks| match picks {
                    cadmpeg_ir::design::selection::Picks::Named(members) => members
                        .as_slice()
                        .iter()
                        .filter(|pick| {
                            matches!(
                                pick.target,
                                cadmpeg_ir::design::selection::PickTarget::Native { .. }
                            )
                        })
                        .count(),
                    _ => 0,
                });
                self.tally.selections = self
                    .tally
                    .selections
                    .checked_add(unread_bodies)
                    .and_then(|total| total.checked_add(unread_profile))
                    .ok_or_else(|| malformed("selection count overflow"))?;
                self.formulas.push((key.clone(), formulas));
                operation
            }
            None => {
                if TYPED.contains(&kind) {
                    self.tally.unresolved = self
                        .tally
                        .unresolved
                        .checked_add(1)
                        .ok_or_else(|| malformed("unresolved feature count overflow"))?;
                }
                let entry = self.tally.native.entry(kind.to_owned()).or_default();
                *entry = entry
                    .checked_add(1)
                    .ok_or_else(|| malformed("native feature count overflow"))?;
                let make::Stated { options, omitted } =
                    make::options(record, &["id", "name", "type", "suppressed"]);
                if !omitted.is_empty() {
                    self.tally.omitted.push(Omitted {
                        owner: format!("feature {feature_id}"),
                        fields: omitted,
                    });
                }
                let geometry = (kind == "body_transfer"
                    && record.get("transform").is_some_and(is_identity_transform))
                .then_some(NativeGeometry::None);
                native(kind, options, geometry)?
            }
        };
        self.replays
            .insert(feature_id, crate::seed_replay::seed_replay(&operation));
        if let Some(face) = names::extrude_face(record, &operation) {
            self.faces.insert(feature_id, face);
        }
        let id = make::feature_id(&key);
        if self.migrated.participants.contains(&feature_id)
            || self.migrated.through_all_by_direction.contains(&feature_id)
        {
            self.annotations
                .field_exactness(id.as_ref(), "definition", Exactness::Inferred)?;
        }
        self.features.push((
            feature_id,
            record.get("component").and_then(Value::as_u64).unwrap_or(0),
            Feature {
                name: record
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                suppressed: record
                    .get("suppressed")
                    .and_then(Value::as_bool)
                    .map(Dimension::Literal),
                ..Feature::new(id, FeatureDefinition::new(operation))
            },
        ));
        Ok(())
    }

    fn sketch(
        &mut self,
        record: &Value,
        key: &str,
        feature_id: u64,
    ) -> Result<Option<FeatureOperation>, CodecError> {
        let Some(body) = record.get("sketch") else {
            return Ok(None);
        };
        let sketch_id = make::sketch_id(key);
        let frame = record
            .get("plane")
            .and_then(|plane| sketch::plane(plane, &self.scope, &self.planes, 0));
        let upgraded = record
            .get("plane")
            .and_then(|plane| plane.get("migrated"))
            .is_some();
        if frame.is_none() {
            self.tally.planes = self
                .tally
                .planes
                .checked_add(1)
                .ok_or_else(|| malformed("plane count overflow"))?;
        }
        let mut placed: Construction<kinds::Frame> = Construction::default();
        match frame.as_ref().and_then(make::frame_value) {
            Some(value) => placed.resolved = Some(value),
            None => {
                let source = record.get("plane").unwrap_or(&Value::Null).to_string();
                placed.inputs = make::unread(source)
                    .map(ConstructionInput::coincident)
                    .into_iter()
                    .collect();
            }
        }
        if placed.resolved.is_some() {
            if let Some(selection) = record.get("plane").and_then(|plane| {
                names::face_selection(
                    plane,
                    names::FaceCatalog {
                        faces: &self.faces,
                        order: &self.order,
                        bodies: &self.bodies,
                    },
                )
            }) {
                placed.inputs = vec![ConstructionInput::coincident(selection)];
            }
        }
        let points = sketch::points(body);
        let curves = body
            .get("curves")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let sketch_records = u64_from_index(curves.len())
            .checked_add(u64_from_index(points.len()))
            .ok_or_else(|| malformed("solidcraft sketch record count overflow"))?;
        self.ctx
            .charge_entities(sketch_records, "solidcraft sketch")?;
        self.ir.design.sketches.push(Sketch::new(
            sketch_id.clone(),
            make::feature_id(key),
            SketchPlane::Placed(Box::new(placed)),
            SketchSolve::new(EvaluationStatus::Current),
        ));
        if upgraded {
            self.annotations
                .field_exactness(sketch_id.as_ref(), "plane", Exactness::Derived)?;
        }
        let mut loci = constraints::Loci::new(key);
        let mut typed = BTreeSet::new();
        let mut roles: BTreeMap<u64, Vec<EntityRole<Planar>>> = BTreeMap::new();
        let mut placing = Vec::new();
        for (index, curve) in (0_u64..).zip(curves) {
            let entity = curve
                .get("id")
                .and_then(Value::as_str)
                .zip(sketch::curve_geometry(curve, &points));
            let Some((curve_id, geometry)) = entity else {
                self.tally.curves = self
                    .tally
                    .curves
                    .checked_add(1)
                    .ok_or_else(|| malformed("curve count overflow"))?;
                continue;
            };
            let flag = |name: &str| curve.get(name).and_then(Value::as_bool) == Some(true);
            let entity_id = make::entity_id(&format!("{key}:{curve_id}"));
            for (point, role) in curve_roles(curve) {
                roles.entry(point).or_default().push(EntityRole {
                    of: entity_id.clone(),
                    role,
                });
            }
            if sketch::infinite_line(curve) {
                loci.endless.insert(index);
                placing.extend(
                    ["a", "b"]
                        .iter()
                        .filter_map(|field| Some((index, curve.get(*field)?.as_u64()?))),
                );
            }
            loci.curves.insert(index, entity_id.clone());
            loci.classes
                .insert(entity_id.clone(), EntityClass::from(&geometry));
            loci.bounded
                .insert(entity_id.clone(), geometry.is_bounded());
            typed.insert(curve_id.to_owned());
            self.ir.design.sketch_entities.push(entity_record(
                entity_id,
                &sketch_id,
                geometry,
                Vec::new(),
                Some(flag("construction") || flag("infinite") || flag("centerline")),
                flag("centerline").then_some(true),
            ));
        }
        let origin_named = body
            .get("constraints")
            .and_then(Value::as_array)
            .is_some_and(|constraints| {
                constraints.iter().any(|constraint| {
                    constraint.get("type").and_then(Value::as_str) == Some("midpoint")
                        && constraint.get("p").and_then(Value::as_u64) == Some(0)
                })
            });
        let mut constrained = constraints::point_operands(body);
        constrained.extend((0_u64..).zip(&points).filter_map(|(index, point)| {
            let point = point.as_ref()?;
            (point.fixed && point.id != "origin").then_some(index)
        }));
        let on_endless = constraints::points_on(body, &loci.endless);
        let placed =
            cadmpeg_core::decode::unique_index(placing.iter().map(|&(_, point)| (point, ())));
        let only_placing: BTreeSet<u64> = placed
            .iter()
            .filter(|(_, once)| once.is_some())
            .map(|(&point, _)| point)
            .filter(|point| !roles.contains_key(point) && !constrained.contains(point))
            .collect();
        let has_origin = points
            .first()
            .and_then(Option::as_ref)
            .is_some_and(|point| point.id == "origin");
        placing.retain(|(_, point)| !only_placing.contains(point) || (*point == 0 && has_origin));
        let mut origin = None;
        for (index, point) in (0_u64..).zip(&points) {
            let Some(point) = point else {
                continue;
            };
            let is_origin = point.id == "origin";
            if !is_origin && only_placing.contains(&index) {
                continue;
            }
            let held = roles.remove(&index).unwrap_or_default();
            if is_origin && held.is_empty() && !origin_named {
                continue;
            }
            let Some(position) = make::point2(point.pos) else {
                self.tally.curves = self
                    .tally
                    .curves
                    .checked_add(1)
                    .ok_or_else(|| malformed("curve count overflow"))?;
                continue;
            };
            let entity_id = make::entity_id(&format!("{key}:{}", point.id));
            loci.points.insert(index, entity_id.clone());
            loci.positions.insert(entity_id.clone(), point.pos);
            if point.fixed && !is_origin {
                loci.fixed.insert(index, point.id.clone());
            }
            for EntityRole { of, role } in &held {
                if let Some(point) = CurvePoint::of_role(role) {
                    loci.roles.insert((of.clone(), point), entity_id.clone());
                }
            }
            if is_origin {
                origin = Some(entity_id.clone());
            }
            let helper = is_origin
                || (held.is_empty()
                    && (placed.contains_key(&index) || on_endless.contains(&index)));
            self.ir.design.sketch_entities.push(entity_record(
                entity_id,
                &sketch_id,
                PlanarCurve::Point(position),
                held,
                helper.then_some(true),
                None,
            ));
        }
        let relations = constraints::SketchScope {
            key,
            sketch: &sketch_id,
            loci: &loci,
            scope: &self.scope,
        }
        .relations(body, origin.as_ref(), &placing);
        self.ir
            .design
            .sketch_constraints
            .extend(relations.constraints);
        self.dimension_parameters.extend(
            relations
                .parameters
                .into_iter()
                .map(|parameter| (feature_id, parameter)),
        );
        for name in relations.driven {
            self.owners.entry(name).or_insert(feature_id);
        }
        self.tally.native_constraints = self
            .tally
            .native_constraints
            .checked_add(relations.native)
            .ok_or_else(|| malformed("native constraint count overflow"))?;
        self.tally.dropped_constraints = self
            .tally
            .dropped_constraints
            .checked_add(relations.dropped)
            .ok_or_else(|| malformed("dropped constraint count overflow"))?;
        self.tally.unlinked_parameters = self
            .tally
            .unlinked_parameters
            .checked_add(relations.unlinked_params)
            .ok_or_else(|| malformed("unlinked parameter count overflow"))?;
        self.tally
            .omitted
            .extend(relations.omitted.into_iter().map(|(name, fields)| Omitted {
                owner: format!("constraint {name} of feature {feature_id}"),
                fields,
            }));
        if let Some(frame) = frame {
            self.sketches.insert(
                feature_id,
                SketchUse {
                    frame,
                    points,
                    body: body.clone(),
                    entities: typed,
                },
            );
        }
        Ok(Some(FeatureOperation::Sketch(sketch_id)))
    }
}

fn curve_roles(curve: &Value) -> Vec<(u64, DefiningRole)> {
    let index = |field: &str| curve.get(field).and_then(Value::as_u64);
    let ends = |start: Option<u64>, end: Option<u64>| {
        [
            start.map(|point| (point, DefiningRole::Start)),
            end.map(|point| (point, DefiningRole::End)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
    };
    let centre = || index("c").map(|point| (point, DefiningRole::Center));
    match curve.get("type").and_then(Value::as_str) {
        Some("line") if sketch::infinite_line(curve) => Vec::new(),
        Some("line" | "conic") => ends(index("a"), index("b")),
        Some("arc") => ends(index("a"), index("b"))
            .into_iter()
            .chain(centre())
            .collect(),
        Some("circle" | "ellipse") => centre().into_iter().collect(),
        Some("spline") => {
            let pts = curve.get("pts").and_then(Value::as_array);
            ends(
                pts.and_then(|pts| pts.first()).and_then(Value::as_u64),
                pts.and_then(|pts| pts.last()).and_then(Value::as_u64),
            )
        }
        _ => Vec::new(),
    }
}

fn entity_record(
    id: SketchEntityId,
    sketch: &SketchId,
    geometry: PlanarCurve,
    roles: Vec<EntityRole<Planar>>,
    construction: Option<bool>,
    centerline: Option<bool>,
) -> SketchEntity<Planar> {
    SketchEntity {
        roles,
        construction,
        centerline,
        ..SketchEntity::new(id, sketch.clone(), EntityDefinition::Free(geometry))
    }
}

fn unit_of(kind: Kind, declared: Option<&str>) -> Option<Unit> {
    let default = match kind {
        Kind::Length => UnitSymbol::Mm,
        Kind::Angle => UnitSymbol::Rad,
        Kind::Unitless => return None,
    };
    let symbol = declared.and_then(expr::symbol).unwrap_or(default);
    Some(Unit::from(symbol))
}

fn value_kind(kind: Kind) -> ValueKind {
    ValueKind::Quantity(match kind {
        Kind::Length => Quantity::LENGTH,
        Kind::Angle => Quantity::ANGLE,
        Kind::Unitless => Quantity::REAL,
    })
}

fn source_expression(text: &str, references: &BTreeSet<String>) -> Expression {
    let reference = |name: &str| ParameterRef::new(RefTarget::Parameter(make::parameter_id(name)));
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut placed = Vec::new();
    let mut at = 0_usize;
    while let Some(tail) = text.get(at..) {
        let Some(offset) = tail.find(word) else {
            break;
        };
        let Some(start) = at.checked_add(offset) else {
            break;
        };
        let Some(after_start) = text.get(start..) else {
            break;
        };
        at = after_start
            .find(|c| !word(c))
            .and_then(|end_off| start.checked_add(end_off))
            .unwrap_or(text.len());
        if let Some(span) = text.get(start..at) {
            if references.contains(span) {
                placed.push((start..at, reference(span)));
            }
        }
    }
    Expression::source(
        ExpressionDialect::Native(cadmpeg_core::nonblank_const!("solidcraft")),
        text,
        placed,
        references.iter().map(|name| reference(name)),
    )
}

impl Walk<'_, '_> {
    fn claim(&mut self, value: &Value, feature_id: u64) {
        match value {
            Value::String(text) => {
                if self.scope.knows(text) {
                    self.owners.entry(text.clone()).or_insert(feature_id);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.claim(item, feature_id);
                }
            }
            Value::Object(object) => {
                for item in object.values() {
                    self.claim(item, feature_id);
                }
            }
            _ => {}
        }
    }

    fn parameters(
        &mut self,
        params: &[Value],
        definition: &ProductDefinitionId,
    ) -> Result<(), CodecError> {
        let records: Vec<(&str, &str, &Value)> = params
            .iter()
            .filter_map(|param| {
                Some((
                    param.get("name")?.as_str()?,
                    param.get("expr")?.as_str()?,
                    param,
                ))
            })
            .collect();
        let names: BTreeSet<&str> = records.iter().map(|(name, _, _)| *name).collect();
        let dimensions = std::mem::take(&mut self.dimension_parameters);
        let formulas: Vec<_> = std::mem::take(&mut self.formulas)
            .into_iter()
            .flat_map(|(feature, formulas)| {
                formulas
                    .into_iter()
                    .map(move |held| (feature.clone(), held))
            })
            .collect();
        let parameter_records = [records.len(), dimensions.len(), formulas.len()]
            .into_iter()
            .try_fold(0_u64, |acc, len| acc.checked_add(u64_from_index(len)))
            .ok_or_else(|| malformed("solidcraft parameter record count overflow"))?;
        self.ctx
            .charge_entities(parameter_records, "solidcraft parameters")?;
        let first = self.ir.design.parameters.len();
        // The owner and the list of each parameter, in the order of the pushes.
        let mut held = Vec::new();
        let mut counts: BTreeMap<Option<String>, u32> = BTreeMap::new();
        let mut position = |owner: Option<String>, list| -> Result<u32, CodecError> {
            held.push((owner.clone(), list));
            let next = counts.entry(owner).or_insert(0);
            let current = *next;
            *next = current
                .checked_add(1)
                .ok_or_else(|| malformed("parameter position overflow"))?;
            Ok(current)
        };
        for (name, text, param) in records {
            let model = param.get("model").and_then(Value::as_bool) == Some(true);
            let owner = model.then(|| self.owners.get(name).copied()).flatten();
            let references: BTreeSet<String> = self
                .scope
                .references(text)
                .into_iter()
                .filter(|reference| reference != name && names.contains(reference.as_str()))
                .collect();
            let (value, node) = match self.scope.definition(name) {
                Some((value, kind, node)) => (Some((value, kind)), node),
                None => {
                    self.tally.parameters_undecoded = self
                        .tally
                        .parameters_undecoded
                        .checked_add(1)
                        .ok_or_else(|| malformed("undecoded parameter count overflow"))?;
                    (None, None)
                }
            };
            let declared = param.get("unit").and_then(Value::as_str);
            let declared_kind = value
                .map(|(_, kind)| kind)
                .or_else(|| declared.and_then(expr::unit).map(|(kind, _)| kind));
            let integer = self
                .integers
                .contains(name)
                .then(|| {
                    value
                        .and_then(|(number, kind)| (kind == Kind::Unitless).then_some(number))
                        .and_then(bind::whole_count)
                })
                .flatten();
            let id = make::parameter_id(name);
            if value.is_some() && !references.is_empty() {
                self.annotations
                    .field_exactness(id.as_ref(), "value", Exactness::Derived)?;
            }
            let mut source_settings = NativeOptions::new();
            if let (true, Some(key), Some(flag)) = (
                model,
                make::codec_name("model"),
                make::option(&Value::Bool(true)),
            ) {
                source_settings.insert(key, flag);
            }
            self.ir.design.parameters.push(DesignParameter {
                owner: owner
                    .map(|feature| ParameterOwner::Feature(make::feature_id(&feature.to_string()))),
                position: Some(position(
                    owner.map(|owner| owner.to_string()),
                    ParameterList::Records,
                )?),
                name: make::text(name),
                kind: if integer.is_some() {
                    Some(ValueKind::Integer)
                } else {
                    declared_kind.map(value_kind)
                },
                unit: if integer.is_some() {
                    None
                } else {
                    declared_kind.and_then(|kind| unit_of(kind, declared))
                },
                value: if let Some(integer) = integer {
                    Some(ParameterValue::Integer(integer))
                } else {
                    value
                        .and_then(|(value, _)| FiniteReal::new(value))
                        .map(ParameterValue::Number)
                },
                comment: param
                    .get("comment")
                    .and_then(Value::as_str)
                    .filter(|comment| !comment.is_empty())
                    .map(str::to_owned),
                source_settings,
                ..DesignParameter::new(
                    id,
                    definition.clone(),
                    ParameterDefinition::Expression(match node {
                        Some(node) => Expression::Neutral(Neutral(node)),
                        None => source_expression(text, &references),
                    }),
                )
            });
        }
        let (rounded, unit_param, power_sign) = self.scope.take_assumptions();
        self.tally.rounded_counts = self
            .tally
            .rounded_counts
            .checked_add(rounded)
            .ok_or_else(|| malformed("rounded count overflow"))?;
        self.tally.unit_param_assumed |= unit_param;
        self.tally.power_sign_assumed |= power_sign;
        for (feature, (id, formula)) in formulas {
            self.annotations
                .field_exactness(id.as_ref(), "value", Exactness::Derived)?;
            let number = FiniteReal::new(formula.value).map(ParameterValue::Number);
            let count = formula.count.then(|| bind::whole_count(formula.value));
            self.ir.design.parameters.push(DesignParameter {
                owner: Some(ParameterOwner::Feature(make::feature_id(&feature))),
                position: Some(position(Some(feature), ParameterList::Formulas)?),
                name: make::text(&formula.name()),
                kind: Some(if formula.count {
                    ValueKind::Integer
                } else {
                    value_kind(formula.kind)
                }),
                unit: unit_of(formula.kind, None),
                value: count.flatten().map(ParameterValue::Integer).or(number),
                ..DesignParameter::new(
                    id,
                    definition.clone(),
                    ParameterDefinition::Expression(match formula.node {
                        Some(node) => Expression::Neutral(Neutral(node)),
                        None => {
                            let references = self.scope.references(&formula.text);
                            source_expression(&formula.text, &references.into_iter().collect())
                        }
                    }),
                )
            });
        }
        for (feature, parameter) in dimensions {
            let kind = if parameter.angular {
                Kind::Angle
            } else {
                Kind::Length
            };
            let unit = unit_of(kind, None).ok_or_else(|| malformed("a dimension has no unit"))?;
            let stated = if parameter.driven {
                ParameterDefinition::Driven
            } else {
                self.annotations.field_exactness(
                    parameter.id.as_ref(),
                    "definition",
                    Exactness::Inferred,
                )?;
                ParameterDefinition::Expression(match Node::stored(parameter.value, unit.clone()) {
                    Some(literal) => Expression::Neutral(Neutral(literal)),
                    None => source_expression(&parameter.value.to_string(), &BTreeSet::new()),
                })
            };
            let owner = make::feature_id(&feature.to_string());
            let name = make::text(&parameter.name).filter(|name| {
                let held = self.ir.design.parameters.iter();
                name_is_free(name, &owner, held.filter_map(DesignParameter::feature_name))
            });
            self.ir.design.parameters.push(DesignParameter {
                owner: Some(ParameterOwner::Feature(owner)),
                position: Some(position(
                    Some(feature.to_string()),
                    ParameterList::Dimensions,
                )?),
                name,
                kind: Some(value_kind(kind)),
                unit: Some(unit),
                value: FiniteReal::new(parameter.value).map(ParameterValue::Number),
                ..DesignParameter::new(parameter.id, definition.clone(), stated)
            });
        }
        let minted = &mut self.ir.design.parameters[first..];
        let positions =
            listed_positions(minted.iter().zip(held).map(|(parameter, (owner, list))| {
                (owner, list, parameter.id.clone(), parameter.position)
            }));
        for parameter in minted {
            parameter.position = positions.get(&parameter.id).copied();
        }
        Ok(())
    }

    /// Whether the design states a record that is no feature or parameter.
    fn states_records(&self) -> bool {
        let design = &self.ir.design;
        !(design.welds.is_empty()
            && design.cable_routes.is_empty()
            && design.configuration_rules.is_empty()
            && design.motion_studies.is_empty()
            && design.motion_traces.is_empty()
            && design.contact_sets.is_empty())
    }

    fn design(
        &mut self,
        params: &[Value],
        outputs: &BTreeMap<u64, Vec<BodyId>>,
        assembled: assembly::Outcome,
        folders: Vec<Folder>,
    ) -> Result<(), CodecError> {
        let root = make::product_id("0");
        self.parameters(params, &root)?;
        let span: BTreeSet<String> = self
            .ir
            .spanned_definitions(&root)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let several = span.len() > 1;
        let owned: BTreeSet<BodyId> = self
            .ir
            .model
            .product_definitions
            .iter()
            .flat_map(|definition| definition.bodies.iter().cloned())
            .collect();
        let mut produced = Vec::new();
        let mut names = BTreeMap::new();
        let mut features = Vec::new();
        for (record, component, mut feature) in std::mem::take(&mut self.features) {
            let made = outputs.get(&record).map_or(&[][..], Vec::as_slice);
            let definition = make::product_id(&component.to_string());
            if several && span.contains(definition.as_str()) {
                feature.component = Some(definition);
            }
            for (index, body) in (0_u32..).zip(made.iter().filter(|body| owned.contains(*body))) {
                produced.push(body.clone());
                names.insert(
                    EntityRef::Body(body.clone()),
                    NameEntry {
                        name: Some(TopoName::made_body(feature.id.clone(), Some(index))),
                        ..NameEntry::new()
                    },
                );
            }
            features.push(feature);
        }
        let mut joints = assembled.joints;
        if several {
            for joint in &mut joints {
                joint.component = Some(root.clone());
            }
        }
        if features.is_empty()
            && joints.is_empty()
            && assembled.grounded.is_empty()
            && self.ir.design.parameters.is_empty()
            && !self.states_records()
        {
            return Ok(());
        }
        let mut roots = Vec::new();
        let mut current = Vec::new();
        if let Some(last) = features.last() {
            let timeline = make::container_id("timeline")
                .ok_or_else(|| malformed("the timeline has no identity"))?;
            current.push(CurrentState {
                bodies: produced,
                ..CurrentState::new(
                    Position::After(Member::Feature(last.id.clone())),
                    EvaluationStatus::Current,
                )
            });
            self.ir.design.containers.push(Container::Ordered {
                id: timeline.clone(),
                name: None,
                kind: OrderedKind::Timeline,
                members: features
                    .iter()
                    .map(|feature| Member::Feature(feature.id.clone()))
                    .collect(),
                folders,
                rollback: Some(Rollback::End),
                placement: None,
            });
            roots.push(timeline);
        }
        self.ir.design.features.extend(features);
        if !joints.is_empty() {
            let group = make::container_id("joints")
                .ok_or_else(|| malformed("the joint group has no identity"))?;
            self.ir.design.add_feature_group(group.clone(), joints);
            roots.push(group);
        }
        self.ir.design.names = NameTable::from(names);
        let mut scope = DesignScope {
            roots,
            occurrences: assembled
                .grounded
                .into_iter()
                .map(|occurrence| (occurrence, OccurrenceDesign::grounded()))
                .collect(),
            current,
            ..DesignScope::new(root)
        };
        scope.unproduced = self.ir.unproduced_bodies(&scope);
        self.ir.design.scopes.push(scope);
        Ok(())
    }
}

fn timeline_folders(
    document: &Map<String, Value>,
    order: &BTreeMap<u64, usize>,
) -> (Vec<Folder>, bool) {
    if !is_list(document, "timeline_groups") {
        return (Vec::new(), true);
    }
    let mut folders: Vec<Folder> = Vec::new();
    let mut unread = false;
    for group in list(document, "timeline_groups") {
        let Some(object) = group.as_object() else {
            unread = true;
            continue;
        };
        let extra = object.iter().any(|(key, value)| {
            !value.is_null() && !matches!(key.as_str(), "id" | "name" | "features" | "parent")
        });
        let has_parent = object.get("parent").is_some_and(|parent| !parent.is_null());
        if extra || has_parent {
            unread = true;
            continue;
        }
        let Some(ids) = object.get("features").and_then(Value::as_array) else {
            unread = true;
            continue;
        };
        if ids.is_empty() {
            unread = true;
            continue;
        }
        let mut indices = BTreeSet::new();
        let mut valid = true;
        for id in ids {
            let Some(index) = id
                .as_u64()
                .and_then(|id| order.get(&id).copied())
                .and_then(|index| u32::try_from(index).ok())
            else {
                valid = false;
                break;
            };
            if !indices.insert(index) {
                valid = false;
                break;
            }
        }
        if !valid {
            unread = true;
            continue;
        }
        let (Some(&first), Some(&last)) = (indices.first(), indices.last()) else {
            unread = true;
            continue;
        };
        if last
            .checked_sub(first)
            .and_then(|span| usize::try_from(span).ok())
            != indices.len().checked_sub(1)
        {
            unread = true;
            continue;
        }
        let folder = Folder {
            name: object
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            ..Folder::new(first, last)
        };
        if folders.iter().any(|existing| existing.crosses(&folder)) {
            unread = true;
            continue;
        }
        folders.push(folder);
    }
    (folders, unread)
}

/// The dimension that holds `stored`, which is the value of `expr` or its
/// opposite.
fn linked_length(scope: &Scope, expr: &Value, stored: f64) -> Option<Dimension<Length>> {
    bind::magnitude_link(scope, expr, Kind::Length, stored).or_else(|| make::length(stored))
}

/// Like [`linked_length`], for an angle.
fn linked_angle(scope: &Scope, expr: &Value, stored: f64) -> Option<Dimension<Angle>> {
    bind::magnitude_link(scope, expr, Kind::Angle, stored).or_else(|| make::angle(stored))
}

type SketchEntityMap<'a> = BTreeMap<&'a SketchEntityId, &'a SketchEntity<Planar>>;

fn region_targets(
    profiles: Option<&Value>,
    sketch_id: &SketchId,
    sketch_entities: &[SketchEntity<Planar>],
    match_face: impl Fn(
        usize,
        &[&cadmpeg_ir::design::regions::Face],
        &SketchEntityMap<'_>,
    ) -> Option<usize>,
) -> Option<Vec<cadmpeg_ir::design::selection::PickTarget>> {
    use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, SketchRegion};
    let count = profiles?.get("loops")?.as_array()?.len();
    if count == 0 {
        return None;
    }
    let arrangement =
        cadmpeg_ir::design::regions::Arrangement::new(sketch_entities, sketch_id).ok()?;
    let faces = arrangement.faces().ok()?;
    let face_refs: Vec<_> = faces.faces().iter().collect();
    let entities: SketchEntityMap<'_> = sketch_entities
        .iter()
        .rev()
        .map(|entity| (&entity.id, entity))
        .collect();
    let to_uses = |edges: &[cadmpeg_ir::design::regions::FaceUse]| {
        edges
            .iter()
            .map(|usage| BoundaryUse {
                fragment: usage.fragment,
                reversed: Some(usage.reversed),
                ..BoundaryUse::new(usage.entity.clone())
            })
            .collect()
    };
    let mut targets = Vec::with_capacity(count);
    for loop_index in 0..count {
        let matched = face_refs[match_face(loop_index, &face_refs, &entities)?];
        let outer = to_uses(&matched.outer);
        let holes = matched.holes.iter().map(|hole| to_uses(hole)).collect();
        targets.push(PickTarget::SketchRegion {
            sketch: sketch_id.clone(),
            region: SketchRegion {
                outer,
                holes,
                ..SketchRegion::new()
            },
        });
    }
    Some(targets)
}

/// How far apart (in mm) two line endpoints may lie to count as the same
/// segment when ignoring an unselected duplicate copy of a selected curve.
const DUPLICATE_LINE_TOLERANCE: f64 = 1.0e-9;

fn line_endpoints(
    entity: &SketchEntity<Planar>,
) -> Option<(cadmpeg_ir::math::Point2, cadmpeg_ir::math::Point2)> {
    let geometry = entity.definition.solved_curve()?;
    match geometry {
        PlanarCurve::Line { start, end } => Some((start.get(), end.get())),
        _ => None,
    }
}

fn without_duplicate_lines(
    sketch_entities: &[SketchEntity<Planar>],
    selected: &BTreeSet<&str>,
) -> Option<Vec<SketchEntity<Planar>>> {
    let close = |a: cadmpeg_ir::math::Point2, b: cadmpeg_ir::math::Point2| {
        (a.u - b.u).hypot(a.v - b.v) <= DUPLICATE_LINE_TOLERANCE
    };
    let selected_lines: Vec<_> = sketch_entities
        .iter()
        .filter(|entity| {
            entity
                .id
                .as_str()
                .rsplit_once("%3A")
                .is_some_and(|(_, name)| selected.contains(name))
        })
        .filter_map(line_endpoints)
        .collect();
    if selected_lines.is_empty() {
        return None;
    }
    let mut dropped = false;
    let filtered: Vec<_> = sketch_entities
        .iter()
        .filter(|entity| {
            let is_selected = entity
                .id
                .as_str()
                .rsplit_once("%3A")
                .is_some_and(|(_, name)| selected.contains(name));
            if is_selected {
                return true;
            }
            if let Some((a, b)) = line_endpoints(entity) {
                let duplicate = selected_lines.iter().any(|&(sa, sb)| {
                    (close(a, sa) && close(b, sb)) || (close(a, sb) && close(b, sa))
                });
                if duplicate {
                    dropped = true;
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();
    dropped.then_some(filtered)
}

pub(super) fn decode_profile(
    record: &Value,
    sketch: u64,
    sketch_entities: &[SketchEntity<Planar>],
) -> Option<cadmpeg_ir::design::selection::Selection<cadmpeg_ir::design::selection::Ordered>> {
    use cadmpeg_ir::design::selection::PickTarget;
    let profiles = record.get("profiles");
    let kind = profiles.and_then(|p| p.get("type")).and_then(Value::as_str);
    let sketch_id = make::sketch_id(&sketch.to_string());
    let match_sided = |want_sides: &BTreeMap<&str, &str>,
                       want_curves: Option<&BTreeSet<&str>>,
                       face_refs: &[&cadmpeg_ir::design::regions::Face],
                       entities: &SketchEntityMap<'_>| {
        let mut matched_index = None;
        for (index, face) in face_refs.iter().enumerate() {
            if face.pinched || face.outer.iter().any(|usage| usage.doubled) {
                continue;
            }
            let mut got = BTreeMap::new();
            let mut valid = true;
            for usage in &face.outer {
                let Some((_, name)) = usage.entity.as_str().rsplit_once("%3A") else {
                    valid = false;
                    break;
                };
                let Some(entity) = entities.get(&usage.entity).copied() else {
                    valid = false;
                    break;
                };
                let geometry = entity.definition.solved_curve();
                let Some(side) = curve_side(geometry, usage.reversed) else {
                    valid = false;
                    break;
                };
                note_side(&mut got, name, side);
            }
            if !valid || got != *want_sides {
                continue;
            }
            if let Some(want_curves) = want_curves {
                let got_curves: BTreeSet<&str> = got.keys().copied().collect();
                if got_curves != *want_curves {
                    continue;
                }
            }
            if matched_index.is_some() {
                return None;
            }
            matched_index = Some(index);
        }
        matched_index
    };
    match kind {
        None | Some("all") => return operations::profile(record, sketch),
        Some("curves") => {
            let loops = profiles
                .and_then(|p| p.get("loops"))
                .and_then(Value::as_array);
            if let Some([only_loop]) = loops.map(Vec::as_slice) {
                if let Some([only_curve]) = only_loop.as_array().map(Vec::as_slice) {
                    if let Some(name) = only_curve.as_str() {
                        let entity_id = make::entity_id(&format!("{sketch}:{name}"));
                        if sketch_entities.iter().any(|e| e.id == entity_id) {
                            return make::named(vec![PickTarget::SketchEntity(entity_id)]);
                        }
                    }
                }
            }
            let sides = profiles
                .and_then(|p| p.get("sides"))
                .filter(|v| !v.is_null())
                .and_then(Value::as_array);
            let match_curves = |loop_index: usize,
                                face_refs: &[&cadmpeg_ir::design::regions::Face],
                                entities: &SketchEntityMap<'_>| {
                let loop_curves = loops?.get(loop_index)?.as_array()?;
                let mut want_curves = BTreeSet::new();
                for entry in loop_curves {
                    want_curves.insert(entry.as_str()?);
                }
                if want_curves.is_empty() {
                    return None;
                }
                if let Some(sides) = sides {
                    if sides.len() != loops?.len() {
                        return None;
                    }
                    let entries = sides.get(loop_index)?.as_array()?;
                    let mut want_sides = BTreeMap::new();
                    for entry in entries {
                        want_sides
                            .insert(entry.get("curve")?.as_str()?, entry.get("side")?.as_str()?);
                    }
                    if want_sides.is_empty() {
                        return None;
                    }
                    return match_sided(&want_sides, Some(&want_curves), face_refs, entities);
                }
                let mut matched_index = None;
                for (index, face) in face_refs.iter().enumerate() {
                    if face.pinched || face.outer.iter().any(|usage| usage.doubled) {
                        continue;
                    }
                    let mut got_curves = BTreeSet::new();
                    let mut valid = true;
                    for usage in &face.outer {
                        let Some((_, name)) = usage.entity.as_str().rsplit_once("%3A") else {
                            valid = false;
                            break;
                        };
                        got_curves.insert(name);
                    }
                    if !valid || got_curves != want_curves {
                        continue;
                    }
                    if matched_index.is_some() {
                        return None;
                    }
                    matched_index = Some(index);
                }
                matched_index
            };
            let decoded_loops = region_targets(profiles, &sketch_id, sketch_entities, match_curves)
                .or_else(|| {
                    let mut selected = BTreeSet::new();
                    for loop_val in loops? {
                        for entry in loop_val.as_array()? {
                            selected.insert(entry.as_str()?);
                        }
                    }
                    let filtered = without_duplicate_lines(sketch_entities, &selected)?;
                    region_targets(profiles, &sketch_id, &filtered, match_curves)
                });
            if let Some(targets) = decoded_loops {
                return make::named(targets);
            }
        }
        Some("sided_curves") => {
            let loops = profiles
                .and_then(|p| p.get("loops"))
                .and_then(Value::as_array);
            let decoded_loops = region_targets(
                profiles,
                &sketch_id,
                sketch_entities,
                |loop_index, face_refs, entities| {
                    let entries = loops?.get(loop_index)?.as_array()?;
                    let mut want = BTreeMap::new();
                    for entry in entries {
                        want.insert(entry.get("curve")?.as_str()?, entry.get("side")?.as_str()?);
                    }
                    if want.is_empty() {
                        return None;
                    }
                    match_sided(&want, None, face_refs, entities)
                },
            );
            if let Some(targets) = decoded_loops {
                return make::named(targets);
            }
        }
        _ => {}
    }
    operations::profile(record, sketch)
}

fn extrude(
    record: &Value,
    scope: &Scope,
    sketches: &BTreeMap<u64, SketchUse>,
    bodies: &bind::BodyNames,
    sketch_entities: &[SketchEntity<Planar>],
) -> Option<FeatureOperation> {
    let sketch = record.get("sketch")?.as_u64()?;
    if record.get("thin").is_some_and(|thin| !thin.is_null()) || !sketches.contains_key(&sketch) {
        return None;
    }
    let extent = record.get("extent")?;
    let unset = |field: &str| match extent.get(field) {
        None | Some(Value::Null | Value::Bool(false)) => true,
        Some(value) => scope.eval_json(value, Kind::Length) == Some(0.0),
    };
    if !["to2", "to_offset2", "symmetric_offset"]
        .into_iter()
        .all(unset)
    {
        return None;
    }
    let second_through_all = !unset("through_all2");
    let through_all = extent.get("through_all").and_then(Value::as_bool) == Some(true);
    let to_object = extent.get("to").is_some_and(|to| !to.is_null());
    let mut reversed = extent.get("direction").and_then(Value::as_str) == Some("negative");
    let symmetric = extent.get("direction").and_then(Value::as_str) == Some("symmetric");
    let total = extent.get("convention").and_then(Value::as_str) == Some("total_distance");
    let distance = if through_all || to_object {
        None
    } else {
        let distance = scope.eval_json(extent.get("distance")?, Kind::Length)?;
        if distance == 0.0 {
            return None;
        }
        Some(distance)
    };
    let signed_through_all = through_all
        && !to_object
        && extent
            .get("through_all_by_direction")
            .and_then(Value::as_bool)
            != Some(true);
    let signed_distance = if signed_through_all {
        match extent.get("distance") {
            Some(value) if !value.is_null() => Some(scope.eval_json(value, Kind::Length)?),
            _ => None,
        }
    } else {
        distance
    };
    if signed_distance.is_some_and(|distance| distance < 0.0) && !symmetric {
        reversed = !reversed;
    }
    let second = extent
        .get("distance2")
        .filter(|value| !value.is_null())
        .map(|value| scope.eval_json(value, Kind::Length));
    let distance_expr = extent.get("distance");
    let termination = || -> Option<Limit<Length>> {
        if through_all {
            Some(Limit::ThroughAll)
        } else if to_object {
            Some(Limit::Unread)
        } else {
            Some(Limit::Amount(linked_length(
                scope,
                distance_expr?,
                distance?.abs(),
            )?))
        }
    };
    let span = if second_through_all {
        if symmetric || second.is_some() {
            return None;
        }
        Span::between(Limit::ThroughAll, termination()?)
    } else if symmetric {
        match distance {
            Some(distance) => {
                let measure = if total {
                    SymmetricMeasure::Total
                } else {
                    SymmetricMeasure::PerSide
                };
                Span::symmetric(
                    linked_length(scope, distance_expr?, distance.abs())?,
                    measure,
                )
            }
            None => Span::between(termination()?, termination()?),
        }
    } else if let Some(second) = second {
        let second = second?;
        if second == 0.0 {
            return None;
        }
        let distance2 = extent.get("distance2")?;
        match distance {
            Some(first) => {
                let end_abs = first.abs();
                let start_abs = second.abs();
                let negative = extent.get("direction").and_then(Value::as_str) == Some("negative");
                let first = if negative { -first } else { first };
                let follows =
                    extent.get("second_follows_first").and_then(Value::as_bool) == Some(true);
                let other = if follows {
                    if first < 0.0 {
                        second
                    } else {
                        -second
                    }
                } else if negative {
                    second
                } else {
                    -second
                };
                if other < 0.0 && first > 0.0 {
                    reversed = false;
                } else if other > 0.0 && first < 0.0 {
                    reversed = true;
                } else {
                    return None;
                }
                Span::between(
                    Limit::Amount(linked_length(scope, distance2, start_abs)?),
                    Limit::Amount(linked_length(scope, distance_expr?, end_abs)?),
                )
            }
            None => Span::between(
                Limit::Amount(linked_length(scope, distance2, second.abs())?),
                termination()?,
            ),
        }
    } else {
        Span::one_side(termination()?)
    };
    let (draft, native_options) = extrude_draft(extent, scope, &span)?;
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        loops: operations::loop_nesting(record),
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        }),
        origin: Some(start(record, scope, reversed)?),
        span: Some(span),
        draft,
        native_options,
        ..Extrude::new(
            decode_profile(record, sketch, sketch_entities)?,
            make::output(record, bodies),
        )
    })))
}

fn extrude_draft(
    extent: &Value,
    scope: &Scope,
    span: &Span<Length>,
) -> Option<(Option<ExtrudeDraft>, NativeOptions)> {
    let taper = |field: &str| match extent.get(field).filter(|taper| !taper.is_null()) {
        Some(taper) => Some(Some(
            bind::signed_angle(scope, taper)?.opposite(Angle::negated),
        )),
        None => Some(None),
    };
    let mut options = NativeOptions::new();
    let mut keep = |field: &str| {
        if let Some((name, option)) =
            make::codec_name(field).zip(extent.get(field).and_then(make::option))
        {
            options.insert(name, option);
        }
    };
    let end = taper("taper")?;
    let two_sided =
        matches!(span, Span::Between { start, .. } if !matches!(**start, Limit::AtOrigin));
    let start = if two_sided {
        taper("taper2")?.or_else(|| end.clone())
    } else {
        keep("taper2");
        None
    };
    let draft = ExtrudeDraft::for_span(
        Some(span),
        end,
        start,
        false,
        Some(DraftNeutral::Origin),
        Some(HoleDraft::WithRegion),
    );
    if draft.is_some() {
        keep("corner");
    }
    Some((draft, options))
}

fn start(record: &Value, scope: &Scope, reversed: bool) -> Option<ExtrudeOrigin> {
    let extent = record.get("extent")?;
    if extent.get("from").is_some_and(|from| !from.is_null()) {
        return None;
    }
    Some(match extent.get("start_offset") {
        None | Some(Value::Null) => ExtrudeOrigin::ProfilePlane,
        Some(offset) => {
            let along_normal = bind::signed_length(scope, offset)?;
            ExtrudeOrigin::Offset(if reversed {
                along_normal.opposite(Length::negated)
            } else {
                along_normal
            })
        }
    })
}

fn revolve_axis(
    axis: &Value,
    frame: &Frame,
    body: &Value,
    points: &[Option<sketch::SketchPoint>],
) -> Option<(V3, V3)> {
    match axis.get("type")?.as_str()? {
        "sketch_axis" => match axis.get("axis")?.as_str()? {
            "x" => Some((frame.origin, frame.x)),
            "y" => Some((frame.origin, frame.y)),
            _ => None,
        },
        "world" => {
            let direction = match axis.get("axis")?.as_str()?.to_ascii_lowercase().as_str() {
                "x" => [1.0, 0.0, 0.0],
                "y" => [0.0, 1.0, 0.0],
                "z" => [0.0, 0.0, 1.0],
                _ => return None,
            };
            Some(([0.0; 3], direction))
        }
        "sketch_line" => {
            if axis.get("sketch").is_some_and(|sketch| !sketch.is_null()) {
                return None;
            }
            let name = axis.get("curve")?.as_str()?;
            let curve = body
                .get("curves")?
                .as_array()?
                .iter()
                .find(|curve| curve.get("id").and_then(Value::as_str) == Some(name))?;
            let at = |key: &str| -> Option<[f64; 2]> {
                Some(
                    points
                        .get(usize::try_from(curve.get(key)?.as_u64()?).ok()?)?
                        .as_ref()?
                        .pos,
                )
            };
            let (start, end) = (at("a")?, at("b")?);
            Some((
                frame.world(start),
                frame.direction([end[0] - start[0], end[1] - start[1]]),
            ))
        }
        "line" => Some((
            sketch::numbers3(axis.get("origin"))?,
            sketch::numbers3(axis.get("dir"))?,
        )),
        _ => None,
    }
}

fn revolve(
    record: &Value,
    scope: &Scope,
    sketches: &BTreeMap<u64, SketchUse>,
    bodies: &bind::BodyNames,
    sketch_entities: &[SketchEntity<Planar>],
    revolve_side_assumed: &mut bool,
) -> Option<FeatureOperation> {
    let sketch = record.get("sketch")?.as_u64()?;
    let SketchUse {
        frame,
        points,
        body,
        ..
    } = sketches.get(&sketch)?;
    if record.get("to").is_some_and(|to| !to.is_null()) {
        return None;
    }
    let (origin, axis) = revolve_axis(record.get("axis")?, frame, body, points)?;
    let direction = make::unit3(axis)?;
    let toward_normal = LinearForm::toward_normal(
        &make::frame_value(frame)?,
        make::point3(origin)?.get(),
        *direction.as_raw(),
    );
    let ranges = profile_ranges(record, body, points, toward_normal)?;
    let mut reversed = turns_from_normal(&ranges);
    let angle_expr = record.get("angle")?;
    let mut angle = scope.eval_json(angle_expr, Kind::Angle)?;
    let second = record.get("angle2").filter(|value| !value.is_null());
    if angle < 0.0 && second.is_none() {
        reversed = !reversed;
        angle = -angle;
    }
    let turn = |expr: &Value, angle: f64| {
        stated_turn(angle).and_then(|angle| linked_angle(scope, expr, angle))
    };
    let (span, total_turn) = if record.get("symmetric").and_then(Value::as_bool) == Some(true) {
        (
            Span::symmetric(turn(angle_expr, angle)?, SymmetricMeasure::Total),
            rounded_turn(angle),
        )
    } else if let Some(second) = second {
        let start_angle = scope.eval_json(second, Kind::Angle)?;
        let start = turn(second, start_angle)?;
        (
            Span::between(
                Limit::Amount(start),
                Limit::Amount(turn(angle_expr, angle)?),
            ),
            rounded_turn(start_angle + angle),
        )
    } else {
        (
            Span::one_side(Limit::Amount(turn(angle_expr, angle)?)),
            rounded_turn(angle),
        )
    };
    let spans_axis = ranges
        .iter()
        .flatten()
        .any(|&value| value < -PROFILE_ON_AXIS_MM)
        && ranges
            .iter()
            .flatten()
            .any(|&value| value > PROFILE_ON_AXIS_MM);
    let profile = decode_profile(record, sketch, sketch_entities)?;
    let axis = make::axis(origin, if reversed { axis.map(|c| -c) } else { axis })?;
    if spans_axis && total_turn < TAU {
        *revolve_side_assumed = true;
    }
    Some(FeatureOperation::Revolve(Box::new(Revolve {
        loops: operations::loop_nesting(record),
        axis: Some(axis),
        span: Some(span),
        ..Revolve::new(profile, make::output(record, bodies))
    })))
}

pub(crate) fn turns_from_normal(ranges: &[[f64; 2]]) -> bool {
    ranges.iter().flatten().sum::<f64>() < -PROFILE_ON_AXIS_MM
}

fn profile_ranges(
    record: &Value,
    sketch: &Value,
    points: &[Option<sketch::SketchPoint>],
    form: LinearForm,
) -> Option<Vec<[f64; 2]>> {
    let loops = record.pointer("/profiles/loops").and_then(Value::as_array);
    let chosen = loops.map(|loops| {
        loops
            .iter()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|curve| curve.get("curve").unwrap_or(curve).as_str())
            .collect::<BTreeSet<_>>()
    });
    let bounds = |curve: &Value| {
        let flag = |name: &str| curve.get(name).and_then(Value::as_bool) == Some(true);
        match &chosen {
            Some(chosen) => curve
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| chosen.contains(id)),
            None => !flag("construction") && !flag("centerline") && !flag("infinite"),
        }
    };
    let curves = sketch.get("curves")?.as_array()?;
    let ranges = curves
        .iter()
        .filter(|curve| bounds(curve))
        .filter_map(|curve| {
            let geometry = sketch::curve_geometry(curve, points);
            geometry
                .and_then(|geometry| form.range(&geometry))
                .or_else(|| {
                    let points = sketch::point_list(curve, points)?;
                    form.hull(points.into_iter().map(|[u, v]| Point2 { u, v }))
                })
        })
        .collect::<Vec<_>>();
    (!ranges.is_empty()).then_some(ranges)
}

fn placement(origin: V3, axis: V3) -> Option<FrameValue> {
    let z = make::unit3(axis)?;
    FrameValue::from_axes(
        make::point3(origin)?,
        z,
        ReferenceRule::SOLIDCRAFT_AXIS.direction(z),
    )
}

fn primitive(
    kind: &str,
    record: &Value,
    scope: &Scope,
    bodies: &bind::BodyNames,
) -> Option<FeatureOperation> {
    let length = |key: &str| {
        scope
            .eval_json(record.get(key)?, Kind::Length)
            .filter(|value| *value > 0.0)
    };
    let positive = |key: &str| bind::positive_length(scope, record.get(key)?);
    let radius = |key: &str| positive(key).map(RadialDimension::Radius);
    let full = || make::angle(TAU);
    let upright =
        |centre: &str| placement(sketch::point(record.get(centre), scope)?, [0.0, 0.0, 1.0]);
    let axial = || {
        placement(
            sketch::point(record.get("base"), scope)?,
            sketch::numbers3(record.get("axis"))?,
        )
    };
    let (shape, frame) = match kind {
        "box" => {
            let (l, w, h) = (length("length")?, length("width")?, length("height")?);
            let mut corner = sketch::point(record.get("corner"), scope)?;
            let size = if record.get("centred").and_then(Value::as_bool) == Some(true) {
                corner = [
                    corner[0] - l / 2.0,
                    corner[1] - w / 2.0,
                    corner[2] - h / 2.0,
                ];
                [make::positive(l)?, make::positive(w)?, make::positive(h)?]
            } else {
                [positive("length")?, positive("width")?, positive("height")?]
            };
            (
                PrimitiveShape::Box {
                    size: size.map(Some),
                },
                FrameValue::from_axes(
                    make::point3(corner)?,
                    UnitVector3::Z_AXIS,
                    UnitVector3::X_AXIS,
                )?,
            )
        }
        "cylinder" => (
            PrimitiveShape::Cylinder {
                radius: Some(radius("radius")?),
                height: Some(positive("height")?),
                angle: Some(full()?),
            },
            axial()?,
        ),
        "cone" => {
            let bounded = |key: &str, value: f64| {
                let literal = make::non_negative(value)?;
                Some(RadialDimension::Radius(
                    bind::signed_link(scope, record.get(key)?, Kind::Length).unwrap_or(literal),
                ))
            };
            let top = scope.eval_json(record.get("top_radius")?, Kind::Length)?;
            (
                PrimitiveShape::Cone {
                    radii: [
                        Some(bounded("radius", length("radius")?)?),
                        Some(bounded("top_radius", top)?),
                    ],
                    height: Some(positive("height")?),
                    angle: Some(full()?),
                },
                axial()?,
            )
        }
        "sphere" => (
            PrimitiveShape::Sphere {
                radius: Some(radius("radius")?),
                latitudes: Some([
                    Some(make::angle(-FRAC_PI_2)?),
                    Some(make::angle(FRAC_PI_2)?),
                ]),
                longitude: Some(full()?),
            },
            upright("center")?,
        ),
        "torus" => (
            PrimitiveShape::Torus {
                radii: [Some(radius("major")?), Some(radius("minor")?)],
                latitudes: Some([Some(make::angle(-PI)?), Some(make::angle(PI)?)]),
                longitude: Some(full()?),
            },
            upright("center")?,
        ),
        _ => return None,
    };
    Some(FeatureOperation::Primitive(Box::new(Primitive {
        placement: (!frame.is_identity()).then(|| make::frame(frame)),
        ..Primitive::new(shape, make::output(record, bodies))
    })))
}

fn parse_reserved_body_names(document: &Map<String, Value>) -> (Vec<String>, bool) {
    match document.get("reserved_body_names") {
        None | Some(Value::Null) => (Vec::new(), false),
        Some(Value::Array(items)) => {
            let mut names = Vec::with_capacity(items.len());
            let mut unread = false;
            for item in items {
                match item.as_str() {
                    Some(name) => names.push(name.to_owned()),
                    None => unread = true,
                }
            }
            (names, unread)
        }
        Some(_) => (Vec::new(), true),
    }
}

fn is_identity_transform(value: &Value) -> bool {
    let Some(rows) = value.as_array() else {
        return false;
    };
    if rows.len() != 4 {
        return false;
    }
    for (r, row) in rows.iter().enumerate() {
        let Some(cols) = row.as_array() else {
            return false;
        };
        if cols.len() != 4 {
            return false;
        }
        for (c, cell) in cols.iter().enumerate() {
            let Some(number) = cell.as_f64() else {
                return false;
            };
            let expected = if r == c { 1.0 } else { 0.0 };
            if number != expected {
                return false;
            }
        }
    }
    true
}

fn native(
    kind: &str,
    native_options: NativeOptions,
    geometry: Option<NativeGeometry>,
) -> Result<FeatureOperation, CodecError> {
    Ok(FeatureOperation::Native {
        kind: make::codec_name(kind)
            .or_else(|| make::codec_name("unknown"))
            .ok_or_else(|| malformed("a feature type has no name"))?,
        marker: None,
        geometry,
        native_options,
        source_settings: NativeOptions::new(),
    })
}
