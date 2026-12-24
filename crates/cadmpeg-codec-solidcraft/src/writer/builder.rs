// SPDX-License-Identifier: Apache-2.0
//! Source-less generation: a `solidcraft/87` design written from the neutral
//! model alone.
//!
//! The builder writes design parameters, supported planar sketches, extrudes,
//! and primitive features in timeline order. A model without history uses a
//! STEP import. A stored base feature writes a STEP import of the bodies it
//! held before later features changed them. `SolidCraft` evaluates the history
//! on open and rebuilds the cache. Feature dimensions preserve parameter bindings.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::io::{Cursor, Write};
use std::rc::Rc;

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption, DesignArenaDispositions,
    EncodeInput, ExportBody, NativeDispositions, ProcessArenaDispositions, WritePath,
};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::{DependencyEdgeKind, DependencyNode, DesignDependencies};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, TimelineMarker};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::body::Retention;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::ops::shared::{RadialDimension, ToolDisposition};
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::export::{
    CensusBasis, EntityCensus, FeatureLowering, FreezeBoundary, LoweringOutcome, LoweringReport,
};
use serde_json::{Map, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipWriter};

use super::assembly::{strings, AssemblyPlan};
use super::lower::{LoweredDesign, LoweredFeature, PartialSets};
use crate::dialect::CURRENT_FORMAT;
use crate::loss::SolidcraftLossCode;
use crate::package::{CONTAINER_FORMAT, DOCUMENT_MEMBER, MARKER_MEMBER};

/// How far a partial primitive's bound may be from the full range and still
/// count as the full one.
const FULL_RANGE_ROUNDING: f64 = 1.0e-9;
/// The name a design takes when the model records none.
const DEFAULT_NAME: &str = "Design";

/// The encoding of a generated design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    /// A version 1 container.
    Container,
    /// A plain JSON document.
    Json,
}

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

fn operation_kind(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Native { kind, .. } => format!("Native:{}", kind.as_str()),
        FeatureOperation::Unresolved { family, .. } => format!("Unresolved:{family:?}"),
        other => format!("{other:?}")
            .split(['(', '{', ' '])
            .next()
            .unwrap_or("Feature")
            .to_owned(),
    }
}

fn record_modifier_targets(
    lineage: &mut super::lower::Lineage,
    feature: &cadmpeg_ir::design::ids::FeatureId,
    record: &Value,
) -> Result<(), CodecError> {
    if record.get("operation").and_then(Value::as_str) == Some("new_body") {
        return Ok(());
    }
    let names = explicit_body_names(record);
    if names.is_empty() {
        // The JSON does not constrain a body. Recording the sole active body
        // would make a later pattern of this feature seal only that body,
        // while SolidCraft applies the copy to every overlapping body.
        return lineage.refuse_untargeted();
    }
    for body in &names {
        lineage.require_body(body)?;
    }
    lineage.feature_targets.insert(feature.clone(), names);
    Ok(())
}

fn explicit_body_names(record: &Value) -> Vec<String> {
    let listed = |key: &str| -> Option<Vec<String>> {
        let names: Vec<String> = record
            .get(key)
            .and_then(Value::as_array)?
            .iter()
            .filter_map(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        (!names.is_empty()).then_some(names)
    };
    if let Some(names) = listed("targets").or_else(|| listed("participants")) {
        return names;
    }
    record
        .get("body")
        .or_else(|| record.get("target"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(|name| vec![name.to_owned()])
        .unwrap_or_default()
}

fn name_refusal(error: CodecError, name: &str) -> CodecError {
    match error {
        CodecError::NotImplemented(reason) => refuse(format!("{name}: {reason}")),
        error => error,
    }
}

fn near(value: f64, target: f64) -> bool {
    (value - target).abs() <= FULL_RANGE_ROUNDING
}

fn point(values: [f64; 3]) -> Value {
    json!([values[0], values[1], values[2]])
}

fn radius_expression<T: Copy>(
    dimension: Option<&RadialDimension<T>>,
    names: &super::expr::Names,
    literal: impl Fn(T) -> f64,
) -> Result<String, CodecError> {
    match dimension {
        Some(RadialDimension::Radius(value)) => {
            super::expr::dimension(Some(value), names, literal, " mm")
        }
        Some(RadialDimension::Diameter(value)) => Ok(format!(
            "({}) / 2",
            super::expr::dimension(Some(value), names, literal, " mm")?
        )),
        None => Err(refuse("a primitive has no radius")),
    }
}

/// The `SolidCraft` boolean of a primitive. A record names no targets.
fn operation(primitive: &Primitive, label: &str) -> Result<&'static str, CodecError> {
    let unstated = Targets::unread(Anchor::Input);
    let unnamed =
        |targets: &Option<Targets>| targets.as_ref().is_none_or(|targets| *targets == unstated);
    Ok(match &primitive.output.boolean {
        Some(Boolean::NewBody) => "new_body",
        Some(Boolean::Apply { op, targets }) if unnamed(targets) => match op {
            BooleanOp::Join => "join",
            BooleanOp::Cut => "cut",
            BooleanOp::Intersect => "intersect",
            _ => {
                return Err(refuse(format!(
                    "{label} has a primitive operation which has no serializer"
                )))
            }
        },
        _ => {
            return Err(refuse(format!(
                "{label} has a primitive operation which has no serializer"
            )))
        }
    })
}

/// The `SolidCraft` feature record of one neutral feature.
fn feature(
    names: &super::expr::Names,
    neutral: &Feature,
    id: u64,
    index: usize,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let name = neutral.name.as_deref();
    let label = name.map_or_else(|| format!("feature {index}"), str::to_owned);
    let FeatureOperation::Primitive(primitive) = &neutral.definition.operation else {
        return Err(refuse(format!("{label} has no serializer")));
    };
    // An absent placement is the model frame.
    let (origin, [x, y, z]) = match &primitive.placement {
        None => (
            [0.0; 3],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ),
        Some(placement) => {
            let frame = placement
                .resolved
                .as_ref()
                .ok_or_else(|| refuse(format!("{label} has an unresolved placement")))?;
            let origin = frame.origin.get();
            (
                [origin.x, origin.y, origin.z],
                [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| {
                    let axis = cadmpeg_ir::math::Vector3::from(axis);
                    [axis.x, axis.y, axis.z]
                }),
            )
        }
    };
    let upright = near(z[0], 0.0) && near(z[1], 0.0) && near(z[2], 1.0);
    let square = upright && near(x[0], 1.0) && near(y[1], 1.0);
    let kind = match &primitive.shape {
        PrimitiveShape::Box { .. } => "box",
        PrimitiveShape::Cylinder { .. } => "cylinder",
        PrimitiveShape::Cone { .. } => "cone",
        PrimitiveShape::Sphere { .. } => "sphere",
        PrimitiveShape::Torus { .. } => "torus",
        _ => {
            return Err(refuse(format!(
                "{label} is a primitive which has no serializer"
            )))
        }
    };
    let mut fields = Map::from_iter([
        ("id".to_owned(), json!(id)),
        (
            "name".to_owned(),
            json!(name.map_or_else(|| format!("{kind}{id}"), str::to_owned)),
        ),
        ("suppressed".to_owned(), json!(suppressed)),
        ("type".to_owned(), json!(kind)),
        ("operation".to_owned(), json!(operation(primitive, &label)?)),
    ]);
    let full = |value: Option<&Dimension<cadmpeg_ir::scalar::Angle>>, target: f64| match value {
        Some(Dimension::Literal(value)) => Ok(near(value.get(), target)),
        _ => Err(refuse(
            "a primitive has an unresolved or parameterized angular range",
        )),
    };
    let partial = || {
        refuse(format!(
            "{label} is a partial {kind}, which has no serializer"
        ))
    };
    let tilted = || {
        refuse(format!(
            "{label} is a tilted {kind}, which has no serializer"
        ))
    };
    match &primitive.shape {
        PrimitiveShape::Box { size } => {
            if !square {
                return Err(refuse(format!(
                    "{label} is a rotated box, which has no serializer"
                )));
            }
            fields.insert("corner".into(), point(origin));
            for (key, side) in ["length", "width", "height"].iter().zip(size) {
                let side = super::expr::dimension(
                    side.as_ref(),
                    names,
                    cadmpeg_ir::scalar::PositiveLength::get,
                    " mm",
                )?;
                fields.insert((*key).into(), Value::String(side));
            }
        }
        PrimitiveShape::Cylinder {
            radius: r,
            height,
            angle,
        } => {
            if !full(angle.as_ref(), TAU)? {
                return Err(partial());
            }
            fields.insert("base".into(), point(origin));
            fields.insert("axis".into(), point(z));
            let height = super::expr::dimension(
                height.as_ref(),
                names,
                cadmpeg_ir::scalar::PositiveLength::get,
                " mm",
            )?;
            fields.insert("height".into(), Value::String(height));
            let r = radius_expression(r.as_ref(), names, cadmpeg_ir::scalar::PositiveLength::get)?;
            fields.insert("radius".into(), Value::String(r));
        }
        PrimitiveShape::Cone {
            radii,
            height,
            angle,
        } => {
            if !full(angle.as_ref(), TAU)? {
                return Err(partial());
            }
            fields.insert("base".into(), point(origin));
            fields.insert("axis".into(), point(z));
            let height = super::expr::dimension(
                height.as_ref(),
                names,
                cadmpeg_ir::scalar::PositiveLength::get,
                " mm",
            )?;
            fields.insert("height".into(), Value::String(height));
            for (key, r) in ["radius", "top_radius"].iter().zip(radii) {
                let r = radius_expression(
                    r.as_ref(),
                    names,
                    cadmpeg_ir::scalar::NonNegativeLength::get,
                )?;
                fields.insert((*key).into(), Value::String(r));
            }
        }
        PrimitiveShape::Sphere {
            radius: r,
            latitudes,
            longitude,
        } => {
            let [low, high] = latitudes.as_ref().ok_or_else(partial)?;
            if !(full(low.as_ref(), -FRAC_PI_2)?
                && full(high.as_ref(), FRAC_PI_2)?
                && full(longitude.as_ref(), TAU)?)
            {
                return Err(partial());
            }
            if !upright {
                return Err(tilted());
            }
            fields.insert("center".into(), point(origin));
            let r = radius_expression(r.as_ref(), names, cadmpeg_ir::scalar::PositiveLength::get)?;
            fields.insert("radius".into(), Value::String(r));
        }
        PrimitiveShape::Torus {
            radii,
            latitudes,
            longitude,
        } => {
            let [low, high] = latitudes.as_ref().ok_or_else(partial)?;
            if !(full(low.as_ref(), -PI)?
                && full(high.as_ref(), PI)?
                && full(longitude.as_ref(), TAU)?)
            {
                return Err(partial());
            }
            if !upright {
                return Err(tilted());
            }
            fields.insert("center".into(), point(origin));
            for (key, r) in ["major", "minor"].iter().zip(radii) {
                let r =
                    radius_expression(r.as_ref(), names, cadmpeg_ir::scalar::PositiveLength::get)?;
                fields.insert((*key).into(), Value::String(r));
            }
        }
        _ => {}
    }
    Ok(Value::Object(fields))
}

fn is_omitted_timeline_marker(
    ir: &CadIr,
    item: &LoweredFeature,
    parameters: &super::expr::Names,
    assembly: &AssemblyPlan,
    has_joints: bool,
) -> Result<bool, CodecError> {
    let represented = match &item.feature.definition.operation {
        FeatureOperation::Spreadsheet(id) => {
            let sheet = ir
                .design
                .spreadsheets
                .iter()
                .find(|sheet| &sheet.id == id)
                .ok_or_else(|| refuse(format!("spreadsheet {id} is missing")))?;
            let owner = Some(ParameterOwner::Feature(item.feature.id.clone()));
            let owned: BTreeSet<_> = ir
                .design
                .parameters
                .iter()
                .filter(|parameter| parameter.owner == owner)
                .map(|parameter| &parameter.id)
                .collect();
            for cell in sheet.cells() {
                if !owned.contains(&cell.parameter) || !parameters.contains_key(&cell.parameter) {
                    return Err(refuse(format!(
                        "spreadsheet {id} cell {} has no writable parameter {}",
                        cell.address, cell.parameter
                    )));
                }
            }
            true
        }
        FeatureOperation::Place(place) => {
            place.placement.is_none()
                && place.scale.is_none()
                && place.base.is_none()
                && place.packaged.is_none()
                && place.constraints.is_empty()
                && place.native_options.is_empty()
                && assembly.occurrences.contains_key(&place.occurrence)
        }
        FeatureOperation::Native {
            marker: Some(marker),
            native_options,
            ..
        } => {
            let present = match marker {
                TimelineMarker::ReferenceImage
                | TimelineMarker::Weldment
                | TimelineMarker::BodyExport => return Ok(true),
                TimelineMarker::ComponentCreation => {
                    !assembly.component_records.is_empty()
                        || !assembly.omitted_components.is_empty()
                }
                TimelineMarker::Grounding => {
                    assembly.has_grounded_occurrence || grounds_omitted_occurrence(ir, assembly)
                }
                TimelineMarker::PositionCapture => {
                    (!assembly.occurrences.is_empty() || assembly.has_omissions())
                        && !has_joints
                        && ir
                            .design
                            .scopes
                            .iter()
                            .flat_map(|scope| &scope.current)
                            .all(|state| state.poses.is_empty())
                }
            };
            present && native_options.is_empty()
        }
        _ => return Ok(false),
    };
    if !represented
        || item.suppressed
        || item.rolled_back
        || item.feature.placement.is_some()
        || item.feature.driven_by.is_some()
        || item.feature.unstated.is_some()
        || item.feature.definition.assembly.is_some()
    {
        return Err(refuse(format!(
            "feature {} ({}) has unsupported timeline state",
            item.feature.id,
            operation_kind(&item.feature.definition.operation)
        )));
    }
    Ok(true)
}

fn grounds_omitted_occurrence(ir: &CadIr, assembly: &AssemblyPlan) -> bool {
    ir.design
        .scopes
        .iter()
        .flat_map(|scope| &scope.occurrences)
        .any(|(id, state)| {
            state.grounded == Some(true) && assembly.omitted_occurrences.contains(id)
        })
}

/// The features that belong to an omitted component, or that place or connect
/// an omitted occurrence.
fn omit_suppressed_features(
    assembly: &AssemblyPlan,
    lowered: &mut LoweredDesign,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let mut omitted = BTreeSet::new();
    for item in &lowered.features {
        let feature = &item.feature;
        let id = &feature.id;
        let owned = feature
            .component
            .as_ref()
            .is_some_and(|component| assembly.omitted_components.contains(component));
        if !owned {
            let Some(occurrence) = assembly.omitted_operand(feature)? else {
                continue;
            };
            let kind = operation_kind(&feature.definition.operation);
            lowered.lineage.losses.borrow_mut().push(
                SolidcraftLossCode::WriterSuppressedOccurrenceFeatureOmitted.note(format!(
                    "The writer leaves out feature {id} ({kind}). It uses the omitted occurrence {occurrence}."
                )),
            );
        }
        lowered.lineage.features.remove(id);
        lowered.lineage.unavailable_features.insert(id.clone());
        omitted.insert(id.clone());
    }
    Ok(omitted)
}

fn makes_no_body(operation: &FeatureOperation) -> bool {
    operation.cannot_change_state()
        || operation.places_occurrences()
        || matches!(
            operation,
            FeatureOperation::Native {
                marker: Some(_),
                ..
            }
        )
}

/// Whether `item` makes or changes a body at its place in the timeline.
fn changes_bodies(item: &LoweredFeature) -> bool {
    !item.suppressed && !item.rolled_back && !makes_no_body(&item.feature.definition.operation)
}

/// The features and bodies that picks can name.
struct OmittedBodies<'a> {
    omitted: BTreeSet<&'a str>,
    written: BTreeSet<&'a str>,
}

impl<'a> OmittedBodies<'a> {
    fn new(ir: &'a CadIr, assembly: &AssemblyPlan, features: &BTreeSet<FeatureId>) -> Self {
        let mut omitted = BTreeSet::new();
        let mut written = BTreeSet::new();
        for feature in &ir.design.features {
            if makes_no_body(&feature.definition.operation) {
                continue;
            }
            if features.contains(&feature.id) {
                omitted.insert(feature.id.as_str());
            } else {
                written.insert(feature.id.as_str());
            }
        }
        for product in &ir.model.product_definitions {
            let names = product.bodies.iter().map(BodyId::as_str);
            if assembly.writes(product) {
                written.extend(names);
            } else {
                omitted.extend(names);
            }
        }
        Self { omitted, written }
    }

    /// Whether the selection is read and each of its picks names an omitted
    /// body, or a feature that makes one, and nothing that the document holds.
    fn hold<O: MemberOrder>(&self, selection: &Selection<O>) -> Result<bool, CodecError> {
        let Picks::Named(picks) = &selection.picks else {
            return Ok(false);
        };
        for pick in picks.as_slice() {
            let target =
                (!matches!(pick.target, PickTarget::Native { .. })).then_some(&pick.target);
            let operand = cadmpeg_core::serde_erase::json::to_value((target, &pick.resolved))
                .map_err(|error| refuse(error.to_string()))?;
            let mut named = BTreeSet::new();
            strings(&operand, &mut named);
            if named.is_disjoint(&self.omitted) || !named.is_disjoint(&self.written) {
                return Ok(false);
            }
        }
        Ok(!picks.as_slice().is_empty())
    }

    fn hold_targets(&self, targets: Option<&Targets>) -> Result<bool, CodecError> {
        match targets {
            Some(Targets::Selected(selection)) => self.hold(selection),
            Some(Targets::All) | None => Ok(false),
        }
    }

    fn hold_boolean(&self, boolean: Option<&Boolean>) -> Result<bool, CodecError> {
        match boolean {
            Some(Boolean::NewBody) => Ok(true),
            Some(Boolean::Apply { targets, .. }) => self.hold_targets(targets.as_ref()),
            None => Ok(false),
        }
    }

    /// Whether every body that `operation` changes is an omitted one. An
    /// operation without a known target operand can change any body.
    fn confine(&self, operation: &FeatureOperation) -> Result<bool, CodecError> {
        let kept_tools =
            |after: Option<&ToolDisposition>| matches!(after, Some(ToolDisposition::Kept));
        match operation {
            FeatureOperation::Stored { .. } => Ok(true),
            FeatureOperation::Extrude(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::Revolve(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::Sweep(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::HelicalSweep(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::Primitive(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::Loft(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::ImplicitSweep(op) => self.hold_boolean(op.output.boolean.as_ref()),
            FeatureOperation::Rib(op) => self.hold_boolean(op.boolean.as_ref()),
            FeatureOperation::Thicken(op) => self.hold_boolean(op.boolean.as_ref()),
            FeatureOperation::BoundaryFill(op) => Ok(self.hold_boolean(op.boolean.as_ref())?
                && (kept_tools(op.tools_after.as_ref()) || self.hold(&op.tools)?)),
            FeatureOperation::Hole(op) if op.series.is_empty() => {
                self.hold_targets(op.targets.as_ref())
            }
            FeatureOperation::Emboss(op) => self.hold_targets(op.targets.as_ref()),
            FeatureOperation::Combine(op) => {
                let Some(target) = &op.target else {
                    return Ok(false);
                };
                Ok(self.hold(target)?
                    && (kept_tools(op.tools_after.as_ref()) || self.hold(&op.tools)?))
            }
            FeatureOperation::TransformBodies(op) => self.hold(&op.bodies),
            FeatureOperation::DeleteBodies(op) => Ok(matches!(
                op.retain,
                Some(Retention::DeleteSelected)
            ) && self.hold(&op.bodies)?),
            FeatureOperation::Fillet(op) => {
                for set in &op.sets {
                    let FilletSet::Edges { edges, .. } = set else {
                        return Ok(false);
                    };
                    if !self.hold(edges)? {
                        return Ok(false);
                    }
                }
                Ok(!op.sets.is_empty())
            }
            FeatureOperation::Chamfer(op) => {
                for set in &op.sets {
                    if !self.hold(&set.edges)? {
                        return Ok(false);
                    }
                }
                Ok(!op.sets.is_empty())
            }
            FeatureOperation::Shell(op) => self.hold(op.bodies.as_ref().unwrap_or(&op.removed)),
            _ => Ok(false),
        }
    }
}

fn omit_marker(
    item: &LoweredFeature,
    lineage: &mut super::lower::Lineage,
    assembly: &AssemblyPlan,
) {
    let id = &item.feature.id;
    lineage.features.remove(id);
    lineage.unavailable_features.insert(id.clone());
    let loss = match &item.feature.definition.operation {
        FeatureOperation::Spreadsheet(sheet) => SolidcraftLossCode::WriterSpreadsheetLayoutOmitted
            .note(format!(
                "The writer keeps the cells of spreadsheet {sheet} as parameters and omits the layout of feature {id}."
            )),
        FeatureOperation::Native { kind, marker: Some(marker), .. } => match marker {
            TimelineMarker::ReferenceImage => SolidcraftLossCode::WriterPresentationFeatureOmitted.note(format!(
                "The writer omits feature {id}. The operation {kind} is a reference image."
            )),
            TimelineMarker::PositionCapture if assembly.occurrences.is_empty() => SolidcraftLossCode::WriterPositionHistoryBaked.note(format!(
                "The writer omits feature {id} ({kind}). Every occurrence is left out."
            )),
            TimelineMarker::PositionCapture => SolidcraftLossCode::WriterPositionHistoryBaked.note(format!(
                "The writer omits feature {id} ({kind}). It keeps the final occurrence transforms and discards the position history."
            )),
            TimelineMarker::ComponentCreation if assembly.component_records.is_empty() => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). Every component is left out."
            )),
            TimelineMarker::Grounding if !assembly.has_grounded_occurrence => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). Every grounded occurrence is left out."
            )),
            TimelineMarker::ComponentCreation | TimelineMarker::Grounding => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The assembly records replace feature {id} ({kind})."
            )),
            TimelineMarker::Weldment => SolidcraftLossCode::WriterProductMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). It marks a weldment, and the target groups no bodies into cut lists."
            )),
            TimelineMarker::BodyExport => SolidcraftLossCode::WriterProductMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). It writes bodies to files of their own and changes none of them."
            )),
        },
        _ => return,
    };
    lineage.losses.borrow_mut().push(loss);
}

/// What suppressed occurrences leave out of the document.
#[derive(Default)]
struct Omissions {
    occurrences: bool,
    components: bool,
    sketches: BTreeSet<cadmpeg_ir::design::ids::SketchId>,
}

struct BuiltDocument {
    document: Value,
    blob: Vec<super::import::Blob>,
    frozen_imports: usize,
    stored_imports: usize,
    feature_outcomes: Option<String>,
    sketches: std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    omissions: Omissions,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    lowering: LoweringReport,
}

struct SerializedFeatures {
    records: Vec<Value>,
    sources: Vec<FeatureId>,
    blobs: Vec<super::import::Blob>,
    stored_imports: usize,
}

/// One freeze the writer committed, in timeline order of `frozen`.
struct FreezeCut {
    targets: Vec<NonBlankString>,
    trigger: FeatureId,
    frozen: Vec<FeatureId>,
}

#[cfg(test)]
type GeneratedDocument = (
    Value,
    Vec<super::import::Blob>,
    bool,
    std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
);

struct FeatureWrite<'a> {
    start: usize,
    omitted: BTreeSet<FeatureId>,
    /// The members of `omitted` that suppressed occurrences leave out.
    suppressed: BTreeSet<FeatureId>,
    independent: Option<IndependentResults<'a>>,
    failed_at: &'a std::cell::Cell<usize>,
    encoding: Encoding,
    exporter: Option<crate::StepExporter>,
}

impl FeatureWrite<'_> {
    fn independent_result(&self, item: &LoweredFeature) -> Option<&IndependentResult<'_>> {
        self.independent.as_ref()?.get(&item.feature.id)
    }

    fn freezes_independent(&self, item: &LoweredFeature) -> bool {
        !self.omitted.contains(&item.feature.id)
            && self
                .independent_result(item)
                .is_some_and(|result| result.import.is_some())
    }

    /// The omitted features that can change a body that the document holds.
    fn unconfined(
        &self,
        ir: &CadIr,
        assembly: &AssemblyPlan,
        features: &[LoweredFeature],
    ) -> Result<BTreeSet<FeatureId>, CodecError> {
        let mut found = BTreeSet::new();
        if self.suppressed.is_empty()
            || self.independent.is_some()
            || (!ir.geometry.bodies.is_empty() && !assembly.holds_bodies(ir))
            || !features.iter().any(|item| self.emits_record(item))
        {
            return Ok(found);
        }
        let bodies = OmittedBodies::new(ir, assembly, &self.suppressed);
        for item in features {
            if self.suppressed.contains(&item.feature.id)
                && changes_bodies(item)
                && !bodies.confine(&item.feature.definition.operation)?
            {
                found.insert(item.feature.id.clone());
            }
        }
        Ok(found)
    }

    fn emits_record(&self, item: &LoweredFeature) -> bool {
        !self.omitted.contains(&item.feature.id)
            && !matches!(
                item.feature.definition.operation,
                FeatureOperation::Joint(_)
            )
    }
}

fn effective_numbers(ir: &CadIr) -> Result<BTreeMap<ParameterId, f64>, CodecError> {
    let mut values = BTreeMap::new();
    for scope in &ir.design.scopes {
        let configured = ir
            .configured_parameters(&scope.definition, scope.active_configuration.as_ref())
            .map_err(|error| refuse(error.to_string()))?;
        for (id, parameter) in configured {
            if let Some(ParameterValue::Number(number)) = parameter.value {
                values.insert(id, number.get());
            }
        }
    }
    Ok(values)
}

fn serialize_features(
    ir: &CadIr,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_>,
    assembly: &AssemblyPlan,
    body_components: &mut BTreeMap<String, u64>,
) -> Result<SerializedFeatures, CodecError> {
    let unconfined = write.unconfined(ir, assembly, &lowered.features)?;
    let suppressed_ids: BTreeMap<_, _> = write
        .suppressed
        .iter()
        .map(|id| (id.as_str(), id))
        .collect();
    let sketches = super::sketch::SketchSource::new(ir);
    let total_features = lowered.features.len();
    let numbers = if lowered.features.iter().skip(write.start).any(|item| {
        matches!(&item.feature.definition.operation, FeatureOperation::Primitive(p) if matches!(p.shape, PrimitiveShape::Box { .. }))
    }) {
        effective_numbers(ir)?
    } else {
        BTreeMap::new()
    };
    let mut blobs = Vec::new();
    let mut stored_imports = 0usize;
    let mut sources = Vec::new();
    let records = lowered
        .features
        .iter()
        .enumerate()
        .skip(write.start)
        .filter_map(|(index, item)| {
            if unconfined.contains(&item.feature.id) {
                write.failed_at.set(index);
                return Some(Err(refuse(
                    "a feature of an omitted component can change a body of another component",
                )));
            }
            if write.suppressed.contains(&item.feature.id) && changes_bodies(item) {
                lowered.lineage.omits_bodies = true;
            }
            if !write.emits_record(item) {
                return None;
            }
            let source = item.feature.id.clone();
            let before = lowered.lineage.body_counter;
            let result = (|| -> Result<Value, CodecError> {
            write.failed_at.set(index);
            if !suppressed_ids.is_empty() {
                let links = cadmpeg_core::serde_erase::json::to_value((
                    &item.feature.placement,
                    &item.feature.driven_by,
                ))
                .map_err(|error| refuse(error.to_string()))?;
                check_marker_picks(&links, &suppressed_ids, &lowered.lineage)?;
            }
            if let FeatureOperation::Sketch(sketch) = &item.feature.definition.operation {
                let name = item.feature.name.as_deref().unwrap_or("Sketch");
                let (record, entities) = super::sketch::record(
                    &sketches,
                    sketch,
                    item.id,
                    name,
                    item.suppressed,
                    item.feature.component.as_ref().and_then(|id| assembly.components.get(id)).is_some_and(|&id| id != 0),
                    &lowered.lineage,
                )?;
                let sketch_data = ir
                    .design
                    .sketches
                    .iter()
                    .find(|s| s.id == *sketch)
                    .ok_or_else(|| refuse("sketch missing"))?;
                if let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) =
                    &sketch_data.plane
                {
                    if let Some(frame) = super::sketch::sketch_plane_frame(plane) {
                        lowered.lineage.sketch_frames.insert(sketch.clone(), frame);
                    }
                }
                lowered.lineage.sketches.insert(sketch.clone(), entities);
                return Ok(record);
            }
            if let FeatureOperation::Datum(datum) = &item.feature.definition.operation {
                let cadmpeg_ir::design::ops::datum::DatumElement::Plane(plane) = &datum.element else {
                    return Err(refuse("unsupported datum"));
                };
                let non_root_component = item
                    .feature
                    .component
                    .as_ref()
                    .and_then(|id| assembly.components.get(id))
                    .is_some_and(|&id| id != 0);
                let lowered_plane = super::planes::construction_plane_ref(
                    ir,
                    plane,
                    &lowered.lineage,
                    super::planes::PlaneOwnership {
                        non_root_component,
                        body_components,
                    },
                )?;
                lowered.lineage.datum_planes.insert(item.feature.id.clone(), item.id);
                lowered.lineage.datum_plane_frames.insert(
                    item.feature.id.clone(),
                    lowered_plane.frame,
                );
                return Ok(json!({
                    "id": item.id,
                    "name": item.feature.name.as_deref().unwrap_or("Plane"),
                    "suppressed": item.suppressed,
                    "type": "construction_plane",
                    "plane": lowered_plane.plane
                }));
            }
            let independent = write.independent_result(item);
            let empty_options = BTreeMap::new();
            let stored = match &item.feature.definition.operation {
                FeatureOperation::Stored { bodies, tessellations, native_options, .. } => Some((
                    bodies.as_deref().unwrap_or(&[]),
                    tessellations.as_slice(),
                    native_options,
                    item.feature.name.as_deref().unwrap_or("Import"),
                )),
                _ => independent.and_then(|result| Some((
                    std::slice::from_ref(result.body),
                    &[][..],
                    &empty_options,
                    result.import.as_deref()?,
                ))),
            };
            if let Some((bodies, tessellations, native_options, name)) = stored {
                if lowered.lineage.body_counter_unavailable {
                    return Err(refuse(
                        "SolidCraft body counter is unavailable after a pattern that allocates bodies",
                    ));
                }
                let imported = super::stored::import(&super::stored::StoredRequest {
                    ir,
                    scope: if independent.is_some() { item.feature.component.as_ref() } else { lowered.scope.as_ref() },
                    configuration: lowered.configuration.as_ref(),
                    feature_id: &item.feature.id,
                    name,
                    suppressed: item.suppressed,
                    id: item.id,
                    bodies,
                    tessellations,
                    native_options,
                    has_later_features: index + 1 < total_features,
                    body_counter: lowered.lineage.body_counter,
                    encoding: write.encoding,
                    step_exporter: write.exporter,
                })?;
                for (body, name) in imported.bodies.iter().zip(&imported.names) {
                    lowered
                        .lineage
                        .body_ids
                        .insert(body.clone(), name.clone());
                }
                if !item.suppressed {
                    lowered
                        .lineage
                        .active_bodies
                        .extend(imported.names.iter().cloned());
                    if let [name] = imported.names.as_slice() {
                        lowered
                            .lineage
                            .feature_bodies
                            .insert(item.feature.id.clone(), name.clone());
                    }
                }
                lowered.lineage.body_counter +=
                    cadmpeg_core::decode::u64_from_index(imported.names.len());
                if let Some(blob) = imported.blob {
                    blobs.push(blob);
                }
                if !item.suppressed && !item.rolled_back && !write.freezes_independent(item) {
                    stored_imports += 1;
                }
                return Ok(imported.record);
            }
            if let FeatureOperation::Split(split) = &item.feature.definition.operation {
                let non_root_component = item
                    .feature
                    .component
                    .as_ref()
                    .and_then(|id| assembly.components.get(id))
                    .is_some_and(|&id| id != 0);
                let record = super::split::record(
                    ir,
                    &mut lowered.lineage,
                    split,
                    item,
                    super::planes::PlaneOwnership {
                        non_root_component,
                        body_components,
                    },
                )?;
                if !item.suppressed {
                    record_modifier_targets(&mut lowered.lineage, &item.feature.id, &record)?;
                }
                return Ok(record);
            }
            if let FeatureOperation::Combine(combine) = &item.feature.definition.operation {
                let target = combine.target.as_ref().ok_or_else(|| refuse("combine target missing"))?;
                let Picks::Named(targets) = &target.picks else { return Err(refuse("combine target unsupported")); };
                let [target] = targets.as_slice() else { return Err(refuse("combine requires one target")); };
                let target = super::extrude::resolve_body(&lowered.lineage, target, true)?.cloned().ok_or_else(|| refuse("combine target unresolved"))?;
                let Picks::Named(tools) = &combine.tools.picks else { return Err(refuse("combine tools unsupported")); };
                let tools = tools.as_slice().iter().map(|pick| super::extrude::resolve_body(&lowered.lineage, pick, false)?.cloned().ok_or_else(|| refuse("combine tool unresolved"))).collect::<Result<Vec<_>, _>>()?;
                if tools.is_empty() || combine.new_component.is_some() || !combine.native_options.is_empty() { return Err(refuse("combine options unsupported")); }
                let operation = match combine.op { Some(BooleanOp::Join) => "join", Some(BooleanOp::Cut) => "cut", Some(BooleanOp::Intersect) => "intersect", _ => return Err(refuse("combine operation unsupported")) };
                let keep_tools = match combine.tools_after { Some(ToolDisposition::Kept) => true, Some(ToolDisposition::Consumed) => false, _ => return Err(refuse("combine tool disposition unsupported")) };
                if !keep_tools && !item.suppressed { lowered.lineage.active_bodies.retain(|body| !tools.contains(body)); }
                if !item.suppressed { lowered.lineage.feature_bodies.insert(item.feature.id.clone(), target.clone()); }
                let record = json!({"id":item.id,"name":item.feature.name.as_deref().unwrap_or("Combine"),"suppressed":item.suppressed,"type":"combine","target":target,"tools":tools,"operation":operation,"keep_tools":keep_tools});
                if !item.suppressed {
                    record_modifier_targets(&mut lowered.lineage, &item.feature.id, &record)?;
                }
                return Ok(record);
            }
            if let FeatureOperation::DeleteBodies(delete) = &item.feature.definition.operation {
                return super::body_ops::remove(&mut lowered.lineage, delete, item.id, item.feature.name.as_deref().unwrap_or("Remove"), item.suppressed);
            }
            if let FeatureOperation::Pattern(pattern) = &item.feature.definition.operation {
                let feature = item.feature.id.clone();
                return super::body_ops::pattern(ir, &mut lowered.lineage, pattern, item.id, &feature, item.feature.name.as_deref().unwrap_or("Pattern"), item.suppressed);
            }
            if let FeatureOperation::TransformBodies(transform) = &item.feature.definition.operation {
                if matches!(transform.transformation.steps.as_slice(), [cadmpeg_ir::design::ops::body::TransformStep::Scale { .. }]) {
                    return super::body_ops::scale(&lowered.lineage, transform, item.id, item.feature.name.as_deref().unwrap_or("Scale"), item.suppressed);
                }
                let feature = item.feature.id.clone();
                return super::body_ops::motion(&mut lowered.lineage, transform, item.id, &feature, item.feature.name.as_deref().unwrap_or("Move"), item.suppressed);
            }
            let record = if let FeatureOperation::Extrude(extrude) =
                &item.feature.definition.operation
            {
                super::extrude::record(
                    ir,
                    &lowered.lineage,
                    &item.feature,
                    lowered.configuration.as_ref(),
                    extrude,
                    item.id,
                    item.suppressed,
                )?
            } else if let FeatureOperation::Revolve(revolve) = &item.feature.definition.operation {
                super::revolve::record(ir, &lowered.lineage, revolve, item.id, item.feature.name.as_deref().unwrap_or("Revolve"), item.suppressed)?
            } else if let FeatureOperation::Shell(shell) = &item.feature.definition.operation {
                super::dressup::shell(ir, &lowered.lineage, shell, item.id, item.feature.name.as_deref().unwrap_or("Shell"), item.suppressed)?
            } else if let FeatureOperation::Offset(offset) = &item.feature.definition.operation {
                super::dressup::offset(ir, &lowered.lineage, offset, item.id, item.feature.name.as_deref().unwrap_or("Offset"), item.suppressed)?
            } else if let FeatureOperation::Draft(draft) = &item.feature.definition.operation {
                super::dressup::draft(ir, &lowered.lineage, draft, item.id, item.feature.name.as_deref().unwrap_or("Draft"), item.suppressed)?
            } else if let FeatureOperation::Hole(hole) = &item.feature.definition.operation {
                super::dressup::hole(ir, &lowered.lineage, hole, item.id, item.feature.name.as_deref().unwrap_or("Hole"), item.suppressed)?
            } else if let FeatureOperation::Fillet(fillet) = &item.feature.definition.operation {
                super::dressup::fillet(
                    ir,
                    &lowered.lineage,
                    fillet,
                    item.id,
                    item.feature.name.as_deref().unwrap_or("Fillet"),
                    item.suppressed,
                )
                .map_err(|error| {
                    name_refusal(error, item.feature.name.as_deref().unwrap_or("Fillet"))
                })?
            } else if let FeatureOperation::Chamfer(chamfer) = &item.feature.definition.operation {
                super::dressup::chamfer(
                    ir,
                    &lowered.lineage,
                    chamfer,
                    item.id,
                    item.feature.name.as_deref().unwrap_or("Chamfer"),
                    item.suppressed,
                )
                .map_err(|error| {
                    name_refusal(error, item.feature.name.as_deref().unwrap_or("Chamfer"))
                })?
            } else {
                feature(
                    &lowered.lineage.parameters,
                    &item.feature,
                    item.id,
                    index,
                    item.suppressed,
                )?
            };
            let body = if item.suppressed {
                None
            } else if record["operation"] == "new_body" {
                if lowered.lineage.body_counter_unavailable {
                    return Err(refuse(
                        "SolidCraft body counter is unavailable after a pattern that allocates bodies",
                    ));
                }
                lowered.lineage.body_counter += 1;
                let body = format!("Body{}", lowered.lineage.body_counter);
                lowered.lineage.active_bodies.push(body.clone());
                if let Some(result) = independent {
                    lowered.lineage.body_ids.insert(result.body.clone(), body.clone());
                }
                let position = Position::After(Member::Feature(item.feature.id.clone()));
                if let Some(scope) = &lowered.scope {
                    if let Some(state) = super::lower::identity_state(
                        ir,
                        scope,
                        lowered.configuration.as_ref(),
                        &position,
                    ) {
                        for record in &state.records().bodies {
                            lowered.lineage.body_ids.entry(record.id.clone()).or_insert_with(|| body.clone());
                        }
                        for (entity, entry) in state.names() {
                            if let (
                                cadmpeg_ir::design::refs::EntityRef::Body(id),
                                Some(cadmpeg_ir::design::names::TopoName::Generated {
                                    kind: cadmpeg_ir::design::names::NameKind::Body,
                                    feature,
                                    ..
                                }),
                            ) = (entity, &entry.name)
                            {
                                if feature == &item.feature.id {
                                    lowered.lineage.body_ids.entry(id.clone()).or_insert_with(|| body.clone());
                                }
                            }
                        }
                    }
                }
                Some(body)
            } else if let Some(targets) = record.get("targets").and_then(Value::as_array) {
                if targets.len() == 1 {
                    targets[0].as_str().map(str::to_owned)
                } else {
                    None
                }
            } else {
                match explicit_body_names(&record).as_slice() {
                    [body] if lowered.lineage.omits_bodies => Some(body.clone()),
                    [_, _, ..] if lowered.lineage.omits_bodies => None,
                    _ => lowered.lineage.sole_active_body()?.cloned(),
                }
            };
            if let Some(body) = body {
                lowered
                    .lineage
                    .feature_bodies
                    .insert(item.feature.id.clone(), body.clone());
                let meta = match &item.feature.definition.operation {
                    FeatureOperation::Extrude(_) => {
                        let sketch = ir
                            .design
                            .sketches
                            .iter()
                            .find(|s| {
                                lowered.lineage.features.get(&s.owner)
                                    == record["sketch"].as_u64().as_ref()
                            })
                            .ok_or_else(|| refuse("extrude sketch missing"))?;
                        let (plane_origin, plane_normal) = *lowered
                            .lineage
                            .sketch_frames
                            .get(&sketch.id)
                            .ok_or_else(|| refuse("extrude sketch frame missing"))?;
                        let extent = &record["extent"];
                        Some(super::lower::ProducerMeta::Extrude {
                            target_id: item.id,
                            sketch: sketch.id.clone(),
                            body,
                            plane_origin,
                            plane_normal,
                            reversed: extent["direction"] == "negative",
                            symmetric: extent["direction"] == "symmetric",
                            start_offset: extent.get("start_offset").is_some(),
                            two_sided: extent.get("distance2").is_some(),
                        })
                    }
                    FeatureOperation::Primitive(primitive) => match &primitive.shape {
                        PrimitiveShape::Box { size } => {
                            let corner = record["corner"]
                                .as_array()
                                .ok_or_else(|| refuse("primitive frame missing"))?;
                            let corner = [
                                corner.first().and_then(Value::as_f64),
                                corner.get(1).and_then(Value::as_f64),
                                corner.get(2).and_then(Value::as_f64),
                            ];
                            let corner = [
                                corner[0].ok_or_else(|| refuse("primitive frame missing"))?,
                                corner[1].ok_or_else(|| refuse("primitive frame missing"))?,
                                corner[2].ok_or_else(|| refuse("primitive frame missing"))?,
                            ];
                        let size = size
                                .iter()
                                .map(|dimension| match dimension.as_ref()? {
                                    Dimension::Literal(value) => Some(value.get()),
                                    Dimension::Parameter(id) => numbers.get(id).copied(),
                                    Dimension::Negated(_) => None,
                                })
                                .collect::<Option<Vec<_>>>()
                                .and_then(|values| <[f64; 3]>::try_from(values).ok());
                            Some(super::lower::ProducerMeta::PrimitiveBox {
                                target_id: item.id,
                                body,
                                corner,
                                size,
                            })
                        }
                        PrimitiveShape::Cylinder { .. } => {
                            let vector = |key: &str| -> Result<[f64; 3], CodecError> {
                                let a = record[key]
                                    .as_array()
                                    .ok_or_else(|| refuse("primitive frame missing"))?;
                                Ok([
                                    a.first()
                                        .and_then(Value::as_f64)
                                        .ok_or_else(|| refuse("primitive frame missing"))?,
                                    a.get(1)
                                        .and_then(Value::as_f64)
                                        .ok_or_else(|| refuse("primitive frame missing"))?,
                                    a.get(2)
                                        .and_then(Value::as_f64)
                                        .ok_or_else(|| refuse("primitive frame missing"))?,
                                ])
                            };
                            Some(super::lower::ProducerMeta::PrimitiveCylinder {
                                target_id: item.id,
                                body,
                                base: vector("base")?,
                                axis: vector("axis")?,
                            })
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(meta) = meta {
                    lowered
                        .lineage
                        .producers
                        .insert(item.feature.id.clone(), meta);
                }
            }
            if !item.suppressed {
                record_modifier_targets(&mut lowered.lineage, &item.feature.id, &record)?;
            }
            Ok(record)
            })();
            Some(result.map(|mut record| {
                if let Some(&component) = item.feature.component.as_ref().and_then(|id| assembly.components.get(id)).filter(|&&id| id != 0) {
                    record["component"] = json!(component);
                    if !item.suppressed {
                        for id in before + 1..=lowered.lineage.body_counter {
                            body_components.insert(format!("Body{id}"), component);
                        }
                    }
                }
                sources.push(source);
                record
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SerializedFeatures {
        records,
        sources,
        blobs,
        stored_imports,
    })
}

/// The document of `ir`.
#[cfg(test)]
fn document(
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
) -> Result<GeneratedDocument, CodecError> {
    let built = build_document(ir, encoding, step_exporter)?;
    Ok((
        built.document,
        built.blob,
        built.frozen_imports > 0,
        built.sketches,
        built.losses,
    ))
}

// A failed serializer can stop before a later pick reaches the lineage checks.
fn check_marker_picks(
    value: &Value,
    omitted: &BTreeMap<&str, &FeatureId>,
    lineage: &super::lower::Lineage,
) -> Result<(), CodecError> {
    match value {
        Value::String(value) => {
            if let Some(id) = omitted.get(value.as_str()) {
                lineage.require_feature(id)?;
            }
        }
        Value::Object(fields) => {
            for child in fields.values() {
                check_marker_picks(child, omitted, lineage)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                check_marker_picks(item, omitted, lineage)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn final_current(ir: &CadIr, lowered: &LoweredDesign, position: &Position) -> bool {
    let Some(scope) = ir.design.scopes.iter().find(|scope| {
        Some(&scope.definition) == lowered.scope.as_ref()
            && scope.active_configuration == lowered.configuration
    }) else {
        return false;
    };
    scope.current.iter().any(|current| {
        if &current.at != position
            || current.status != EvaluationStatus::Current
            || !current.poses.is_empty()
            || current.bodies.is_empty()
            || current.bodies.len() != ir.geometry.bodies.len()
        {
            return false;
        }
        let mut bodies: BTreeSet<_> = current.bodies.iter().collect();
        ir.geometry
            .bodies
            .iter()
            .all(|body| bodies.remove(&body.id))
    })
}

fn assembly_body_groups<'a>(
    ir: &'a CadIr,
    assembly: &AssemblyPlan,
) -> Result<BTreeMap<u64, &'a cadmpeg_ir::products::ProductDefinition>, CodecError> {
    let mut unowned: BTreeSet<_> = ir.geometry.bodies.iter().map(|body| &body.id).collect();
    if unowned.is_empty() || unowned.len() != ir.geometry.bodies.len() {
        return Err(refuse("assembly requires distinct bodies"));
    }
    let mut groups = BTreeMap::new();
    for product in &ir.model.product_definitions {
        if product.bodies.is_empty() {
            continue;
        }
        let component = assembly
            .components
            .get(&product.id)
            .ok_or_else(|| refuse("assembly has an unknown component"))?;
        if groups.insert(*component, product).is_some() {
            return Err(refuse("assembly repeats a component"));
        }
        for id in &product.bodies {
            if !unowned.remove(id) {
                return Err(refuse(format!("assembly body {id} is missing or shared")));
            }
        }
    }
    if let Some(id) = unowned.first() {
        return Err(refuse(format!("assembly body {id} has no owner")));
    }

    Ok(groups)
}

/// The groups of the components that the document holds.
fn written_body_groups<'a>(
    ir: &'a CadIr,
    assembly: &AssemblyPlan,
) -> Result<BTreeMap<u64, &'a cadmpeg_ir::products::ProductDefinition>, CodecError> {
    let mut groups = assembly_body_groups(ir, assembly)?;
    groups.retain(|_, product| assembly.writes(product));
    Ok(groups)
}

fn assembly_imports(
    ir: &CadIr,
    groups: BTreeMap<u64, &cadmpeg_ir::products::ProductDefinition>,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_>,
    body_components: &mut BTreeMap<String, u64>,
    failure: Option<&CodecError>,
) -> Result<SerializedFeatures, CodecError> {
    if lowered.features.iter().any(|item| item.rolled_back) {
        return Err(refuse("assembly STEP import cannot preserve rollback"));
    }
    if ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .any(|state| state.status != EvaluationStatus::Current || !state.poses.is_empty())
    {
        return Err(refuse(
            "assembly STEP import requires current geometry without poses",
        ));
    }
    if let Some(last) = lowered.features.last() {
        let at = Position::After(Member::Feature(last.feature.id.clone()));
        if !final_current(ir, lowered, &at) {
            return Err(refuse(
                "assembly STEP import requires the final current body set",
            ));
        }
    }
    // A stored import must select the final geometry, even if the failed
    // feature has a historical evaluation with the same body ids.
    let mut final_state = CadIr::empty();
    final_state.tolerances = ir.tolerances;
    final_state.geometry = ir.geometry.clone();
    let import_id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
        cadmpeg_ir::identity_key!("import"),
    );
    let mut imports = Vec::new();
    let mut records = Vec::new();
    let mut blobs = Vec::new();
    body_components.clear();
    lowered.lineage.body_ids.clear();
    lowered.lineage.sketches.clear();
    for (component, product) in groups {
        let id = cadmpeg_core::decode::u64_from_index(records.len()) + 1;
        let mut import = super::stored::import(&super::stored::StoredRequest {
            ir: &final_state,
            scope: Some(&product.id),
            configuration: None,
            feature_id: &import_id,
            name: &format!("Import{id}"),
            suppressed: false,
            id,
            bodies: &product.bodies,
            tessellations: &[],
            native_options: &BTreeMap::new(),
            has_later_features: false,
            body_counter: cadmpeg_core::decode::u64_from_index(body_components.len()),
            encoding: write.encoding,
            step_exporter: write.exporter,
        })?;
        import.record["component"] = json!(component);
        imports.push(format!(
            "Import{id} (component {component}, {})",
            product.id
        ));
        for (body, name) in import.bodies.into_iter().zip(import.names) {
            body_components.insert(name.clone(), component);
            lowered.lineage.body_ids.insert(body, name);
        }
        records.push(import.record);
        blobs.extend(import.blob);
    }
    if let Some(reason) = failure {
        let trigger = &lowered.features[write.failed_at.get()].feature;
        let id = &trigger.id;
        let name = trigger.name.as_deref().unwrap_or("");
        let kind = operation_kind(&trigger.definition.operation);
        let frozen = lowered
            .features
            .iter()
            .filter(|item| write.emits_record(item))
            .map(|item| item.feature.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let imports = imports.join(", ");
        lowered.lineage.losses.borrow_mut().push(
            SolidcraftLossCode::WriterHistoryStepFallback.note(format!(
                "The writer refused feature {id} name {name} operation {kind}. {reason}. The STEP imports {imports} freeze feature ids {frozen}."
            )),
        );
    }
    Ok(SerializedFeatures {
        records,
        sources: Vec::new(),
        blobs,
        stored_imports: 0,
    })
}

struct IndependentResult<'a> {
    body: &'a BodyId,
    import: Option<String>,
}

type IndependentResults<'a> = BTreeMap<FeatureId, IndependentResult<'a>>;

fn independent_import(
    operation: &FeatureOperation,
    imports: &mut usize,
) -> Result<Option<String>, CodecError> {
    match operation {
        FeatureOperation::Primitive(p) if p.output.boolean == Some(Boolean::NewBody) => Ok(None),
        FeatureOperation::Extrude(e) if e.output.boolean == Some(Boolean::NewBody) => Ok(None),
        FeatureOperation::Native { marker: None, .. }
        | FeatureOperation::ReverseBodies(_)
        | FeatureOperation::Unresolved { .. }
            if !operation.cannot_change_state() && !operation.places_occurrences() =>
        {
            *imports += 1;
            Ok(Some(format!("Import{imports}")))
        }
        _ => Err(refuse("the feature does not establish an independent body")),
    }
}

type ResultOwners<'a> = BTreeMap<&'a FeatureId, (&'a ProductDefinitionId, &'a BodyId)>;

fn independent_bodies<'a>(
    ir: &'a CadIr,
    assembly: &AssemblyPlan,
) -> Result<ResultOwners<'a>, CodecError> {
    let ambiguous =
        || refuse("independent results require distinct, current bodies in their own scopes");
    let design = &ir.design;
    let scopes: BTreeSet<_> = design.scopes.iter().map(|s| &s.definition).collect();
    let placed: BTreeSet<_> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect();
    if scopes.len() != design.scopes.len()
        || scopes.len() != ir.model.product_definitions.len()
        || ir.model.product_definitions.iter().any(|product| {
            product.unstated.is_some()
                || !scopes.contains(&product.id)
                || (!product.is_root()
                    && (!placed.contains(&product.id) || !product.occurrences.is_empty()))
        })
        || ir
            .model
            .occurrences
            .iter()
            .any(|occurrence| occurrence.representation.is_some())
        || ir
            .model
            .product_definitions
            .iter()
            .filter(|p| p.is_root())
            .count()
            != 1
        || !design.configurations.is_empty()
        || !design.arrangements.is_empty()
        || !design.evaluations.is_empty()
    {
        return Err(ambiguous());
    }
    let groups = assembly_body_groups(ir, assembly)?;
    let mut owners = BTreeMap::new();
    for product in groups.values() {
        for id in &product.bodies {
            owners.insert(id, &product.id);
        }
    }
    let mut current = BTreeMap::new();
    for scope in &design.scopes {
        if !assembly.components.contains_key(&scope.definition)
            || scope.unstated.is_some()
            || scope.active_configuration.is_some()
            || !scope.active_arrangements.is_empty()
            || !scope.unproduced.is_empty()
            || scope.occurrences.values().any(|state| {
                state.configuration.is_some()
                    || !state.arrangements.is_empty()
                    || !state.parameters.is_empty()
                    || state.flexible == Some(true)
            })
        {
            return Err(ambiguous());
        }
        for state in &scope.current {
            let (Position::After(Member::Feature(feature)), [body]) =
                (&state.at, state.bodies.as_slice())
            else {
                return Err(ambiguous());
            };
            if state.status != EvaluationStatus::Current
                || !state.poses.is_empty()
                || owners.remove(body) != Some(&scope.definition)
                || current.insert(feature, (&scope.definition, body)).is_some()
            {
                return Err(ambiguous());
            }
        }
    }
    if !owners.is_empty() {
        return Err(ambiguous());
    }
    Ok(current)
}

/// An ordered history has one cumulative result. An unordered member has
/// its own result. Neither supplies an input state to an unrelated history.
fn independent_histories<'a>(
    ir: &'a CadIr,
    assembly: &AssemblyPlan,
) -> Result<(LoweredDesign, IndependentResults<'a>), CodecError> {
    let ambiguous = || refuse("cannot prove independent SolidCraft history boundaries");
    let design = &ir.design;
    let mut current = independent_bodies(ir, assembly)?;
    let parameters: BTreeMap<_, _> = design
        .parameters
        .iter()
        .map(|p| (&p.id, &p.scope))
        .collect();
    let mut features: BTreeMap<_, _> = design.features.iter().map(|f| (&f.id, f)).collect();
    let mut containers: BTreeMap<_, _> = design.containers.iter().map(|c| (c.id(), c)).collect();
    if parameters.len() != design.parameters.len()
        || features.len() != design.features.len()
        || containers.len() != design.containers.len()
    {
        return Err(ambiguous());
    }
    let dependencies = ir
        .design_dependencies()
        .map_err(|error| refuse(error.to_string()))?;
    let mut results = BTreeMap::new();
    let mut imports = 0;
    let mut lineage = super::lower::Lineage::default();
    let mut ordered = Vec::new();
    for scope in &design.scopes {
        for root in &scope.roots {
            let (members, cumulative): (Vec<_>, _) = match containers.remove(root) {
                Some(Container::Ordered {
                    members,
                    rollback: Some(Rollback::End),
                    placement: None,
                    ..
                }) => (members.iter().collect(), true),
                Some(Container::Unordered { members, .. }) => (members.iter().collect(), false),
                _ => return Err(ambiguous()),
            };
            let mut available = BTreeSet::new();
            for (index, member) in members.iter().enumerate() {
                let Member::Feature(id) = member else {
                    return Err(ambiguous());
                };
                let mut feature = features.remove(id).ok_or_else(ambiguous)?.clone();
                if feature
                    .component
                    .as_ref()
                    .is_some_and(|owner| owner != &scope.definition)
                    || feature.placement.is_some()
                    || feature.driven_by.is_some()
                    || feature.unstated.is_some()
                    || feature.definition.assembly.is_some()
                    || !matches!(feature.suppressed, None | Some(Dimension::Literal(false)))
                {
                    return Err(ambiguous());
                }
                for edge in dependencies.direct_edges(&DependencyNode::Feature(id.clone())) {
                    match edge.to {
                        DependencyNode::Parameter(p)
                            if parameters.get(&p).copied() == Some(&scope.definition) => {}
                        DependencyNode::Feature(f) if cumulative && available.contains(&f) => {}
                        _ => return Err(ambiguous()),
                    }
                }
                let operation = &feature.definition.operation;
                match operation {
                    FeatureOperation::Sketch(_) | FeatureOperation::Datum(_) => {
                        available.insert(id.clone());
                    }
                    FeatureOperation::Spreadsheet(_)
                    | FeatureOperation::Place(_)
                    | FeatureOperation::Native {
                        marker: Some(_), ..
                    } => {}
                    _ => {
                        if cumulative && index + 1 != members.len() {
                            return Err(ambiguous());
                        }
                        let (owner, body) = current.remove(id).ok_or_else(ambiguous)?;
                        if owner != &scope.definition {
                            return Err(ambiguous());
                        }
                        let import = independent_import(operation, &mut imports)?;
                        results.insert(id.clone(), IndependentResult { body, import });
                    }
                }
                feature.component = Some(scope.definition.clone());
                let target = cadmpeg_core::decode::u64_from_index(ordered.len()) + 1;
                lineage.features.insert(id.clone(), target);
                ordered.push(LoweredFeature {
                    feature,
                    id: target,
                    suppressed: false,
                    rolled_back: false,
                });
            }
        }
    }
    if !features.is_empty() || !containers.is_empty() || !current.is_empty() || results.is_empty() {
        return Err(ambiguous());
    }
    let owners: BTreeMap<_, _> = ordered
        .iter()
        .map(|item| (&item.feature.id, item.feature.component.as_ref()))
        .collect();
    for parameter in &design.parameters {
        let node = DependencyNode::Parameter(parameter.id.clone());
        let owned = match &parameter.owner {
            None => true,
            Some(ParameterOwner::Feature(id)) => {
                owners.get(id).copied().flatten() == Some(&parameter.scope)
            }
            _ => false,
        };
        let local = dependencies
            .direct_edges(&node)
            .iter()
            .all(|edge| match &edge.to {
                DependencyNode::Parameter(target) => {
                    parameters.get(target).copied() == Some(&parameter.scope)
                }
                DependencyNode::Feature(_) => false,
            });
        if !assembly.components.contains_key(&parameter.scope)
            || !owned
            || !local
            || !matches!(
                parameter.definition,
                ParameterDefinition::Expression(Expression::Neutral(_))
            )
        {
            return Err(refuse(format!(
                "parameter {} has no independent expression",
                parameter.id
            )));
        }
    }
    let parameters = super::lower::lower_parameters(
        design.parameters.iter().collect(),
        &BTreeMap::new(),
        true,
        &mut lineage,
    );
    if parameters.len() != design.parameters.len() {
        return Err(refuse(
            "independent histories require every parameter to be writable",
        ));
    }
    Ok((
        LoweredDesign {
            scope: None,
            configuration: None,
            lineage,
            parameters,
            features: ordered,
        },
        results,
    ))
}

/// The generated document. An edge set that nothing states refuses its
/// feature, which a stored result then replaces. Where none can, the design is
/// written with the edges that the set's members name, rather than not at all.
fn build_document(
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
) -> Result<BuiltDocument, CodecError> {
    // An attempt at a stored-result cut can meet the set after another feature
    // has failed, and its error is then not the one that comes back.
    let refused = Rc::<Cell<bool>>::default();
    match build_once(ir, encoding, step_exporter, PartialSets::Refuse, &refused) {
        Err(CodecError::NotImplemented(_)) if refused.get() => {
            build_once(ir, encoding, step_exporter, PartialSets::Write, &refused)
        }
        result => result,
    }
}

/// The document and cut boundary of `ir`.
fn build_once(
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
    partial_sets: PartialSets,
    refused_partial_set: &Rc<Cell<bool>>,
) -> Result<BuiltDocument, CodecError> {
    let assembly = AssemblyPlan::build(ir)?;
    let mut joints = Vec::new();
    let mut body_components = BTreeMap::new();
    let (mut lowered, independent) = match super::lower::lower(ir) {
        Ok(lowered) => (lowered, None),
        Err(CodecError::NotImplemented(reason))
            if ir.design.scopes.len() > 1
                || ir
                    .design
                    .containers
                    .iter()
                    .any(|c| matches!(c, Container::Unordered { .. })) =>
        {
            let (lowered, results) =
                independent_histories(ir, &assembly).map_err(|error| match error {
                    CodecError::NotImplemented(detail) => refuse(format!("{reason}; {detail}")),
                    other => other,
                })?;
            (lowered, Some(results))
        }
        Err(error) => return Err(error),
    };
    lowered.lineage.partial_sets = partial_sets;
    lowered.lineage.refused_partial_set = Rc::clone(refused_partial_set);
    if lowered
        .features
        .iter()
        .skip_while(|f| !f.rolled_back)
        .any(|f| !f.rolled_back)
    {
        return Err(refuse(
            "nested rollback cannot be represented by one SolidCraft marker",
        ));
    }
    let params: Vec<_> = lowered
        .parameters
        .iter()
        .map(|parameter| {
            let mut record =
                json!({"name": parameter.name, "expr": parameter.expression, "model": false});
            let inferred_unit = || {
                let expression = parameter.expression.trim();
                if expression.parse::<f64>().is_ok() {
                    return Some("");
                }
                ["mm", "cm", "in", "ft", "rad", "deg", "m"]
                    .into_iter()
                    .find(|unit| {
                        expression
                            .strip_suffix(unit)
                            .is_some_and(|number| number.trim().parse::<f64>().is_ok())
                    })
            };
            if let Some(unit) = parameter.unit.or_else(inferred_unit) {
                record["unit"] = json!(unit);
            }
            record
        })
        .collect();
    let has_assembly = !assembly.component_records.is_empty()
        || !assembly.occurrence_records.is_empty()
        || assembly.has_omissions();
    lowered
        .lineage
        .losses
        .borrow_mut()
        .extend(assembly.omission_losses(ir, &lowered.features));
    if lowered.features.is_empty() && !has_assembly {
        if ir.geometry.bodies.is_empty()
            || ir
                .geometry
                .bodies
                .iter()
                .any(|body| body.kind != cadmpeg_ir::topology::BodyKind::Solid)
        {
            return Err(refuse(
                "the model has no feature history or exportable solid bodies",
            ));
        }
        let (record, blob) = super::import::record(ir, encoding, 1, "Import1", &[], step_exporter)?;
        let name = ir
            .source
            .as_ref()
            .and_then(|source| source.attributes.get("document_name"))
            .map_or(DEFAULT_NAME, String::as_str);
        let mut losses = std::mem::take(&mut *lowered.lineage.losses.borrow_mut());
        losses.extend(cadmpeg_ir::codec::write::stale_current_geometry(
            ir,
            <crate::SolidcraftEncoder as cadmpeg_ir::codec::write::EncoderBackend>::NAME,
        ));
        let lowering = lowering_report(
            ir,
            &lowered,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            Vec::new(),
            0,
        )?;
        return Ok(BuiltDocument {
            document: json!({
                "format": format!("{}{CURRENT_FORMAT}", crate::document::FORMAT_PREFIX),
                "name": name, "units": "mm", "params": params, "features": [record],
                "marker": null, "appearances": {"bodies": {}}
            }),
            blob: blob.into_iter().collect(),
            frozen_imports: 1,
            stored_imports: 0,
            feature_outcomes: None,
            sketches: std::collections::BTreeSet::new(),
            omissions: Omissions::default(),
            losses,
            lowering,
        });
    }
    let is_joint =
        |feature: &Feature| matches!(feature.definition.operation, FeatureOperation::Joint(_));
    let suppressed = omit_suppressed_features(&assembly, &mut lowered)?;
    let has_joints = ir
        .design
        .features
        .iter()
        .chain(lowered.features.iter().map(|item| &item.feature))
        .any(|feature| is_joint(feature) && !suppressed.contains(&feature.id));
    let mut omitted = BTreeSet::new();
    let mut joint_targets: BTreeMap<FeatureId, Vec<NonBlankString>> = BTreeMap::new();
    for item in &lowered.features {
        if suppressed.contains(&item.feature.id) {
            continue;
        }
        if is_omitted_timeline_marker(ir, item, &lowered.lineage.parameters, &assembly, has_joints)?
        {
            omit_marker(item, &mut lowered.lineage, &assembly);
            omitted.insert(item.feature.id.clone());
        }
        if let FeatureOperation::Joint(joint) = &item.feature.definition.operation {
            let name = item.feature.name.as_deref().unwrap_or("Joint");
            let mut record = super::assembly::joint_record(joint, item.id, name, &assembly)?;
            record["suppressed"] = json!(item.suppressed);
            joints.push(record);
            joint_targets
                .entry(item.feature.id.clone())
                .or_default()
                .extend(NonBlankString::new(name));
        }
    }
    if !omitted.is_empty() {
        let ids = omitted.iter().map(|id| (id.as_str(), id)).collect();
        for item in &lowered.features {
            let feature = &item.feature;
            if suppressed.contains(&feature.id) {
                continue;
            }
            let references = cadmpeg_core::serde_erase::json::to_value((
                &feature.definition,
                &feature.placement,
                &feature.driven_by,
            ))
            .map_err(|error| refuse(error.to_string()))?;
            check_marker_picks(&references, &ids, &lowered.lineage)?;
        }
    }
    omitted.extend(suppressed.iter().cloned());
    let failed_at = std::cell::Cell::new(0);
    let mut write = FeatureWrite {
        start: 0,
        omitted,
        suppressed,
        independent,
        failed_at: &failed_at,
        encoding,
        exporter: step_exporter,
    };
    let initial_losses = lowered.lineage.losses.borrow().len();
    let serialized = serialize_features(ir, &mut lowered, &write, &assembly, &mut body_components);
    let holds_no_body = assembly.has_omissions() && !assembly.holds_bodies(ir);
    let needs_import = !holds_no_body
        && (lowered.features.is_empty()
            || (!ir.geometry.bodies.is_empty()
                && serialized
                    .as_ref()
                    .is_ok_and(|done| done.records.is_empty())));
    let mut emitted: BTreeMap<FeatureId, Vec<NonBlankString>> = BTreeMap::new();
    let mut freeze = Vec::new();
    let (records, blob, frozen_imports, cut, stored_imports) = match serialized {
        Err(error) if write.independent.is_some() => return Err(error),
        result if has_assembly && (result.is_err() || needs_import) => {
            let failure = match result {
                Err(error @ CodecError::NotImplemented(_))
                    if step_exporter.is_some()
                        && !ir.geometry.bodies.is_empty()
                        && !holds_no_body =>
                {
                    Some(error)
                }
                Err(error) => return Err(error),
                Ok(_) if step_exporter.is_none() => {
                    return Err(refuse("assembly bodies require a STEP exporter"));
                }
                Ok(_) => None,
            };
            lowered.lineage.losses.borrow_mut().truncate(initial_losses);
            let done = assembly_imports(
                ir,
                written_body_groups(ir, &assembly)?,
                &mut lowered,
                &write,
                &mut body_components,
                failure.as_ref(),
            )?;
            let count = done.records.len();
            if failure.is_some() {
                let targets = done
                    .records
                    .iter()
                    .map(record_name)
                    .collect::<Option<Vec<_>>>();
                let trigger = lowered
                    .features
                    .get(write.failed_at.get())
                    .map(|item| item.feature.id.clone());
                if let (Some(targets), Some(trigger)) = (targets, trigger) {
                    freeze.push(FreezeCut {
                        targets,
                        trigger,
                        frozen: lowered
                            .features
                            .iter()
                            .filter(|item| write.emits_record(item))
                            .map(|item| item.feature.id.clone())
                            .collect(),
                    });
                }
            }
            (done.records, done.blobs, count, lowered.features.len(), 0)
        }
        Ok(done) => {
            if has_assembly && !ir.geometry.bodies.is_empty() {
                let mut produced = BTreeMap::<u64, usize>::new();
                for body in &lowered.lineage.active_bodies {
                    let component = body_components.get(body).copied().unwrap_or(0);
                    *produced.entry(component).or_default() += 1;
                }
                let groups = written_body_groups(ir, &assembly)?;
                if assembly.has_omissions() {
                    let surplus = produced.iter().find(|(component, count)| {
                        groups
                            .get(*component)
                            .map_or(0, |product| product.bodies.len())
                            < **count
                    });
                    if let Some((component, _)) = surplus {
                        return Err(refuse(format!(
                            "component {component} makes a body that it does not own"
                        )));
                    }
                }
                for (component, product) in groups {
                    if produced.get(&component).copied().unwrap_or(0) < product.bodies.len() {
                        return Err(refuse(format!(
                            "component {} has bodies without a producing feature",
                            product.id
                        )));
                    }
                }
            }
            emitted = emitted_names(&done.sources, &done.records);
            for item in lowered
                .features
                .iter()
                .filter(|item| write.freezes_independent(item))
            {
                let trigger = &item.feature.id;
                let targets = emitted
                    .remove(trigger)
                    .ok_or_else(|| refuse("missing independent import"))?;
                let target = targets
                    .first()
                    .ok_or_else(|| refuse("unnamed independent import"))?;
                let kind = operation_kind(&item.feature.definition.operation);
                lowered.lineage.losses.borrow_mut().push(
                    SolidcraftLossCode::WriterHistoryStepFallback.note(format!(
                        "Feature {trigger} operation {kind} has no serializer. The STEP import {target} freezes its independent result."
                    )),
                );
                freeze.push(FreezeCut {
                    targets,
                    trigger: trigger.clone(),
                    frozen: vec![trigger.clone()],
                });
            }
            (
                done.records,
                done.blobs,
                freeze.len(),
                0,
                done.stored_imports,
            )
        }
        Err(native_err) => {
            let trigger_at = failed_at.get();
            let (trigger_id, trigger_name, trigger_kind) =
                lowered.features.get(trigger_at).map_or_else(
                    || ("unknown".to_owned(), None, "unknown".to_owned()),
                    |item| {
                        (
                            item.feature.id.to_string(),
                            item.feature.name.clone(),
                            operation_kind(&item.feature.definition.operation),
                        )
                    },
                );
            let reason = native_err.to_string();
            let mut result = None;
            let template = std::cell::OnceCell::new();
            'cuts: for cut in failed_at.get()..lowered.features.len() {
                if lowered.features[cut].rolled_back {
                    break;
                }
                let position =
                    Position::After(Member::Feature(lowered.features[cut].feature.id.clone()));
                let Some(scope) = lowered.scope.as_ref() else {
                    break;
                };
                let state = super::lower::admit_state(
                    ir,
                    scope,
                    lowered.configuration.as_ref(),
                    &position,
                    &cadmpeg_core::decode::ResourceLimits::default(),
                );
                let use_current = cut + 1 == lowered.features.len()
                    && !lowered.features.iter().any(|item| item.rolled_back)
                    && final_current(ir, &lowered, &position);
                let admitted = state
                    .as_ref()
                    .filter(|s| {
                        !s.records().bodies.is_empty()
                            && s.poses().is_empty()
                            && s.instance_bodies().is_empty()
                    })
                    .map(cadmpeg_ir::design::edit::state_view::ResolvedState::records);
                for topology in admitted
                    .into_iter()
                    .chain(use_current.then_some(&ir.geometry))
                {
                    let names: Vec<_> = (1..=topology.bodies.len())
                        .map(|i| format!("Body{i}"))
                        .collect();
                    let Ok(base) = template.get_or_init(|| super::lower::lower(ir)) else {
                        break 'cuts;
                    };
                    let mut trial = super::lower::LoweredDesign {
                        scope: base.scope.clone(),
                        configuration: base.configuration.clone(),
                        parameters: base.parameters.clone(),
                        features: base.features.clone(),
                        lineage: super::lower::Lineage {
                            parameters: base.lineage.parameters.clone(),
                            losses: base.lineage.losses.clone(),
                            partial_sets,
                            refused_partial_set: Rc::clone(refused_partial_set),
                            body_counter: cadmpeg_core::decode::u64_from_index(names.len()),
                            active_bodies: names.clone(),
                            ..Default::default()
                        },
                    };
                    for (body, name) in topology.bodies.iter().zip(&names) {
                        trial.lineage.body_ids.insert(body.id.clone(), name.clone());
                    }
                    for (index, item) in trial.features.iter_mut().enumerate().skip(cut + 1) {
                        item.id = cadmpeg_core::decode::u64_from_index(index - cut + 1);
                        trial
                            .lineage
                            .features
                            .insert(item.feature.id.clone(), item.id);
                    }
                    for item in &trial.features {
                        if write.omitted.contains(&item.feature.id) {
                            omit_marker(item, &mut trial.lineage, &assembly);
                        }
                    }
                    body_components.clear();
                    write.start = cut + 1;
                    if let Ok(downstream) =
                        serialize_features(ir, &mut trial, &write, &assembly, &mut body_components)
                    {
                        let boundary = super::import::boundary_ir(ir, topology, scope);
                        let Ok((import, blob)) = super::import::record(
                            &boundary,
                            encoding,
                            1,
                            "Import1",
                            &names,
                            step_exporter,
                        ) else {
                            continue;
                        };
                        let Some(import_name) = record_name(&import) else {
                            continue;
                        };
                        let frozen_ids: Vec<_> = lowered.features[..=cut]
                            .iter()
                            .filter(|item| write.emits_record(item))
                            .map(|item| item.feature.id.clone())
                            .collect();
                        let frozen = frozen_ids
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        let name = trigger_name.as_deref().unwrap_or("");
                        trial.lineage.losses.borrow_mut().push(
                            crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.note(
                                format!(
                                    "feature {trigger_id} name {name} operation {trigger_kind} refused: {reason}; cut boundary {}; frozen feature ids {frozen} subsumed into Import1",
                                    cut + 1
                                ),
                            ),
                        );
                        emitted = emitted_names(&downstream.sources, &downstream.records);
                        freeze.push(FreezeCut {
                            targets: vec![import_name],
                            trigger: lowered
                                .features
                                .get(trigger_at)
                                .unwrap_or(&lowered.features[cut])
                                .feature
                                .id
                                .clone(),
                            frozen: frozen_ids,
                        });
                        let mut records = vec![import];
                        records.extend(downstream.records);
                        let mut blobs = blob.into_iter().collect::<Vec<_>>();
                        blobs.extend(downstream.blobs);
                        lowered = trial;
                        result = Some((records, blobs, 1, cut + 1, downstream.stored_imports));
                        break 'cuts;
                    }
                }
            }
            result.ok_or(native_err)?
        }
    };
    let marker = lowered
        .features
        .iter()
        .skip(cut)
        .filter(|item| write.emits_record(item))
        .position(|item| item.rolled_back)
        .map(|index| index + frozen_imports);
    let name = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("document_name"))
        .map_or(DEFAULT_NAME, String::as_str);
    let mut document = json!({
        "format": format!("{}{CURRENT_FORMAT}", crate::document::FORMAT_PREFIX),
        "name": name,
        "units": "mm",
        "params": params,
        "features": records,
        "marker": marker,
        "appearances": super::assembly::body_appearances(ir, &lowered.lineage.body_ids),
    });
    if !assembly.component_records.is_empty() {
        document["components"] = json!(assembly.component_records);
    }
    if !assembly.occurrence_records.is_empty() {
        document["occurrences"] = json!(assembly.occurrence_records);
    }
    if !assembly.hidden_occurrences.is_empty() {
        document["visibility"] = json!({"hidden_occurrences": assembly.hidden_occurrences});
    }
    if !body_components.is_empty() {
        document["body_components"] = json!(body_components);
    }
    if !joints.is_empty() {
        document["assembly"] = json!({"joints": joints});
    }
    let imported = frozen_imports > 0;
    let feature_outcomes =
        (!lowered.features.is_empty() && (imported || stored_imports > 0)).then(|| {
            let live = lowered.features[cut..]
                .iter()
                .filter(|item| {
                    !item.rolled_back
                        && !item.suppressed
                        && !write.omitted.contains(&item.feature.id)
                        && !write.freezes_independent(item)
                        && !matches!(
                            item.feature.definition.operation,
                            FeatureOperation::Stored { .. }
                        )
                })
                .count();
            let subsumed = freeze.iter().map(|boundary| boundary.frozen.len()).sum();
            outcome_note(live, frozen_imports, subsumed, stored_imports)
        });
    let losses = std::mem::take(&mut *lowered.lineage.losses.borrow_mut());
    let lowering = lowering_report(
        ir,
        &lowered,
        &emitted,
        &joint_targets,
        &write.omitted,
        freeze,
        if write.independent.is_some() {
            lowered.features.len()
        } else {
            cut
        },
    )?;
    Ok(BuiltDocument {
        document,
        blob,
        frozen_imports,
        stored_imports,
        feature_outcomes,
        sketches: lowered.lineage.sketches.keys().cloned().collect(),
        omissions: Omissions {
            occurrences: assembly.has_omissions(),
            components: !assembly.omitted_components.is_empty(),
            sketches: ir
                .design
                .sketches
                .iter()
                .filter(|sketch| write.suppressed.contains(&sketch.owner))
                .map(|sketch| sketch.id.clone())
                .collect(),
        },
        losses,
        lowering,
    })
}

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .system(System::Unix)
}

/// The disposition of each arena in the generated document.
///
/// The root product and its one occurrence are what every design has: a
/// design with only those is written whole, since `SolidCraft` makes them on
/// open. Larger assemblies use the component and occurrence tables.
fn coverage(
    ir: &CadIr,
    geometry_written: bool,
    sketches: &std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    omissions: &Omissions,
    assembly_written: bool,
) -> ArenaDispositions {
    use ArenaDisposition::{Omitted, Reported, Written};
    let represented = |id: &cadmpeg_ir::design::ids::SketchId| {
        sketches.contains(id) || omissions.sketches.contains(id)
    };
    let sketch_written = if omissions.sketches.is_empty() {
        Written
    } else {
        Reported
    };
    let geometry = if geometry_written && omissions.components {
        ArenaDisposition::Reported
    } else if geometry_written {
        ArenaDisposition::Written
    } else {
        ArenaDisposition::Omitted
    };
    ArenaDispositions {
        bodies: geometry,
        regions: geometry,
        shells: geometry,
        faces: geometry,
        loops: geometry,
        coedges: geometry,
        edges: geometry,
        vertices: geometry,
        points: geometry,
        surfaces: geometry,
        curves: geometry,
        subds: Omitted,
        pcurves: geometry,
        procedural_surfaces: Omitted,
        procedural_curves: Omitted,
        assets: Omitted,
        product_definitions: if omissions.components {
            Reported
        } else if assembly_written || ir.model.product_definitions.len() <= 1 {
            Written
        } else {
            Omitted
        },
        occurrences: if omissions.occurrences {
            Reported
        } else if assembly_written || ir.model.occurrences.len() <= 1 {
            Written
        } else {
            Omitted
        },
        drawings: Omitted,
        tessellations: Omitted,
        point_clouds: Omitted,
        appearances: Omitted,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: DesignArenaDispositions {
            scopes: Written,
            containers: Written,
            features: Written,
            parameters: Written,
            sketches: if ir
                .design
                .sketches
                .iter()
                .all(|sketch| represented(&sketch.id))
            {
                sketch_written
            } else {
                Omitted
            },
            sketch_entities: if ir
                .design
                .sketch_entities
                .iter()
                .all(|entity| represented(&entity.sketch))
            {
                sketch_written
            } else {
                Omitted
            },
            sketch_constraints: if ir.design.sketch_constraints.iter().all(|constraint| {
                omissions.sketches.contains(&constraint.sketch)
                    || (sketches.contains(&constraint.sketch)
                        && !matches!(constraint.active, Some(Dimension::Literal(false))))
            }) {
                sketch_written
            } else {
                Omitted
            },
            ..DesignArenaDispositions::uniform(Omitted)
        },
        process: ProcessArenaDispositions::uniform(Omitted),
    }
}

fn stored_import_phrase(count: usize) -> String {
    if count == 1 {
        "1 stored import".to_owned()
    } else {
        format!("{count} stored imports")
    }
}

fn record_name(record: &Value) -> Option<NonBlankString> {
    record
        .get("name")
        .and_then(Value::as_str)
        .and_then(NonBlankString::new)
}

fn emitted_names(
    sources: &[FeatureId],
    records: &[Value],
) -> BTreeMap<FeatureId, Vec<NonBlankString>> {
    let mut emitted: BTreeMap<FeatureId, Vec<NonBlankString>> = BTreeMap::new();
    for (id, record) in sources.iter().zip(records) {
        emitted
            .entry(id.clone())
            .or_default()
            .extend(record_name(record));
    }
    emitted
}

fn severed_links(
    dependencies: &DesignDependencies,
    frozen: &[FeatureId],
    omitted: &BTreeSet<FeatureId>,
    joints: &BTreeMap<FeatureId, Vec<NonBlankString>>,
    timeline_index: &BTreeMap<FeatureId, usize>,
    live_from: usize,
) -> (Vec<ParameterId>, Vec<FeatureId>) {
    let frozen_set: BTreeSet<_> = frozen.iter().cloned().collect();
    let mut seen = BTreeSet::new();
    let mut queue = Vec::new();
    for id in frozen {
        let node = DependencyNode::Feature(id.clone());
        if seen.insert(node.clone()) {
            queue.push(node);
        }
    }
    let mut severed_parameters = BTreeSet::new();
    let mut severed_features = BTreeSet::new();
    while let Some(node) = queue.pop() {
        match &node {
            DependencyNode::Parameter(id) => {
                severed_parameters.insert(id.clone());
            }
            DependencyNode::Feature(id) if !frozen_set.contains(id) => {
                severed_features.insert(id.clone());
            }
            DependencyNode::Feature(_) => {}
        }
        for edge in dependencies.direct_edges(&node) {
            if edge.kind == DependencyEdgeKind::StateRead {
                if let DependencyNode::Feature(id) = &edge.to {
                    let later = timeline_index
                        .get(id)
                        .is_some_and(|index| *index >= live_from);
                    if omitted.contains(id) || joints.contains_key(id) || later {
                        continue;
                    }
                }
            }
            if seen.insert(edge.to.clone()) {
                queue.push(edge.to);
            }
        }
    }
    (
        severed_parameters.into_iter().collect(),
        severed_features.into_iter().collect(),
    )
}

fn lowering_report(
    ir: &CadIr,
    lowered: &LoweredDesign,
    emitted: &BTreeMap<FeatureId, Vec<NonBlankString>>,
    joints: &BTreeMap<FeatureId, Vec<NonBlankString>>,
    omitted: &BTreeSet<FeatureId>,
    freeze: Vec<FreezeCut>,
    live_from: usize,
) -> Result<LoweringReport, CodecError> {
    let frozen_targets: BTreeMap<_, _> = freeze
        .iter()
        .flat_map(|cut| cut.frozen.iter().map(|id| (id, &cut.targets)))
        .collect();
    let mut live_downstream_features = Vec::new();
    let mut features = Vec::new();
    for (index, item) in lowered.features.iter().enumerate() {
        let (outcome, target_features) =
            if let Some(&targets) = frozen_targets.get(&item.feature.id) {
                (LoweringOutcome::Frozen, targets.clone())
            } else if let Some(names) = emitted.get(&item.feature.id) {
                (LoweringOutcome::Editable, names.clone())
            } else if let Some(names) = joints.get(&item.feature.id) {
                (LoweringOutcome::Editable, names.clone())
            } else {
                (LoweringOutcome::Omitted, Vec::new())
            };
        if outcome == LoweringOutcome::Editable && index >= live_from {
            live_downstream_features.push(item.feature.id.clone());
        }
        features.push(FeatureLowering::for_feature(
            &item.feature,
            outcome,
            target_features,
        ));
    }
    let walked: BTreeSet<_> = lowered
        .features
        .iter()
        .map(|item| item.feature.id.clone())
        .collect();
    for feature in &ir.design.features {
        if walked.contains(&feature.id) {
            continue;
        }
        features.push(FeatureLowering::for_feature(
            feature,
            LoweringOutcome::Omitted,
            Vec::new(),
        ));
    }
    let mut freeze_boundaries = Vec::new();
    if !freeze.is_empty() {
        let dependencies = ir.design_dependencies().map_err(|error| {
            CodecError::malformed(format_args!("SolidCraft design dependencies: {error}"))
        })?;
        let timeline_index = lowered
            .features
            .iter()
            .enumerate()
            .map(|(index, item)| (item.feature.id.clone(), index))
            .collect();
        for cut in freeze.into_iter().filter(|cut| !cut.frozen.is_empty()) {
            let (severed_parameters, severed_features) = severed_links(
                &dependencies,
                &cut.frozen,
                omitted,
                joints,
                &timeline_index,
                live_from,
            );
            freeze_boundaries.push(FreezeBoundary {
                boundary_targets: cut.targets,
                trigger_feature: cut.trigger,
                frozen_features: cut.frozen,
                severed_parameters,
                severed_features,
                live_downstream_features: live_downstream_features.clone(),
            });
        }
    }
    Ok(LoweringReport {
        features,
        freeze_boundaries,
    })
}

fn outcome_note(live: usize, imports: usize, cut: usize, stored_imports: usize) -> String {
    let suffix = if imports == 1 { "" } else { "s" };
    if imports > 0 && stored_imports > 0 {
        format!(
            "feature outcomes: {live} live native, {imports} frozen import{suffix} ({cut} subsumed), {}",
            stored_import_phrase(stored_imports)
        )
    } else if imports > 0 {
        format!("feature outcomes: {live} live native, {imports} frozen import{suffix} ({cut} subsumed)")
    } else {
        format!(
            "feature outcomes: {live} live native, {}",
            stored_import_phrase(stored_imports)
        )
    }
}

/// Generate a design of `encoding` from the model alone.
pub(super) fn write(
    input: EncodeInput<'_>,
    encoding: Encoding,
    consumption: Consumption,
    step_exporter: Option<crate::StepExporter>,
) -> Result<ExportBody, CodecError> {
    let BuiltDocument {
        document,
        blob,
        frozen_imports,
        stored_imports,
        feature_outcomes,
        sketches,
        omissions,
        losses,
        lowering,
    } = build_document(input.ir, encoding, step_exporter)?;
    let bytes = match encoding {
        Encoding::Json => {
            let mut out =
                serde_json::to_vec_pretty(&document).map_err(|error| refuse(error.to_string()))?;
            out.push(b'\n');
            out
        }
        Encoding::Container => {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(MARKER_MEMBER, options(CompressionMethod::Stored))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(format!("{{\"format\":\"{CONTAINER_FORMAT}\"}}").as_bytes())?;
            zip.start_file(DOCUMENT_MEMBER, options(CompressionMethod::Deflated))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(
                &serde_json::to_vec(&document).map_err(|error| refuse(error.to_string()))?,
            )?;
            let mut written_blobs = std::collections::BTreeSet::new();
            for (path, bytes) in blob {
                if !written_blobs.insert(path.clone()) {
                    continue;
                }
                zip.start_file(path, options(CompressionMethod::Deflated))
                    .map_err(|error| zip_error(&error))?;
                zip.write_all(&bytes)?;
            }
            zip.finish()
                .map_err(|error| zip_error(&error))?
                .into_inner()
        }
    };
    let mut body = ExportBody::new(
        bytes,
        EntityCensus {
            basis: CensusBasis::IrArenas,
            counts: input.ir.census(),
        },
        WritePath::Synthesized { consumption },
        ArenaCoverage::Declared(coverage(
            input.ir,
            frozen_imports > 0 || stored_imports > 0,
            &sketches,
            &omissions,
            document.get("components").is_some() || document.get("occurrences").is_some(),
        )),
        NativeDispositions::dropped("is not written by SolidCraft generation"),
    );
    body.notes = vec![format!(
        "a {CURRENT_FORMAT} design was generated from {} parameters and {} features",
        input.ir.design.parameters.len(),
        input.ir.design.features.len()
    )];
    if let Some(note) = feature_outcomes {
        body.notes.push(note);
    } else if frozen_imports > 0 {
        let suffix = if frozen_imports == 1 { "" } else { "s" };
        body.notes.push(format!(
            "feature outcome: {frozen_imports} frozen import{suffix}"
        ));
    }
    body.losses = losses;
    body.lowering = Some(lowering);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{run_eval, solidcraft_cli, with_expr};
    use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use cadmpeg_ir::design::ops::body::Combine;
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions};
    use cadmpeg_ir::design::refs::{EntityRef, Evaluated, RecordRef};
    use cadmpeg_test_support::design::construction;
    use cadmpeg_test_support::design::unread_offset;
    use cadmpeg_test_support::solidcraft::feature;
    use std::collections::BTreeMap;

    use cadmpeg_ir::design::construction::{
        kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, PlaneValue,
        PostStep, Relation, ScalarDimension, Subject,
    };
    use cadmpeg_ir::design::names::{GenerationRole, NameKind, SplitSide, TopoName};
    use cadmpeg_ir::design::ops::body::{
        Kept, PieceForm, Split, SplitMethod, SplitMode, SplitTool,
    };
    use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::selection::{
        Anchor, Members, Ordered, PickTarget, Picked, Picks, PrincipalEntity, Selection, Witness,
    };
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::units::UnitVector3;
    use cadmpeg_test_support::design;

    #[test]
    fn nested_rollback_refuses_before_dependency_cut() {
        use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
        let mut ir = design::cube_with_extrusion();
        let first = ir.design.features[0].id.clone();
        let second = ir.design.features[1].id.clone();
        ir.design.features[0].definition.operation =
            crate::integration_tests::sketch_writer::dependency_cut_ir()
                .design
                .features[0]
                .definition
                .operation
                .clone();
        let nested: cadmpeg_ir::design::ids::ContainerId =
            "synthetic:test:container#nested".try_into().unwrap();
        ir.design.containers.push(Container::Ordered {
            id: nested.clone(),
            name: None,
            kind: OrderedKind::Body,
            members: vec![Member::Feature(first.clone())],
            folders: Vec::new(),
            rollback: Some(Rollback::Before(Member::Feature(first))),
            placement: None,
        });
        let root = &ir.design.scopes[0].roots[0];
        let Container::Ordered { members, .. } = ir
            .design
            .containers
            .iter_mut()
            .find(|c| c.id() == root)
            .unwrap()
        else {
            panic!()
        };
        *members = vec![Member::Container(nested), Member::Feature(second)];
        assert!(
            matches!(document(&ir, Encoding::Json, Some(super::super::import::test_step_exporter)), Err(CodecError::NotImplemented(reason)) if reason.contains("nested rollback"))
        );
    }

    #[test]
    fn rollback_marker_excludes_preceding_joint() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        use cadmpeg_ir::design::container::{Container, Rollback};
        let mut source = crate::test_support::box_document("solidcraft/87");
        source["components"] = json!([{"id": 1, "name": "Part", "parent": 0}]);
        source["occurrences"] =
            json!([{"id": 1, "component": 1, "parent": 0}, {"id": 2, "component": 1, "parent": 0}]);
        source["assembly"] = json!({"joints": [{"id": 10, "name": "Joint", "kind": "rigid", "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}, "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}}]});
        let decoded = crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        let mut ir = cadmpeg_test_support::EditableDecodeResult::from(decoded)
            .ir()
            .clone();
        let joint = ir
            .design
            .features
            .iter()
            .find(|f| matches!(f.definition.operation, FeatureOperation::Joint(_)))
            .unwrap()
            .id
            .clone();
        let box_id = ir
            .design
            .features
            .iter()
            .find(|f| matches!(f.definition.operation, FeatureOperation::Primitive(_)))
            .unwrap()
            .id
            .clone();
        let root = &ir.design.scopes[0].roots[0];
        let Container::Ordered {
            members, rollback, ..
        } = ir
            .design
            .containers
            .iter_mut()
            .find(|c| c.id() == root)
            .unwrap()
        else {
            panic!()
        };
        *members = vec![Member::Feature(joint), Member::Feature(box_id.clone())];
        *rollback = Some(Rollback::Before(Member::Feature(box_id)));
        ir.design.scopes[0].roots.truncate(1);
        ir.design
            .containers
            .retain(|container| ir.design.scopes[0].roots.contains(container.id()));
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(output["marker"], 0);
        assert_eq!(output["features"].as_array().unwrap().len(), 1);
        assert_eq!(output["assembly"]["joints"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn parameter_unit_uses_quantity_or_expression_inference() {
        let mut ir = design::cube_with_extrusion();
        design::push_length::<f64>(&mut ir, "Boss", "length", 10.0);
        let (output, _, _, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        let parameter = &output["params"][0];
        assert_eq!(parameter["expr"], "10 mm");
        assert_eq!(parameter["unit"], "mm");

        ir.design.parameters[0].kind = None;
        let (output, _, _, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        let parameter = &output["params"][0];
        assert_eq!(parameter["expr"], "10 mm");
        assert_eq!(parameter["unit"], "mm");

        ir.design.parameters[0].kind = Some(cadmpeg_ir::design::units::ValueKind::Quantity(
            cadmpeg_ir::design::units::Quantity::REAL,
        ));
        let (output, _, _, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert_eq!(output["params"][0]["unit"], "mm");
    }

    #[test]
    fn writes_remove_after_its_body_producer() {
        use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
        let mut ir = design::cube_with_extrusion();
        let producer = ir.design.features.last().unwrap().id.clone();
        let bodies = Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target: PickTarget::FeatureResult(producer),
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                }])
                .unwrap(),
            ),
            native: None,
        };
        design::push_feature(
            &mut ir,
            "Remove",
            FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                bodies,
                retain: Some(Retention::DeleteSelected),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        );
        let (output, _, _, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        let remove = output["features"].as_array().unwrap().last().unwrap();
        assert_eq!(remove["type"], "remove");
        assert_eq!(remove["bodies"], json!(["Body1"]));
    }

    #[test]
    fn cut_subsumes_native_prefix() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
        let mut native_box = crate::test_support::box_document("solidcraft/87");
        native_box["features"][0]["length"] = json!("20 mm");
        let bytes = serde_json::to_vec(&native_box).unwrap();
        let decoded = crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        let mut first = ir.design.features[0].clone();
        first.id = "synthetic:test:feature#box".try_into().unwrap();
        first.definition.operation = decoded.ir().design.features[0].definition.operation.clone();
        ir.design.features.truncate(1);
        ir.design.features.insert(0, first.clone());
        let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
            &mut ir.design.containers[0]
        else {
            panic!()
        };
        members.truncate(1);
        members.insert(0, Member::Feature(first.id));
        let (document, _, imported, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert!(imported);
        assert_eq!(document["features"].as_array().unwrap().len(), 1);
        assert_eq!(document["features"][0]["type"], "import");
    }

    #[test]
    fn cut_refuses_stale_or_failed_boundary() {
        for status in [EvaluationStatus::Stale, EvaluationStatus::Failed] {
            let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
            ir.design.evaluations[0].status = status;
            assert!(matches!(
                document(
                    &ir,
                    Encoding::Json,
                    Some(super::super::import::test_step_exporter)
                ),
                Err(CodecError::NotImplemented(_))
            ));
        }
    }

    #[test]
    fn historyless_cube_is_stored_as_a_step_blob() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        use std::io::Read;
        let ir = design::cube();
        let body = write(
            EncodeInput::new(&ir, None),
            Encoding::Container,
            Consumption::NotConsumed,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert!(body
            .notes
            .iter()
            .any(|note| note == "feature outcome: 1 frozen import"));
        let decoded = crate::SolidcraftCodec
            .decode(&mut Cursor::new(&body.bytes), &DecodeOptions::default())
            .unwrap();
        assert!(decoded
            .report()
            .losses
            .iter()
            .all(|loss| !loss.code.local_code().starts_with("container.blob")));
        let mut zip = zip::ZipArchive::new(Cursor::new(body.bytes)).unwrap();
        let mut text = String::new();
        zip.by_name(DOCUMENT_MEMBER)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let document: Value = serde_json::from_str(&text).unwrap();
        let feature = &document["features"][0];
        assert_eq!(feature["type"], "import");
        assert_eq!(feature["step"], "");
        let path = feature["step_blob"].as_str().unwrap();
        let mut bytes = Vec::new();
        zip.by_name(path).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(
            path,
            format!("blobs/{}.step", cadmpeg_ir::hash::sha256_hex(&bytes))
        );
    }

    #[test]
    fn backward_deltas_preserve_body_lineage_for_combine() {
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
        );
        design::push_extrusion(&mut ir, "Extrude1", "Sketch", Boolean::NewBody, 10.0);
        design::push_extrusion(&mut ir, "Extrude2", "Sketch", Boolean::NewBody, 10.0);
        let first = ir.design.features[1].id.clone();
        let second = ir.design.features[2].id.clone();
        let body1 = ir.geometry.bodies[0].clone();
        let mut body2 = body1.clone();
        body2.id = "synthetic:test:body#second".try_into().unwrap();
        let pick = |id| Picked {
            target: PickTarget::Native { within: None },
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: Some(vec![EntityRef::Body(id)]),
            resolution: None,
        };
        let target = Selection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(vec![pick(body1.id.clone())]).unwrap()),
            native: None,
        };
        let tools = Selection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(vec![pick(body2.id.clone())]).unwrap()),
            native: None,
        };
        design::push_feature(
            &mut ir,
            "Combine",
            FeatureOperation::Combine(Box::new(Combine {
                target: Some(target),
                tools,
                op: Some(BooleanOp::Cut),
                tools_after: Some(ToolDisposition::Kept),
                new_component: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
        );
        let scope = ir.design.scopes[0].definition.clone();
        let later: cadmpeg_ir::design::ids::EvaluationId =
            "synthetic:test:evaluation#later".try_into().unwrap();
        let mut full = StateDelta::default();
        full.records.bodies = vec![body1, body2.clone()];
        let mut earlier = StateDelta::default();
        earlier.removed.push(RecordRef::Body(body2.id));
        ir.design.evaluations = vec![
            Evaluation {
                id: "synthetic:test:evaluation#earlier".try_into().unwrap(),
                scope: scope.clone(),
                configuration: None,
                of: Evaluated::State(Position::After(Member::Feature(first))),
                status: EvaluationStatus::Current,
                content: Some(StateContent {
                    base: StateBase::Evaluation(later.clone()),
                    delta: earlier,
                }),
                native_ref: None,
            },
            Evaluation {
                id: later,
                scope,
                configuration: None,
                of: Evaluated::State(Position::After(Member::Feature(second))),
                status: EvaluationStatus::Current,
                content: Some(StateContent {
                    base: StateBase::Empty,
                    delta: full,
                }),
                native_ref: None,
            },
        ];
        let (output, _, _, _, _) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        let combine = output["features"].as_array().unwrap().last().unwrap();
        assert_eq!(combine["target"], "Body1");
        assert_eq!(combine["tools"], json!(["Body2"]));
    }

    fn point3(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::FinitePoint3 {
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).unwrap()
    }

    fn plane_value(origin: [f64; 3], normal: UnitVector3, x_axis: UnitVector3) -> PlaneValue {
        PlaneValue {
            origin: point3(origin[0], origin[1], origin[2]),
            normal,
            x_axis,
        }
    }

    fn plane_input(
        relation: Relation,
        target: PickTarget,
        value: Option<ScalarDimension>,
        reversed: Option<bool>,
    ) -> ConstructionInput {
        ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(cadmpeg_test_support::design::picked(
                target,
            ))),
            value,
            reversed,
        }
    }

    fn push_plane(ir: &mut CadIr, plane: Construction<kinds::Plane>) {
        design::push_feature(
            ir,
            "Plane",
            FeatureOperation::Datum(Box::new(Datum {
                element: DatumElement::Plane(plane),
                link: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
        );
    }

    fn refusal(result: Result<super::GeneratedDocument, CodecError>) -> String {
        match result {
            Err(CodecError::NotImplemented(reason)) => reason,
            Ok(_) => panic!("the write was accepted"),
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }

    fn xz_origin() -> PickTarget {
        PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container: None,
        }
    }

    #[test]
    fn resolved_datum_without_inputs_stays_a_custom_plane() {
        let mut ir = design::cube();
        push_plane(
            &mut ir,
            construction(
                Vec::new(),
                Some(plane_value(
                    [1.0, 2.0, 3.0],
                    UnitVector3::Z_AXIS,
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(output["features"][0]["plane"]["type"], "custom");
        assert_eq!(
            output["features"][0]["plane"]["plane"]["origin"],
            json!([1.0, 2.0, 3.0])
        );
    }

    #[test]
    fn offset_datum_keeps_a_live_distance() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 10.0);
        push_plane(
            &mut ir,
            construction(
                vec![plane_input(
                    Relation::Offset,
                    xz_origin(),
                    Some(ScalarDimension::Length(distance)),
                    None,
                )],
                Some(plane_value(
                    [0.0, 10.0, 0.0],
                    UnitVector3::Y_AXIS,
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(
            output["features"][0]["plane"],
            json!({"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "split_x"})
        );
    }

    fn yz_frame(x: f64) -> PlaneValue {
        plane_value([x, 0.0, 0.0], UnitVector3::X_AXIS, UnitVector3::Y_AXIS)
    }

    fn f3d_native(record: i64) -> cadmpeg_ir::design::names::NativeName {
        cadmpeg_ir::design::names::NativeName {
            codec: cadmpeg_ir::codec_id!("f3d"),
            value: cadmpeg_ir::design::names::NativeNameValue::Integers(vec![record]),
        }
    }

    fn stamp_native(input: &mut ConstructionInput, record: i64) {
        let Some(InputReference::Picks(selection)) = &mut input.reference else {
            panic!("plane pick");
        };
        let Picks::Named(picks) = &mut selection.picks else {
            panic!("named pick");
        };
        let mut items = picks.clone().into_vec();
        items[0].native = Some(f3d_native(record));
        selection.picks = Picks::Named(Members::new(items).unwrap());
    }

    #[test]
    fn unread_offset_of_a_principal_plane_stays_live() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 30.0);
        push_plane(
            &mut ir,
            construction(vec![unread_offset(distance, None)], Some(yz_frame(30.0))),
        );
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(
            output["features"][0]["plane"],
            json!({"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "split_x"})
        );

        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 30.0);
        push_plane(
            &mut ir,
            construction(
                vec![unread_offset(distance, Some(true))],
                Some(yz_frame(-30.0)),
            ),
        );
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(output["features"][0]["plane"]["distance"], "-(split_x)");
        assert_eq!(
            output["features"][0]["plane"]["base"],
            json!({"type": "origin", "name": "YZ"})
        );
    }

    #[test]
    fn a_mismatched_unread_offset_is_refused() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 10.0);
        push_plane(
            &mut ir,
            construction(vec![unread_offset(distance, None)], Some(yz_frame(30.0))),
        );
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("named pick"));
    }

    #[test]
    fn native_on_a_principal_plane_pick_still_emits_the_offset() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 30.0);
        let mut input = plane_input(
            Relation::Offset,
            PickTarget::Principal {
                entity: PrincipalEntity::YzPlane,
                container: None,
            },
            Some(ScalarDimension::Length(distance)),
            None,
        );
        stamp_native(&mut input, 4);
        push_plane(&mut ir, construction(vec![input], Some(yz_frame(30.0))));
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(
            output["features"][0]["plane"],
            json!({"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "split_x"})
        );
    }

    #[test]
    fn reversed_offset_negates_the_distance_and_a_flip_wraps_the_base() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 10.0);
        push_plane(
            &mut ir,
            construction(
                vec![plane_input(
                    Relation::Offset,
                    xz_origin(),
                    Some(ScalarDimension::Length(distance)),
                    Some(true),
                )],
                Some(plane_value(
                    [0.0, -10.0, 0.0],
                    UnitVector3::Y_AXIS,
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(output["features"][0]["plane"]["distance"], "-(split_x)");

        let mut ir = design::cube();
        push_plane(
            &mut ir,
            construction(
                vec![plane_input(
                    Relation::Coincident,
                    PickTarget::Principal {
                        entity: PrincipalEntity::XyPlane,
                        container: None,
                    },
                    None,
                    Some(true),
                )],
                Some(plane_value(
                    [0.0, 0.0, 0.0],
                    UnitVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)).unwrap(),
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(
            output["features"][0]["plane"],
            json!({"type": "flipped", "base": {"type": "origin", "name": "XY"}})
        );
    }

    #[test]
    fn parameterized_datum_inputs_are_refused() {
        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 10.0);
        let mut plane = construction(
            vec![plane_input(
                Relation::Offset,
                xz_origin(),
                Some(ScalarDimension::Length(distance)),
                None,
            )],
            Some(plane_value(
                [0.0, 10.0, 0.0],
                UnitVector3::Y_AXIS,
                UnitVector3::X_AXIS,
            )),
        );
        plane.after = vec![PostStep::Flip(Dimension::Literal(true))];
        push_plane(&mut ir, plane);
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("unsupported steps"));

        let mut ir = design::cube();
        let distance = design::push_length::<Length>(&mut ir, "Plane", "split_x", 10.0);
        let input = plane_input(
            Relation::Offset,
            xz_origin(),
            Some(ScalarDimension::Length(distance)),
            None,
        );
        push_plane(
            &mut ir,
            construction(
                vec![input.clone(), input],
                Some(plane_value(
                    [0.0, 10.0, 0.0],
                    UnitVector3::Y_AXIS,
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("unsupported inputs"));

        let mut ir = design::cube();
        push_plane(
            &mut ir,
            construction(
                vec![plane_input(Relation::Parallel, xz_origin(), None, None)],
                Some(plane_value(
                    [0.0, 0.0, 0.0],
                    UnitVector3::Y_AXIS,
                    UnitVector3::X_AXIS,
                )),
            ),
        );
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("unsupported relation"));
    }

    fn witness_at(at: [f64; 3]) -> Witness {
        Witness {
            point: Some(point3(at[0], at[1], at[2])),
            ..Witness::default()
        }
    }

    fn split_name(feature: &str, side: Option<SplitSide>, piece: Option<u32>) -> TopoName {
        TopoName::Split {
            feature: Some(design::feature_id(feature)),
            from: Box::new(TopoName::Generated {
                kind: NameKind::Face,
                feature: design::feature_id("Extrude1"),
                role: Some(GenerationRole::End),
                generator: None,
                index: None,
            }),
            piece,
            side,
        }
    }

    fn split_plate(piece: TopoName, witness: Option<Witness>) -> CadIr {
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch1",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]),
        );
        design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
        let plate_h = design::push_length::<Length>(&mut ir, "Extrude1", "plate_h", 10.0);
        let extrude = design::extrude(&mut ir, "Extrude1");
        let Some(Span::Between { end, .. }) = &mut extrude.span else {
            panic!("extrude span");
        };
        **end = Limit::Amount(plate_h);
        let split_x = design::push_length::<Length>(&mut ir, "SplitPlane", "split_x", 10.0);
        let split_frame = plane_value([0.0, 10.0, 0.0], UnitVector3::Y_AXIS, UnitVector3::X_AXIS);
        design::push_feature(
            &mut ir,
            "SplitPlane",
            FeatureOperation::Datum(Box::new(Datum {
                element: DatumElement::Plane(construction(
                    vec![plane_input(
                        Relation::Offset,
                        xz_origin(),
                        Some(ScalarDimension::Length(split_x)),
                        None,
                    )],
                    Some(split_frame.clone()),
                )),
                link: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
        );
        design::push_feature(
            &mut ir,
            "SplitFace1",
            FeatureOperation::Split(Box::new(Split {
                mode: SplitMode::ByTools {
                    targets: Some(Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(
                            Members::new(vec![Picked {
                                target: PickTarget::Entity(TopoName::Generated {
                                    kind: NameKind::Face,
                                    feature: design::feature_id("Extrude1"),
                                    role: Some(GenerationRole::End),
                                    generator: None,
                                    index: None,
                                }),
                                context: None,
                                native: None,
                                domain: None,
                                witness: Some(witness_at([20.0, 15.0, 10.0])),
                                resolved: None,
                                resolution: None,
                            }])
                            .unwrap(),
                        ),
                        native: None,
                    }),
                    tools: SplitTool::Plane(Box::new(construction(
                        vec![plane_input(
                            Relation::Coincident,
                            PickTarget::Datum {
                                feature: design::feature_id("SplitPlane"),
                                part: None,
                            },
                            None,
                            None,
                        )],
                        Some(split_frame),
                    ))),
                    method: Some(SplitMethod::Intersect),
                    kept: Some(Kept::All { form: None }),
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
        );
        design::push_sketch(
            &mut ir,
            "Sketch2",
            FrameValue {
                origin: point3(20.0, 25.0, 10.0),
                x_axis: UnitVector3::X_AXIS,
                y_axis: UnitVector3::Y_AXIS,
                z_axis: UnitVector3::Z_AXIS,
            },
            design::polygon(&[[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]]),
        );
        let sketch = ir
            .design
            .sketches
            .iter_mut()
            .find(|sketch| sketch.id == design::sketch_id("Sketch2"))
            .unwrap();
        let SketchPlane::Placed(plane) = &mut sketch.plane else {
            panic!("sketch plane");
        };
        plane.inputs = vec![plane_input(
            Relation::Coincident,
            PickTarget::Entity(piece),
            None,
            None,
        )];
        let input = plane.inputs.last_mut().unwrap();
        let Some(InputReference::Picks(selection)) = &mut input.reference else {
            panic!("sketch pick");
        };
        let Picks::Named(picks) = &mut selection.picks else {
            panic!("sketch picks");
        };
        let mut picks = picks.clone().into_vec();
        picks[0].witness = witness;
        selection.picks = Picks::Named(Members::new(picks).unwrap());
        let mut cut = design::extrusion(
            design::sketch_id("Sketch2"),
            Boolean::Apply {
                op: BooleanOp::Cut,
                targets: None,
            },
            1.0,
        );
        cut.direction = Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        });
        cut.span = Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::ThroughAll),
        });
        design::push_feature(&mut ir, "Cut1", FeatureOperation::Extrude(Box::new(cut)));
        ir
    }

    #[test]
    fn split_face_names_the_selected_piece() {
        let ir = split_plate(
            split_name("SplitFace1", Some(SplitSide::Positive), None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(
            feature(&output, "SplitPlane")["plane"],
            json!({"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "split_x"})
        );
        assert_eq!(
            feature(&output, "Extrude1")["extent"]["distance"],
            "plate_h"
        );
        let split = feature(&output, "SplitFace1");
        assert_eq!(split["type"], "split_face");
        assert_eq!(split["body"], "Body1");
        assert_eq!(split["faces"], json!([[20.0, 15.0, 10.0]]));
        assert_eq!(split["face_names"], json!(["F2:top"]));
        assert_eq!(
            split["plane"],
            json!({"type": "construction", "feature": 3})
        );
        let sketch = feature(&output, "Sketch2");
        assert_eq!(sketch["plane"]["type"], "face");
        assert_eq!(sketch["plane"]["name"], "F2:top#[F4:split:+]");
        assert_eq!(sketch["plane"]["anchor"]["target"]["origin_feature"], 2);
        assert_eq!(
            sketch["plane"]["anchor"]["target"]["certificate"],
            json!({"kind": "lineage"})
        );

        let ir = split_plate(
            split_name("SplitFace1", Some(SplitSide::Negative), None),
            Some(witness_at([20.0, 5.0, 10.0])),
        );
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(
            feature(&output, "Sketch2")["plane"]["name"],
            "F2:top#[F4:split:-]"
        );
    }

    #[test]
    fn split_side_can_be_inferred_from_the_witness_point() {
        let positive = split_plate(
            split_name("SplitFace1", None, Some(1)),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        let (output, _, _, _, losses) = document(&positive, Encoding::Json, None).unwrap();
        assert_eq!(
            feature(&output, "Sketch2")["plane"]["name"],
            "F2:top#[F4:split:+]"
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::SolidcraftLossCode::SplitSideInferred.kind()
        );
        assert_eq!(
            losses[0].message,
            "the split side was inferred from the saved witness point"
        );
        assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Info);

        let negative = split_plate(
            split_name("SplitFace1", None, Some(1)),
            Some(witness_at([20.0, 5.0, 10.0])),
        );
        let (output, _, _, _, _) = document(&negative, Encoding::Json, None).unwrap();
        assert_eq!(
            feature(&output, "Sketch2")["plane"]["name"],
            "F2:top#[F4:split:-]"
        );
    }

    #[test]
    fn split_side_inference_refuses_without_a_decisive_witness() {
        let on_plane = split_plate(
            split_name("SplitFace1", None, Some(1)),
            Some(witness_at([20.0, 10.0, 10.0])),
        );
        assert!(
            refusal(document(&on_plane, Encoding::Json, None)).contains("on the splitting plane")
        );

        let missing = split_plate(split_name("SplitFace1", None, Some(1)), None);
        assert!(refusal(document(&missing, Encoding::Json, None)).contains("no witness point"));

        let frame_only = Witness {
            frame: Some(FrameValue {
                origin: point3(20.0, 25.0, 10.0),
                x_axis: UnitVector3::X_AXIS,
                y_axis: UnitVector3::Y_AXIS,
                z_axis: UnitVector3::Z_AXIS,
            }),
            ..Witness::default()
        };
        let from_frame = split_plate(split_name("SplitFace1", None, Some(1)), Some(frame_only));
        assert!(refusal(document(&from_frame, Encoding::Json, None)).contains("no witness point"));

        let unstated = split_plate(
            split_name("SplitFace1", None, None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        assert!(
            refusal(document(&unstated, Encoding::Json, None)).contains("split side is not stated")
        );

        let missing_split = split_plate(
            split_name("Missing", Some(SplitSide::Positive), None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        assert!(refusal(document(&missing_split, Encoding::Json, None))
            .contains("split that was not written"));
    }

    #[test]
    fn unsupported_splits_are_refused() {
        let mut ir = split_plate(
            split_name("SplitFace1", Some(SplitSide::Positive), None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        let FeatureOperation::Split(split) =
            &mut design::feature(&mut ir, "SplitFace1").definition.operation
        else {
            panic!("split");
        };
        let SplitMode::ByTools { kept, .. } = &mut split.mode else {
            panic!("by tools");
        };
        *kept = Some(Kept::All {
            form: Some(PieceForm::Bodies),
        });
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("face pieces"));

        let mut ir = design::cube();
        design::push_feature(
            &mut ir,
            "Split",
            FeatureOperation::Split(Box::new(Split {
                mode: SplitMode::Mutual {
                    elements: Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(Members::new(Vec::<Picked>::new()).unwrap()),
                        native: None,
                    },
                    kept: None,
                },
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
        );
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("not a split by tools"));
    }

    fn along(axis: UnitVector3) -> Construction<kinds::Direction> {
        Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(axis),
            resolved_in: BTreeMap::new(),
        }
    }

    fn rectangular(seed: &str, count: Dimension<u32>, pitch: f64) -> FeatureOperation {
        use cadmpeg_ir::design::ops::body::{
            Pattern, PatternInstances, PatternMethod, PatternSeeds,
        };
        FeatureOperation::Pattern(Box::new(Pattern {
            seeds: PatternSeeds::Features {
                features: design::picked(PickTarget::FeatureResult(design::feature_id(seed))),
                method: Some(PatternMethod::Identical),
            },
            layout: x_layout(
                count,
                Dimension::Literal(Length::new(pitch).expect("pitch")),
            ),
            instances: PatternInstances::Implicit(Vec::new()),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    }

    /// A one-run linear layout along X with `count` instances at `pitch`.
    fn x_layout(
        count: Dimension<u32>,
        pitch: Dimension<Length>,
    ) -> cadmpeg_ir::design::ops::shared::PatternLayout {
        use cadmpeg_ir::design::ops::shared::{
            LinearLayout, LinearRun, PatternLayout, PatternRun, Spacing,
        };
        PatternLayout::Linear(LinearLayout {
            first: LinearRun {
                direction: along(UnitVector3::X_AXIS),
                run: PatternRun {
                    spacing: Spacing::Pitch {
                        count: Some(count),
                        pitch: Some(pitch),
                    },
                    sides: None,
                    seed: None,
                    increments: Vec::new(),
                },
            },
            second: None,
            seed_only: None,
        })
    }

    fn translate(seed: &str) -> FeatureOperation {
        use cadmpeg_ir::design::ops::body::{
            TransformBodies, TransformMode, TransformStep, Transformation,
        };
        FeatureOperation::TransformBodies(Box::new(TransformBodies {
            bodies: design::picked(PickTarget::FeatureResult(design::feature_id(seed))),
            transformation: Transformation {
                steps: vec![TransformStep::Components {
                    frame: None,
                    delta: [
                        Some(Dimension::Literal(Length::new(30.0).expect("x"))),
                        Some(Dimension::Literal(Length::new(0.0).expect("y"))),
                        Some(Dimension::Literal(Length::new(0.0).expect("z"))),
                    ],
                }],
                resolved: None,
            },
            mode: Some(TransformMode::Move),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    }

    fn cut_of(ir: &mut CadIr, name: &str, sketch: &str, seed: &str, depth: f64) {
        let cut = design::extrusion(
            design::sketch_id(sketch),
            Boolean::Apply {
                op: BooleanOp::Cut,
                targets: Some(Targets::Selected(design::picked(
                    PickTarget::FeatureResult(design::feature_id(seed)),
                ))),
            },
            depth,
        );
        design::push_feature(ir, name, FeatureOperation::Extrude(Box::new(cut)));
    }

    fn blind_cut_plate() -> CadIr {
        let mut ir = split_plate(
            split_name("SplitFace1", Some(SplitSide::Positive), None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        let cut = design::extrude(&mut ir, "Cut1");
        cut.output.boolean = Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(design::picked(
                PickTarget::FeatureResult(design::feature_id("Extrude1")),
            ))),
        });
        cut.span = Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Length::new(4.0).expect("depth"),
            ))),
        });
        ir
    }

    fn names_of(document: &Value) -> Vec<&str> {
        document["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|feature| feature["name"].as_str().unwrap())
            .collect()
    }

    fn assert_native(document: &Value, count: usize) {
        let features = document["features"].as_array().unwrap();
        assert_eq!(features.len(), count);
        assert!(features.iter().all(|feature| feature["type"] != "import"));
    }

    fn eval_cli(name: &str, document: &Value) -> Option<Value> {
        eval_bytes(name, &serde_json::to_vec(document).unwrap())
    }

    fn eval_bytes(name: &str, bytes: &[u8]) -> Option<Value> {
        let cli = solidcraft_cli()?;
        let (report, _) = run_eval(&cli, name, bytes);
        let parsed: Value = cadmpeg_core::serde_erase::json::from_slice(&report).unwrap();
        for item in parsed["timeline"].as_array().expect("timeline") {
            assert!(item["error"].is_null(), "{item}");
            assert_eq!(item["rolled_back"], false, "{item}");
        }
        Some(parsed)
    }

    #[test]
    fn body_after_a_cut_pattern_is_a_native_feature() {
        let mut ir = blind_cut_plate();
        design::push_feature(
            &mut ir,
            "Pattern1",
            rectangular("Cut1", Dimension::Literal(2), 15.0),
        );
        design::push_sketch(
            &mut ir,
            "Sketch3",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[100.0, 0.0], [108.0, 0.0], [108.0, 8.0], [100.0, 8.0]]),
        );
        design::push_extrusion(&mut ir, "Extrude2", "Sketch3", Boolean::NewBody, 8.0);
        let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(!imported);
        assert!(losses.iter().all(|loss| {
            loss.code != crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
        }));
        assert_native(&output, 9);
        assert_eq!(
            names_of(&output),
            [
                "Sketch1",
                "Extrude1",
                "SplitPlane",
                "SplitFace1",
                "Sketch2",
                "Cut1",
                "Pattern1",
                "Sketch3",
                "Extrude2"
            ]
        );
        assert_eq!(feature(&output, "Cut1")["targets"], json!(["Body1"]));
        assert_eq!(feature(&output, "Pattern1")["features"], json!([6]));
        assert_eq!(feature(&output, "Extrude2")["operation"], "new_body");
        if let Some(report) = eval_cli("authored-chain", &output) {
            assert_eq!(report["bodies"].as_array().unwrap().len(), 2);
        }
    }

    fn extend_tool_setting(
    ) -> BTreeMap<cadmpeg_ir::design::names::CodecName, cadmpeg_ir::design::options::NativeOption>
    {
        BTreeMap::from([(
            cadmpeg_ir::codec_name!("f3d:extend_splitting_tool"),
            cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(true)),
        )])
    }

    fn inactive_second() -> cadmpeg_ir::design::ops::shared::LinearRun {
        use cadmpeg_ir::design::ops::shared::{PatternRun, Spacing};
        cadmpeg_ir::design::ops::shared::LinearRun {
            direction: Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            },
            run: PatternRun {
                spacing: Spacing::Pitch {
                    count: Some(Dimension::Literal(1)),
                    pitch: Some(Dimension::Literal(Length::ZERO)),
                },
                sides: None,
                seed: None,
                increments: Vec::new(),
            },
        }
    }

    #[test]
    fn an_f3d_extend_setting_does_not_refuse_a_plane_split() {
        let mut ir = split_plate(
            split_name("SplitFace1", Some(SplitSide::Positive), None),
            Some(witness_at([20.0, 25.0, 10.0])),
        );
        let FeatureOperation::Split(split) =
            &mut design::feature(&mut ir, "SplitFace1").definition.operation
        else {
            panic!("split");
        };
        split.source_settings = extend_tool_setting();
        let (output, _, _, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(losses.is_empty());
        assert_eq!(
            feature(&output, "Sketch2")["plane"]["name"],
            "F2:top#[F4:split:+]"
        );
    }

    #[test]
    fn a_false_seed_only_and_an_inactive_axis_write_one_direction() {
        use cadmpeg_ir::design::ops::shared::PatternLayout;
        let mut ir = blind_cut_plate();
        let mut operation = rectangular("Cut1", Dimension::Literal(2), 15.0);
        let FeatureOperation::Pattern(pattern) = &mut operation else {
            panic!("pattern");
        };
        let PatternLayout::Linear(layout) = &mut pattern.layout else {
            panic!("linear");
        };
        layout.seed_only = Some(Dimension::Literal(false));
        layout.second = Some(inactive_second());
        design::push_feature(&mut ir, "Pattern1", operation);
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        let pattern = &feature(&output, "Pattern1")["pattern"];
        assert_eq!(pattern["dir1"], json!([1.0, 0.0, 0.0]));
        assert_eq!(pattern["count1"], "2");
        assert!(pattern.get("dir2").is_none());
    }

    #[test]
    fn a_feature_seed_native_name_still_writes_the_pattern() {
        use cadmpeg_ir::design::ops::body::PatternSeeds;
        let mut ir = blind_cut_plate();
        let mut operation = rectangular("Cut1", Dimension::Literal(2), 15.0);
        let FeatureOperation::Pattern(pattern) = &mut operation else {
            panic!("pattern");
        };
        let PatternSeeds::Features { features, .. } = &mut pattern.seeds else {
            panic!("seeds");
        };
        let Picks::Named(picks) = &mut features.picks else {
            panic!("picks");
        };
        let mut items = picks.clone().into_vec();
        items[0].native = Some(f3d_native(9));
        features.picks = Picks::Named(Members::new(items).unwrap());
        design::push_feature(&mut ir, "Pattern1", operation);
        let (output, _, _, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert_eq!(feature(&output, "Pattern1")["features"], json!([6]));
    }

    #[test]
    fn a_true_seed_only_and_an_empty_pattern_stay_refused() {
        use cadmpeg_ir::design::ops::shared::PatternLayout;
        let mut ir = blind_cut_plate();
        let mut operation = rectangular("Cut1", Dimension::Literal(2), 15.0);
        let FeatureOperation::Pattern(pattern) = &mut operation else {
            panic!("pattern");
        };
        let PatternLayout::Linear(layout) = &mut pattern.layout else {
            panic!("linear");
        };
        layout.second = Some(layout.first.clone());
        layout.seed_only = Some(Dimension::Literal(true));
        design::push_feature(&mut ir, "Pattern1", operation);
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("unsupported"));

        let mut ir = blind_cut_plate();
        let mut operation = rectangular("Cut1", Dimension::Literal(1), 0.0);
        let FeatureOperation::Pattern(pattern) = &mut operation else {
            panic!("pattern");
        };
        let PatternLayout::Linear(layout) = &mut pattern.layout else {
            panic!("linear");
        };
        layout.first.direction.resolved = None;
        layout.first.run.spacing = cadmpeg_ir::design::ops::shared::Spacing::Pitch {
            count: Some(Dimension::Literal(1)),
            pitch: Some(Dimension::Literal(Length::ZERO)),
        };
        design::push_feature(&mut ir, "Pattern1", operation);
        assert!(refusal(document(&ir, Encoding::Json, None)).contains("unsupported"));
    }

    #[test]
    fn body_built_and_cut_after_a_move_stays_native() {
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch1",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]),
        );
        design::push_extrusion(&mut ir, "Extrude1", "Sketch1", Boolean::NewBody, 10.0);
        design::push_feature(&mut ir, "Move1", translate("Extrude1"));
        design::push_sketch(
            &mut ir,
            "Sketch2",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[100.0, 0.0], [108.0, 0.0], [108.0, 8.0], [100.0, 8.0]]),
        );
        design::push_extrusion(&mut ir, "Extrude2", "Sketch2", Boolean::NewBody, 8.0);
        design::push_sketch(
            &mut ir,
            "Sketch3",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[101.0, 1.0], [103.0, 1.0], [103.0, 3.0], [101.0, 3.0]]),
        );
        cut_of(&mut ir, "Cut2", "Sketch3", "Extrude2", 2.0);
        let (output, _, imported, _, _) = document(&ir, Encoding::Json, None).unwrap();
        assert!(!imported);
        assert_native(&output, 7);
        assert_eq!(
            names_of(&output),
            ["Sketch1", "Extrude1", "Move1", "Sketch2", "Extrude2", "Sketch3", "Cut2"]
        );
        assert_eq!(feature(&output, "Move1")["type"], "move");
        assert_eq!(feature(&output, "Move1")["bodies"], json!(["Body1"]));
        assert_eq!(feature(&output, "Extrude2")["operation"], "new_body");
        assert_eq!(feature(&output, "Cut2")["targets"], json!(["Body2"]));
        if let Some(report) = eval_cli("move-then-body", &output) {
            assert_eq!(report["bodies"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn a_later_edit_of_a_patterned_or_moved_body_is_refused() {
        let mut patterned = blind_cut_plate();
        design::push_feature(
            &mut patterned,
            "Pattern1",
            rectangular("Cut1", Dimension::Literal(2), 15.0),
        );
        design::push_sketch(
            &mut patterned,
            "Sketch3",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[100.0, 0.0], [104.0, 0.0], [104.0, 4.0], [100.0, 4.0]]),
        );
        cut_of(&mut patterned, "Cut2", "Sketch3", "Extrude1", 2.0);
        let patterned = refusal(document(&patterned, Encoding::Json, None));
        assert!(patterned.contains("Body1"), "{patterned}");
        assert!(patterned.contains("unavailable"), "{patterned}");

        let mut moved = design::cube();
        design::push_sketch(
            &mut moved,
            "Sketch1",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]),
        );
        design::push_extrusion(&mut moved, "Extrude1", "Sketch1", Boolean::NewBody, 8.0);
        design::push_feature(&mut moved, "Move1", translate("Extrude1"));
        design::push_sketch(
            &mut moved,
            "Sketch2",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]]),
        );
        cut_of(&mut moved, "Cut2", "Sketch2", "Extrude1", 2.0);
        let moved = refusal(document(&moved, Encoding::Json, None));
        assert!(moved.contains("Body1"), "{moved}");
        assert!(moved.contains("unavailable"), "{moved}");
    }

    #[test]
    fn a_new_body_after_a_pattern_of_a_new_body_is_refused() {
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch1",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
        );
        design::push_extrusion(&mut ir, "Boss", "Sketch1", Boolean::NewBody, 5.0);
        let copies = design::push_length::<u32>(&mut ir, "Pattern1", "copies", 3.0);
        design::push_feature(&mut ir, "Pattern1", rectangular("Boss", copies, 20.0));
        design::push_sketch(
            &mut ir,
            "Sketch2",
            design::frame(UnitVector3::Z_AXIS),
            design::polygon(&[[100.0, 0.0], [110.0, 0.0], [110.0, 10.0], [100.0, 10.0]]),
        );
        design::push_extrusion(&mut ir, "Boss2", "Sketch2", Boolean::NewBody, 5.0);
        let reason = refusal(document(&ir, Encoding::Json, None));
        assert!(reason.contains("body counter is unavailable"), "{reason}");
    }

    #[test]
    fn an_unstated_edge_set_after_a_refused_feature_does_not_fail_the_export() {
        // The first feature has no serializer and the stored state follows it.
        // A cut there leaves the fillet, whose edge set nothing states.
        let mut ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
        ir.design.features.truncate(1);
        let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
            &mut ir.design.containers[0]
        else {
            panic!()
        };
        members.truncate(1);
        let edge = ir.geometry.edges[0].id.to_string();
        let fillet: FeatureOperation = cadmpeg_core::serde_erase::json::from_value(json!({
            "kind": "fillet",
            "value": {
                "sets": [{
                    "kind": "edges",
                    "edges": {"at": {"kind": "input"}, "picks": {"kind": "rule", "value": {
                        "terms": [{
                            "rule": {"kind": "native", "value": "f3d:operand_group"},
                            "seeds": [{
                                "target": {"kind": "native", "value": {}},
                                "resolved": [{"kind": "edge", "value": edge}]
                            }]
                        }],
                        "excluded": []
                    }}},
                    "section": {"size": {"kind": "radius",
                        "value": {"kind": "literal", "value": 1.0}}},
                    "hold": [null, null]
                }],
                "controls": {"corners": [], "limits": [], "transitions": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap();
        design::push_feature(&mut ir, "Fillet", fillet);
        ir.design.scopes[0].current.clear();
        let (output, _, imported, _, losses) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert!(imported);
        assert_eq!(output["features"][1]["type"], "fillet");
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterSelectionPartial.kind()
        }));
    }

    #[test]
    fn step_fallback_names_the_feature_that_forced_the_import() {
        use cadmpeg_ir::codec::write::Encoder;
        let ir = crate::integration_tests::sketch_writer::dependency_cut_ir();
        let (output, _, imported, _, losses) = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert!(imported);
        assert_eq!(output["features"][0]["type"], "import");
        let trigger = ir.design.features[0].id.to_string();
        let loss = losses
            .iter()
            .find(|loss| {
                loss.code == crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
            })
            .expect("fallback loss");
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
        let message = &loss.message;
        assert!(message.contains(&trigger), "{message}");
        assert!(message.contains("name Base"), "{message}");
        assert!(message.contains("Native:"), "{message}");
        assert!(message.contains("not implemented yet:"), "{message}");
        assert!(message.contains("has no serializer"), "{message}");
        assert!(message.contains("cut boundary 1"), "{message}");
        assert!(message.contains("frozen feature ids"), "{message}");
        assert!(message.contains("Import1"), "{message}");
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, None).with_target(
                cadmpeg_ir::codec::write::target::TargetRequest::Explicit("solidcraft:json-v87"),
            ))
            .unwrap();
        assert!(plan.report().losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterHistoryStepFallback.kind()
                && loss.message.contains(&trigger)
                && loss.message.contains("Base")
        }));
    }

    mod assembly_unlock;
    mod lowering;
    mod native_unlock;
    mod profile_correctness;
    mod split_face_pattern;
    mod stale_import;
    mod stored_base;
}
