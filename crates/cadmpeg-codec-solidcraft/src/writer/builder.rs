// SPDX-License-Identifier: Apache-2.0
//! Source-less generation: a `solidcraft/87` design written from the neutral
//! model alone.
//!
//! The builder writes design parameters, supported planar sketches, extrudes,
//! and primitive features in timeline order. A model without history uses a
//! STEP import. A stored base feature writes a STEP import of the bodies it
//! held before later features changed them. `SolidCraft` evaluates the history
//! on open and rebuilds the cache. Feature dimensions preserve parameter bindings.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI};
use std::rc::Rc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::ErasedSerialize;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption, DesignArenaDispositions,
    EncodeInput, ExportBody, ListedExportLoss, NativeDispositions, ProcessArenaDispositions,
    WritePath,
};
use cadmpeg_ir::design::construction::{ConstructionInput, ScalarDimension};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{BesideOperation, Feature, FeatureOperation, TimelineMarker};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::body::Retention;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::ops::shared::{JointKind, RadialDimension, ToolDisposition};
use cadmpeg_ir::design::ops::swept::PrimitiveShape;
use cadmpeg_ir::design::options::{Boolean, NativeOption, NativeOptions, Targets};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::queries::history::DependencyNode;
use cadmpeg_ir::queries::state_view::{EvaluationResolver, ResolvedState};
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus, LoweringReport};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::string_values::{string_values, strings_in};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_lower::freeze::{current_is_after, Boundary, Effect, FreezeCut, Step, Timeline};
use cadmpeg_lower::lowering::lowering_report;
use serde_json::{Map, Value};
use zip::CompressionMethod;

use super::assembly::AssemblyPlan;
use super::lower::{LoweredDesign, LoweredFeature, Order, PartialSets};
use crate::dialect::{CURRENT_FORMAT, FORMAT_87};
use crate::history::is_full_turn;
use crate::loss::SolidcraftLossCode;
use crate::package::CONTAINER_FORMAT;

const ROUNDING: f64 = 1.0e-9;
const DEFAULT_NAME: &str = "Design";
const IMPORT_NAME: &str = "Import1";
static NO_OPTIONS: NativeOptions = NativeOptions::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    Container,
    Json,
    /// A container of design format 87.
    Container87,
    /// A plain document of design format 87.
    Json87,
}

impl Encoding {
    /// Whether the design is a plain JSON document.
    pub(super) fn is_json(self) -> bool {
        matches!(self, Self::Json | Self::Json87)
    }

    /// The design format of the document.
    pub(super) fn format(self) -> u32 {
        match self {
            Self::Container | Self::Json => CURRENT_FORMAT,
            Self::Container87 | Self::Json87 => FORMAT_87,
        }
    }
}

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

/// The design format of the document that the writer makes from `ir`. A
/// design that comes from a `SolidCraft` document of a format between 87 and
/// the current one keeps that format, because the names of its faces and
/// edges have the meaning of that format.
fn design_format(ir: &CadIr, encoding: Encoding) -> u32 {
    let current = encoding.format();
    let stated = (ir.source.iter())
        .flat_map(|source| &source.attributes)
        .find(|(name, _)| name.as_str() == crate::decode::ATTRIBUTE_DESIGN_FORMAT)
        .and_then(|(_, format)| format.parse::<u32>().ok());
    match stated {
        Some(stated) if current == CURRENT_FORMAT && stated > FORMAT_87 && stated < current => {
            stated
        }
        _ => current,
    }
}

fn operation_kind(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Native { kind, .. } => format!("Native:{}", kind.as_str()),
        FeatureOperation::Unresolved { family, .. } => format!("Unresolved:{family:?}"),
        other => other.variant_name(),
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
    (value - target).abs() <= ROUNDING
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

/// Gives `record` the fields of the source record that the operation keeps
/// as source settings and that the writer did not state. A generated field
/// stands, because the operation can have another value than the source.
fn restore_settings(record: &mut Value, operation: &FeatureOperation) {
    let settings = match operation {
        FeatureOperation::Fillet(fillet) => &fillet.source_settings,
        FeatureOperation::Chamfer(chamfer) => &chamfer.source_settings,
        FeatureOperation::Extrude(extrude) => &extrude.source_settings,
        _ => return,
    };
    let Some(fields) = record.as_object_mut() else {
        return;
    };
    for (name, option) in settings {
        let Some(name) = name.as_str().strip_prefix("solidcraft:") else {
            continue;
        };
        if fields.contains_key(name) || name == crate::history::make::TANGENT_CHAIN {
            continue;
        }
        if let Some(value) = source_field(option) {
            fields.insert(name.to_owned(), value);
        }
    }
}

/// The field of a source record that the decoder keeps as `option`.
fn source_field(option: &NativeOption) -> Option<Value> {
    Some(match option {
        NativeOption::Bool(Dimension::Literal(flag)) => json!(flag),
        NativeOption::Integer(Dimension::Literal(integer)) => json!(integer),
        NativeOption::Real(Dimension::Literal(real)) => json!(real.get()),
        NativeOption::Text(Dimension::Literal(text)) => {
            match serde_json::from_str::<Value>(text.as_str()) {
                Ok(held @ (Value::Array(_) | Value::Object(_))) => held,
                _ => json!(text.as_str()),
            }
        }
        NativeOption::Blank(text) => json!(String::from(text.clone())),
        _ => return None,
    })
}

/// The feature types whose record neither makes nor removes a body. The
/// writer states the record of such a feature again, because the bodies that
/// the later features name stay as the writer counts them.
const KEEPS_BODIES: &[&str] = &[
    "chamfer",
    "draft",
    "fillet",
    "hole",
    "offset_face",
    "shell",
    "thread",
];

/// The feature type of a rib and of a web, which is a rib that states `web`.
/// The wall joins the body that it meets, or it is a body whose name the
/// record states. The writer states the record again in the two cases,
/// because the names of the later bodies stay as the design states them.
const WALL: &str = "rib";

/// The type of the record that `neutral` is, when a `SolidCraft` design
/// stated the record and the writer can state it again.
fn replayed_type(lineage: &super::lower::Lineage, neutral: &Feature) -> Option<&'static str> {
    let FeatureOperation::Native { kind, .. } = &neutral.definition.operation else {
        return None;
    };
    let kind = kind.as_str().strip_prefix("solidcraft:")?;
    lineage.keeps_source_names.then_some(())?;
    KEEPS_BODIES
        .iter()
        .chain([&WALL])
        .find(|known| **known == kind)
        .copied()
}

/// The record of a feature that a `SolidCraft` design stated and that has no
/// neutral operation. The record has the fields of the source record, which
/// the decoder keeps as the native options of the operation. A field names a
/// feature by its id and a parameter by its name, so the writer states the
/// record only where the document keeps both.
fn replayed(
    lineage: &super::lower::Lineage,
    neutral: &Feature,
    id: u64,
    suppressed: bool,
) -> Option<Value> {
    replayed_type(lineage, neutral)?;
    let FeatureOperation::Native {
        kind,
        native_options,
        ..
    } = &neutral.definition.operation
    else {
        return None;
    };
    let kind = kind.as_str().strip_prefix("solidcraft:")?;
    let mut fields = Map::new();
    for (name, option) in native_options {
        let name = name.as_str().strip_prefix("solidcraft:")?;
        fields.insert(name.to_owned(), source_field(option)?);
    }
    fields.insert("id".to_owned(), json!(id));
    if let Some(name) = neutral.name.as_deref() {
        fields.insert("name".to_owned(), json!(name));
    }
    fields.insert("suppressed".to_owned(), json!(suppressed));
    fields.insert("type".to_owned(), json!(kind));
    Some(Value::Object(fields))
}

fn feature(
    lineage: &super::lower::Lineage,
    neutral: &Feature,
    id: u64,
    index: usize,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let names = &lineage.parameters;
    let name = neutral.name.as_deref();
    let label = name.map_or_else(|| format!("feature {index}"), str::to_owned);
    if let Some(record) = replayed(lineage, neutral, id, suppressed) {
        return Ok(record);
    }
    let FeatureOperation::Primitive(primitive) = &neutral.definition.operation else {
        return Err(refuse(format!("{label} has no serializer")));
    };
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
        (
            "operation".to_owned(),
            json!(super::extrude::operation(
                primitive.output.boolean.as_ref()
            )?),
        ),
    ]);
    let angle_ok =
        |value: Option<&Dimension<cadmpeg_ir::scalar::Angle>>, expected: Option<f64>| match value {
            None => Ok(true),
            Some(Dimension::Literal(value)) => {
                Ok(expected.map_or_else(|| is_full_turn(value.get()), |e| near(value.get(), e)))
            }
            Some(_) => Err(refuse("a primitive has a parameterized angular range")),
        };
    let lat_ok = |latitudes: Option<&[Option<Dimension<cadmpeg_ir::scalar::Angle>>; 2]>,
                  lo,
                  hi|
     -> Result<bool, CodecError> {
        let Some([low, high]) = latitudes else {
            return Ok(true);
        };
        Ok(angle_ok(low.as_ref(), Some(lo))? && angle_ok(high.as_ref(), Some(hi))?)
    };
    let partial = || {
        refuse(format!(
            "{label} is a partial {kind}, which has no serializer"
        ))
    };
    let mut insert_axis_and_height =
        |height: Option<&Dimension<cadmpeg_ir::scalar::PositiveLength>>,
         angle: Option<&Dimension<cadmpeg_ir::scalar::Angle>>|
         -> Result<(), CodecError> {
            if !angle_ok(angle, None)? {
                return Err(partial());
            }
            fields.insert("base".into(), point(origin));
            fields.insert("axis".into(), point(z));
            let height = super::expr::dimension(
                height,
                names,
                cadmpeg_ir::scalar::PositiveLength::get,
                " mm",
            )?;
            fields.insert("height".into(), Value::String(height));
            Ok(())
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
            insert_axis_and_height(height.as_ref(), angle.as_ref())?;
            let r = radius_expression(r.as_ref(), names, cadmpeg_ir::scalar::PositiveLength::get)?;
            fields.insert("radius".into(), Value::String(r));
        }
        PrimitiveShape::Cone {
            radii,
            height,
            angle,
        } => {
            insert_axis_and_height(height.as_ref(), angle.as_ref())?;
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
            if !(lat_ok(latitudes.as_ref(), -FRAC_PI_2, FRAC_PI_2)?
                && angle_ok(longitude.as_ref(), None)?)
            {
                return Err(partial());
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
            if !(lat_ok(latitudes.as_ref(), -PI, PI)? && angle_ok(longitude.as_ref(), None)?) {
                return Err(partial());
            }
            if !upright {
                return Err(refuse(format!(
                    "{label} is a tilted torus, which has no serializer"
                )));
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
    let mut record = Value::Object(fields);
    super::extrude::set_targets(&mut record, lineage, primitive.output.boolean.as_ref())?;
    Ok(record)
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
        FeatureOperation::MirrorComponents(mirror) => {
            let placed_right_handed = |id: &OccurrenceId| {
                let mut occurrences = ir.model.occurrences.iter();
                occurrences
                    .find(|occurrence| &occurrence.id == id)
                    .and_then(|occurrence| occurrence.transform?.orientation())
                    .is_some_and(|sign| sign > 0.0)
            };
            return Ok(mirror.native_options.is_empty()
                && !mirror.results.is_empty()
                && mirror.results.iter().all(|result| {
                    assembly.occurrences.contains_key(&result.occurrence)
                        && placed_right_handed(&result.occurrence)
                })
                && !item.suppressed
                && !item.rolled_back
                && item.feature.placement.is_none()
                && item.feature.driven_by.is_none()
                && item.feature.definition.assembly.is_none());
        }
        FeatureOperation::Native {
            marker: Some(marker),
            ..
        } => match marker {
            TimelineMarker::ReferenceImage
            | TimelineMarker::Weldment
            | TimelineMarker::BodyExport => return Ok(true),
            TimelineMarker::ComponentCreation => {
                !assembly.component_records.is_empty() || !assembly.omitted_components.is_empty()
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
        },
        _ => return Ok(false),
    };
    if !represented || item.suppressed || item.rolled_back || is_partial(&item.feature) {
        return Err(refuse(format!(
            "feature {} ({}) has unsupported timeline state",
            item.feature.id,
            operation_kind(&item.feature.definition.operation)
        )));
    }
    Ok(true)
}

/// Whether `feature` does not state all operands of its operation, or
/// states a placement, a driving feature or an assembly context, for which
/// no record has a place.
fn is_partial(feature: &Feature) -> bool {
    feature
        .beside_operation(&feature.definition)
        .any(|beside| match beside {
            BesideOperation::Unstated
            | BesideOperation::Placement
            | BesideOperation::DrivenBy
            | BesideOperation::Assembly => true,
            BesideOperation::Refine(_) | BesideOperation::FuzzyTolerance(_) => false,
        })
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
        lowered.lineage.leave_out(id);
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

fn changes_bodies(item: &LoweredFeature) -> bool {
    !item.suppressed && !item.rolled_back && !makes_no_body(&item.feature.definition.operation)
}

struct OmittedBodies<'a> {
    omitted: BTreeSet<&'a str>,
    written: BTreeSet<&'a str>,
}

impl<'a> OmittedBodies<'a> {
    /// What the features `features` and the products that are not `written`
    /// make, and what the rest makes.
    fn new(
        ir: &'a CadIr,
        writes: impl Fn(&cadmpeg_ir::products::ProductDefinition) -> bool,
        features: &BTreeSet<FeatureId>,
    ) -> Self {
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
            if writes(product) {
                written.extend(names);
            } else {
                omitted.extend(names);
            }
        }
        Self { omitted, written }
    }

    fn hold<O: MemberOrder>(&self, selection: &Selection<O>) -> Result<bool, CodecError> {
        let Picks::Named(picks) = &selection.picks else {
            return Ok(false);
        };
        for pick in picks.as_slice() {
            let target =
                (!matches!(pick.target, PickTarget::Native { .. })).then_some(&pick.target);
            let (mut omitted, mut written) = (false, false);
            string_values(&(target, &pick.resolved), &mut |id| {
                omitted |= self.omitted.contains(id);
                written |= self.written.contains(id);
            })?;
            if !omitted || written {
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

    fn confine(&self, operation: &FeatureOperation) -> Result<bool, CodecError> {
        let kept_tools =
            |after: Option<&ToolDisposition>| matches!(after, Some(ToolDisposition::Kept));
        match operation {
            FeatureOperation::Stored { .. } => Ok(true),
            FeatureOperation::Extrude(_)
            | FeatureOperation::Revolve(_)
            | FeatureOperation::Sweep(_)
            | FeatureOperation::HelicalSweep(_)
            | FeatureOperation::Primitive(_)
            | FeatureOperation::Loft(_)
            | FeatureOperation::ImplicitSweep(_)
            | FeatureOperation::Rib(_)
            | FeatureOperation::Thicken(_) => match operation.boolean() {
                cadmpeg_ir::design::feature::BooleanField::Stated(boolean) => {
                    self.hold_boolean(Some(boolean))
                }
                _ => Ok(false),
            },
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

/// The sentence that names the options of an omitted marker.
fn discarded_options(options: &NativeOptions) -> String {
    if options.is_empty() {
        return String::new();
    }
    let names: Vec<_> = options
        .keys()
        .map(cadmpeg_ir::design::names::CodecName::as_str)
        .collect();
    format!(
        " It also discards the native options {} of the feature.",
        names.join(", ")
    )
}

fn omit_marker(
    item: &LoweredFeature,
    lineage: &mut super::lower::Lineage,
    assembly: &AssemblyPlan,
) {
    let id = &item.feature.id;
    lineage.leave_out(id);
    let unwritten = match &item.feature.definition.operation {
        FeatureOperation::Native { native_options, .. } => native_options.clone(),
        _ => NativeOptions::new(),
    };
    let options = discarded_options(&unwritten);
    let loss = match &item.feature.definition.operation {
        FeatureOperation::Spreadsheet(sheet) => SolidcraftLossCode::WriterSpreadsheetLayoutOmitted
            .note(format!(
                "The writer keeps the cells of spreadsheet {sheet} as parameters and omits the layout of feature {id}."
            )),
        FeatureOperation::MirrorComponents(_) => SolidcraftLossCode::WriterAssemblyMarkerOmitted
            .note(format!(
                "The assembly records replace feature {id} (MirrorComponents). They state the placement of each copy and omit the mirrored components and the plane."
            )),
        FeatureOperation::Native { kind, marker: Some(marker), .. } => match marker {
            TimelineMarker::ReferenceImage => SolidcraftLossCode::WriterPresentationFeatureOmitted.note(format!(
                "The writer omits feature {id}. The operation {kind} is a reference image.{options}"
            )),
            TimelineMarker::PositionCapture if assembly.occurrences.is_empty() => SolidcraftLossCode::WriterPositionHistoryBaked.note(format!(
                "The writer omits feature {id} ({kind}). Every occurrence is left out.{options}"
            )),
            TimelineMarker::PositionCapture => SolidcraftLossCode::WriterPositionHistoryBaked.note(format!(
                "The writer omits feature {id} ({kind}). It keeps the final occurrence transforms and discards the position history.{options}"
            )),
            TimelineMarker::ComponentCreation if assembly.component_records.is_empty() => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). Every component is left out.{options}"
            )),
            TimelineMarker::Grounding if !assembly.has_grounded_occurrence => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). Every grounded occurrence is left out.{options}"
            )),
            TimelineMarker::Grounding => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). The assembly records state the grounding that the design gives each written occurrence, and no other.{options}"
            )),
            TimelineMarker::ComponentCreation => SolidcraftLossCode::WriterAssemblyMarkerOmitted.note(format!(
                "The assembly records replace feature {id} ({kind}).{options}"
            )),
            TimelineMarker::Weldment => SolidcraftLossCode::WriterProductMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). It marks a weldment, and the target groups no bodies into cut lists.{options}"
            )),
            TimelineMarker::BodyExport => SolidcraftLossCode::WriterProductMarkerOmitted.note(format!(
                "The writer omits feature {id} ({kind}). It writes bodies to files of their own and changes none of them.{options}"
            )),
        },
        _ => return,
    };
    let names = unwritten
        .keys()
        .map(cadmpeg_ir::design::names::CodecName::as_str);
    let loss = loss.with_entity(id.as_str()).with_fields(names);
    lineage.losses.borrow_mut().push(loss);
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum HistoryState {
    #[default]
    Written,
    Partial,
    Frozen,
}

#[derive(Default)]
struct Omissions {
    occurrences: bool,
    components: bool,
    sketches: BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    history: HistoryState,
}

struct BuiltDocument {
    document: Value,
    blob: Vec<super::import::Blob>,
    frozen_imports: usize,
    stored_imports: usize,
    feature_outcomes: Option<String>,
    sketches: std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    omissions: Omissions,
    appearances: ArenaDisposition,
    records: super::records::Coverage,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    lowering: LoweringReport,
}

struct SerializedFeatures {
    records: Vec<Value>,
    sources: Vec<FeatureId>,
    blobs: Vec<super::import::Blob>,
    stored_imports: usize,
    body_counts: Vec<BodyCount>,
}

/// The number of bodies that the writer counts after a written feature that
/// makes or changes a body.
struct BodyCount {
    feature: FeatureId,
    bodies: usize,
    /// Whether the feature is of a kind that the writer lets make more bodies
    /// than it counts.
    several: bool,
    /// Whether the bodies that the writer does not count are copies.
    copies: bool,
    /// Whether a later record states a feature that can make or change a body.
    followed: bool,
}

impl BodyCount {
    fn after(feature: &Feature, lineage: &super::lower::Lineage) -> Self {
        let operation = &feature.definition.operation;
        Self {
            copies: matches!(operation, FeatureOperation::Pattern(it) if copies_bodies(it, lineage)),
            feature: feature.id.clone(),
            bodies: lineage.active_bodies.len(),
            several: matches!(
                operation,
                FeatureOperation::Extrude(_)
                    | FeatureOperation::Revolve(_)
                    | FeatureOperation::Sweep(_)
                    | FeatureOperation::Loft(_)
                    | FeatureOperation::HelicalSweep(_)
                    | FeatureOperation::Combine(_)
                    | FeatureOperation::Pattern(_)
            ),
            followed: false,
        }
    }
}

/// Whether `pattern` makes only bodies of their own: each seed is a body or a
/// feature that makes one, and no instance joins its seed. A joined instance
/// that does not touch its seed is a piece of the same body, and the instances
/// of another seed, for example a cut, can part a body.
fn copies_bodies(
    pattern: &cadmpeg_ir::design::ops::body::Pattern,
    lineage: &super::lower::Lineage,
) -> bool {
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    match &pattern.seeds {
        PatternSeeds::Bodies { join, .. } => !join.unwrap_or(false),
        PatternSeeds::Features { features, .. } => match &features.picks {
            Picks::Named(picks) => picks.as_slice().iter().all(|pick| {
                matches!(&pick.target, PickTarget::FeatureResult(seed) if lineage.body_counter.is_maker(seed))
            }),
            _ => false,
        },
        PatternSeeds::Faces(_) => false,
    }
}

#[cfg(test)]
type GeneratedDocument = (
    Value,
    Vec<super::import::Blob>,
    bool,
    std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
);

struct FeatureWrite<'a, 'ir> {
    start: usize,
    omitted: BTreeSet<FeatureId>,
    suppressed: BTreeSet<FeatureId>,
    /// The assembly features that no record states, each with its reason.
    refused: BTreeMap<FeatureId, String>,
    independent: Option<IndependentResults<'a>>,
    failed_at: &'a std::cell::Cell<usize>,
    ctx: &'a DecodeContext<'a>,
    states: &'a RefCell<EvaluationResolver<'ir>>,
    /// The places of the features whose bodies an earlier pass exported.
    exported: &'a RefCell<BTreeSet<usize>>,
    encoding: Encoding,
    exporter: Option<crate::StepExporter>,
}

impl FeatureWrite<'_, '_> {
    fn independent_result(&self, item: &LoweredFeature) -> Option<&IndependentResult<'_>> {
        self.independent.as_ref()?.get(&item.feature.id)
    }

    /// The import that stands for the feature at `index`: the bodies that a
    /// stored feature held, or an independent result without a record.
    fn stored_request<'r>(
        &'r self,
        ir: &'r CadIr,
        scope: Option<&'r ProductDefinitionId>,
        configuration: Option<&'r cadmpeg_ir::design::ids::ConfigurationId>,
        features: &'r [LoweredFeature],
        index: usize,
    ) -> Option<super::stored::StoredRequest<'r>> {
        let item = &features[index];
        let independent = self.independent_result(item);
        let (bodies, tessellations, native_options, name) = match &item.feature.definition.operation
        {
            FeatureOperation::Stored {
                bodies,
                tessellations,
                native_options,
                ..
            } => (
                bodies.as_deref().unwrap_or(&[]),
                tessellations.as_slice(),
                native_options,
                item.feature.name.as_deref().unwrap_or("Import"),
            ),
            _ => {
                let result = independent?;
                (
                    std::slice::from_ref(result.body),
                    &[][..],
                    &NO_OPTIONS,
                    result.import.as_deref()?,
                )
            }
        };
        Some(super::stored::StoredRequest {
            ir,
            scope: match independent {
                Some(_) => item.feature.component.as_ref(),
                None => scope,
            },
            configuration,
            feature_id: &item.feature.id,
            name,
            suppressed: item.suppressed,
            id: item.id,
            bodies,
            tessellations,
            native_options,
            has_later_features: index + 1 < features.len(),
            encoding: self.encoding,
            step_exporter: self.exporter,
        })
    }

    fn freezes_independent(&self, item: &LoweredFeature) -> bool {
        !self.omitted.contains(&item.feature.id)
            && self
                .independent_result(item)
                .is_some_and(|result| result.import.is_some())
    }

    /// Whether the record of `item` states an operation of which the target
    /// makes the result again, and no stored bodies.
    fn makes_result(&self, item: &LoweredFeature) -> bool {
        self.emits_record(item)
            && !matches!(
                item.feature.definition.operation,
                FeatureOperation::Stored { .. }
            )
            && self
                .independent_result(item)
                .is_none_or(|result| result.import.is_none())
    }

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
        let bodies = OmittedBodies::new(ir, |product| assembly.writes(product), &self.suppressed);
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
            && !is_unwritten_datum(item)
            && !matches!(
                item.feature.definition.operation,
                FeatureOperation::Joint(_)
            )
    }
}

/// Whether `item` is a construction axis, point or frame. No feature record
/// states one, and it makes no body.
fn is_unwritten_datum(item: &LoweredFeature) -> bool {
    use cadmpeg_ir::design::ops::datum::DatumElement;
    let FeatureOperation::Datum(datum) = &item.feature.definition.operation else {
        return false;
    };
    !matches!(datum.element, DatumElement::Plane(_))
}

/// The body that `feature` makes in `state`, the state after it: the one that
/// `state` names so, else the only body there that `known` lacks.
fn made_body<'a>(
    state: &'a ResolvedState,
    feature: &FeatureId,
    known: &BTreeMap<BodyId, String>,
) -> Option<&'a BodyId> {
    let named = state
        .names()
        .iter()
        .find_map(|(entity, entry)| match (entity, &entry.name) {
            (
                EntityRef::Body(id),
                Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: maker,
                    ..
                }),
            ) if maker == feature => Some(id),
            _ => None,
        });
    named.or_else(|| {
        let bodies = state.records().bodies.iter().map(|body| &body.id);
        let mut unknown = bodies.filter(|id| !known.contains_key(*id));
        unknown.next().filter(|_| unknown.next().is_none())
    })
}

/// The one body of the current state of `scope` at `position` that `known`
/// does not name. The model holds that state, and no evaluation does.
fn current_body<'a>(
    ir: &'a CadIr,
    scope: &ProductDefinitionId,
    position: &Position,
    known: &BTreeMap<BodyId, String>,
) -> Option<&'a BodyId> {
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|stated| &stated.definition == scope)?;
    let state = scope.current.iter().find(|state| &state.at == position)?;
    let mut unknown = state.bodies.iter().filter(|id| !known.contains_key(*id));
    unknown.next().filter(|_| unknown.next().is_none())
}

fn serialize_features(
    ir: &CadIr,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_, '_>,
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
    let component_of = |item: &LoweredFeature| {
        let id = item.feature.component.as_ref();
        id.and_then(|id| assembly.components.get(id))
            .copied()
            .filter(|&id| id != 0)
    };
    let (features, scope) = (&lowered.features, lowered.scope.as_ref());
    let configuration = lowered.configuration.as_ref();
    let stored_request =
        |index: usize| write.stored_request(ir, scope, configuration, features, index);
    let mut exports = Vec::new();
    let mut blobs = Vec::new();
    let mut stored_imports = 0usize;
    let mut sources = Vec::new();
    let mut body_counts = Vec::<BodyCount>::new();
    let mut records = lowered
        .features
        .iter()
        .enumerate()
        .skip(write.start)
        .filter_map(|(index, item)| {
            if item.rolled_back {
                let total = lowered.lineage.body_total();
                lowered.lineage.live_total.get_or_insert(total);
            }
            if let Some(reason) = write
                .refused
                .get(&item.feature.id)
                .filter(|_| !write.omitted.contains(&item.feature.id))
            {
                write.failed_at.set(index);
                return Some(Err(CodecError::NotImplemented(reason.clone())));
            }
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
                if is_unwritten_datum(item) && !write.omitted.contains(&item.feature.id) {
                    let id = &item.feature.id;
                    lowered.lineage.leave_out(id);
                    let loss = SolidcraftLossCode::WriterDatumOmitted.note(format!(
                        "The writer omits feature {id}. No record states a construction axis, point or frame."
                    ));
                    lowered.lineage.losses.borrow_mut().push(loss);
                }
                return None;
            }
            let source = item.feature.id.clone();
            let mut made_bodies = Vec::new();
            let result = (|| -> Result<Value, CodecError> {
            write.failed_at.set(index);
            if item.in_placed_container {
                return Err(refuse(format!(
                    "a SolidCraft timeline has no placement for the container of feature {}",
                    item.feature.id
                )));
            }
            if write.makes_result(item) {
                let operation = &item.feature.definition.operation;
                for beside in item.feature.beside_operation(&item.feature.definition) {
                    let stated = match beside {
                        // The record of a sketch holds the part that was read.
                        BesideOperation::Unstated
                            if matches!(operation, FeatureOperation::Sketch(_)) =>
                        {
                            continue
                        }
                        BesideOperation::Unstated => "operands that were not read",
                        BesideOperation::Placement => "a placement of its result",
                        BesideOperation::Assembly => "participants in an assembly",
                        // The document's report names the driving feature,
                        // and a loss below the other two.
                        BesideOperation::DrivenBy
                        | BesideOperation::Refine(_)
                        | BesideOperation::FuzzyTolerance(_) => continue,
                    };
                    return Err(refuse(format!(
                        "feature {} has {stated}",
                        item.feature.id
                    )));
                }
            }
            if !suppressed_ids.is_empty() {
                let links = (&item.feature.placement, &item.feature.driven_by);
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
                        let kind = record["plane"]["type"].as_str();
                        if let Some("origin" | "custom" | "placed") = kind {
                            lowered.lineage.fixed_normals.insert(sketch.clone(), frame.1);
                        }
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
                if let [ConstructionInput {
                    value: Some(ScalarDimension::Length(length)),
                    ..
                }] = plane.inputs.as_slice()
                {
                    let written = &lowered_plane.plane;
                    if let (false, "origin", Some(distance)) = (
                        matches!(length, Dimension::Literal(_)),
                        written["base"]["type"].as_str().unwrap_or_default(),
                        written["distance"].as_str(),
                    ) {
                        let id = item.feature.id.clone();
                        lowered.lineage.datum_offsets.insert(id, distance.to_owned());
                    }
                }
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
            if let Some(request) = stored_request(index) {
                if lowered.lineage.body_counter.is_uncounted() {
                    return Err(refuse(
                        "SolidCraft body counter is unavailable after a feature that allocates bodies",
                    ));
                }
                let names = lowered
                    .lineage
                    .body_counter
                    .preview_implicit(request.bodies.len())
                    .ok_or_else(|| refuse("SolidCraft body counter is unavailable"))?;
                let is_exported = write.exported.borrow().contains(&index);
                let record = if is_exported {
                    Value::Null
                } else {
                    let states = &mut write.states.borrow_mut();
                    let import = super::stored::import(write.ctx, states, &request, &names)?;
                    write.exported.borrow_mut().insert(index);
                    lowered.lineage.losses.borrow_mut().extend(import.losses);
                    blobs.extend(import.blob);
                    import.record
                };
                if !item.suppressed {
                    for (body, name) in request.bodies.iter().zip(&names) {
                        lowered
                            .lineage
                            .body_ids
                            .insert(body.clone(), name.clone());
                    }
                    lowered
                        .lineage
                        .active_bodies
                        .extend(names.iter().cloned());
                    if let [name] = names.as_slice() {
                        lowered
                            .lineage
                            .feature_bodies
                            .insert(item.feature.id.clone(), name.clone());
                    }
                    made_bodies = lowered.lineage.body_counter.step_maker(
                        Some(item.feature.id.clone()),
                        names.iter().cloned(),
                        true,
                    );
                }
                if !item.suppressed && !item.rolled_back && !write.freezes_independent(item) {
                    stored_imports += 1;
                }
                if is_exported {
                    exports.push((sources.len(), index, names));
                }
                return Ok(record);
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
                return super::body_ops::combine(&mut lowered.lineage, combine, item.id, &item.feature.id, item.feature.name.as_deref().unwrap_or("Combine"), item.suppressed);
            }
            if let FeatureOperation::DeleteBodies(delete) = &item.feature.definition.operation {
                return super::body_ops::remove(&mut lowered.lineage, delete, item.id, item.feature.name.as_deref().unwrap_or("Remove"), item.suppressed);
            }
            if let FeatureOperation::Pattern(pattern) = &item.feature.definition.operation {
                let feature = item.feature.id.clone();
                return super::body_ops::pattern(ir, &mut lowered.lineage, pattern, item.id, &feature, item.feature.name.as_deref().unwrap_or("Pattern"), item.suppressed);
            }
            if let FeatureOperation::TransformBodies(transform) = &item.feature.definition.operation {
                let feature = item.feature.id.clone();
                if matches!(transform.transformation.steps.as_slice(), [cadmpeg_ir::design::ops::body::TransformStep::Scale { .. }]) {
                    return super::body_ops::scale(&mut lowered.lineage, transform, item.id, &feature, item.feature.name.as_deref().unwrap_or("Scale"), item.suppressed);
                }
                return super::body_ops::motion(&mut lowered.lineage, transform, item.id, &feature, item.feature.name.as_deref().unwrap_or("Move"), item.suppressed);
            }
            let head = |fallback: &str| {
                let name = item.feature.name.as_deref().unwrap_or(fallback);
                json!({"id": item.id, "name": name, "suppressed": item.suppressed})
            };
            if let FeatureOperation::PlateJoint(joint) = &item.feature.definition.operation {
                let (record, bodies) =
                    super::fabrication::plate_joint(&lowered.lineage, joint, head("Plate joint"))?;
                if !item.suppressed {
                    for body in &bodies {
                        lowered.lineage.require_body(body)?;
                    }
                    lowered
                        .lineage
                        .feature_targets
                        .insert(item.feature.id.clone(), bodies);
                }
                return Ok(record);
            }
            let mut extrude_sketch = None;
            let record = if let FeatureOperation::CellField(field) =
                &item.feature.definition.operation
            {
                super::fabrication::cell_field(ir, &lowered.lineage, field, head("Cell grid"))?
            } else if let FeatureOperation::LivingHinge(hinge) =
                &item.feature.definition.operation
            {
                super::fabrication::living_hinge(ir, &lowered.lineage, hinge, head("Living hinge"))?
            } else if let FeatureOperation::Extrude(extrude) =
                &item.feature.definition.operation
            {
                let (record, sketch) = super::extrude::record(
                    ir,
                    &lowered.lineage,
                    item,
                    lowered.configuration.as_ref(),
                    extrude,
                    &write.ctx.policy().limits,
                )?;
                extrude_sketch = Some(sketch);
                record
            } else if let FeatureOperation::Revolve(revolve) = &item.feature.definition.operation {
                super::revolve::record(ir, &lowered.lineage, revolve, &item.feature.id, item.id, item.feature.name.as_deref().unwrap_or("Revolve"), item.suppressed)?
            } else if let FeatureOperation::Sweep(sweep) = &item.feature.definition.operation {
                super::swept::sweep(ir, &lowered.lineage, item, sweep)?
            } else if let FeatureOperation::Loft(loft) = &item.feature.definition.operation {
                super::swept::loft(ir, &lowered.lineage, item, loft)?
            } else if let FeatureOperation::HelicalSweep(sweep) =
                &item.feature.definition.operation
            {
                super::swept::coil(&lowered.lineage, item, sweep)?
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
                    &lowered.lineage,
                    &item.feature,
                    item.id,
                    index,
                    item.suppressed,
                )?
            };
            let replayed = replayed_type(&lowered.lineage, &item.feature);
            let body = if item.suppressed || replayed.is_some() {
                None
            } else if record["operation"] == "new_body" {
                let allocated = lowered.lineage.body_counter.step_maker(
                    Some(item.feature.id.clone()),
                    std::iter::empty(),
                    false,
                );
                let [body] = allocated.as_slice() else {
                    return Err(refuse(
                        "SolidCraft body counter is unavailable after a feature that allocates bodies",
                    ));
                };
                let body = body.clone();
                made_bodies = allocated;
                lowered.lineage.active_bodies.push(body.clone());
                if let Some(result) = independent {
                    lowered.lineage.body_ids.insert(result.body.clone(), body.clone());
                }
                let position = Position::After(Member::Feature(item.feature.id.clone()));
                if let Some(scope) = &lowered.scope {
                    if let Some(state) = super::lower::identity_state(
                        ir,
                        &mut write.states.borrow_mut(),
                        scope,
                        lowered.configuration.as_ref(),
                        &position,
                        &write.ctx.policy().limits,
                    )? {
                        if let Some(made) = made_body(&state, &item.feature.id, &lowered.lineage.body_ids) {
                            lowered.lineage.body_ids.entry(made.clone()).or_insert_with(|| body.clone());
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
                // The body that the feature changes has another identity in
                // the state after the feature, and it keeps its name.
                let position = Position::After(Member::Feature(item.feature.id.clone()));
                if let Some(scope) = &lowered.scope {
                    let state = super::lower::identity_state(
                        ir,
                        &mut write.states.borrow_mut(),
                        scope,
                        lowered.configuration.as_ref(),
                        &position,
                        &write.ctx.policy().limits,
                    )?;
                    let known = &lowered.lineage.body_ids;
                    let changed = match &state {
                        Some(state) => made_body(state, &item.feature.id, known),
                        None => current_body(ir, scope, &position, known),
                    };
                    if let Some(changed) = changed.cloned() {
                        lowered
                            .lineage
                            .body_ids
                            .entry(changed)
                            .or_insert_with(|| body.clone());
                    }
                }
                let meta = match &item.feature.definition.operation {
                    FeatureOperation::Extrude(_) => {
                        let sketch = extrude_sketch
                            .ok_or_else(|| refuse("extrude sketch missing"))?;
                        let (plane_origin, plane_normal) = *lowered
                            .lineage
                            .sketch_frames
                            .get(&sketch)
                            .ok_or_else(|| refuse("extrude sketch frame missing"))?;
                        let extent = &record["extent"];
                        Some(super::lower::ProducerMeta::Extrude {
                            target_id: item.id,
                            sketch,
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
                                .map(|dimension| {
                                    let value = ir.dimension_value(dimension.as_ref()?);
                                    value.ok().flatten().map(PositiveLength::get)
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
                if let Some(component) = component_of(item) {
                    record["component"] = json!(component);
                    if !item.suppressed {
                        for name in made_bodies {
                            body_components.insert(name, component);
                        }
                    }
                }
                let lineage = &lowered.lineage;
                if changes_bodies(item) {
                    body_counts.push(BodyCount::after(&item.feature, lineage));
                } else if let Some(last) = body_counts.last_mut() {
                    last.followed |= !makes_no_body(&item.feature.definition.operation);
                }
                sources.push(source);
                record
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Bodies that can be exported wait until each other record is written.
    for (place, index, names) in exports {
        write.failed_at.set(index);
        let Some(request) = stored_request(index) else {
            continue;
        };
        let states = &mut write.states.borrow_mut();
        let mut import = super::stored::import(write.ctx, states, &request, &names)?;
        if let Some(component) = component_of(&lowered.features[index]) {
            import.record["component"] = json!(component);
        }
        records[place] = import.record;
        blobs.extend(import.blob);
        lowered.lineage.losses.borrow_mut().extend(import.losses);
    }
    let live = lowered.features.iter().skip(write.start);
    let treated = live.filter(|item| write.makes_result(item) && item.feature.treats_its_result());
    lowered
        .lineage
        .losses
        .get_mut()
        .extend(ListedExportLoss::ValueUnwritable.note(
        "SolidCraft",
        "has no record for the Boolean tolerance and the removal of splitter boundaries of these \
         features",
        treated.map(|item| item.feature.id.as_str()),
    ));
    Ok(SerializedFeatures {
        records,
        sources,
        blobs,
        stored_imports,
        body_counts,
    })
}

#[cfg(test)]
fn built_document(
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
) -> Result<BuiltDocument, CodecError> {
    crate::test_support::with_context(|ctx| build_document(ctx, ir, encoding, step_exporter))
}

#[cfg(test)]
fn document(
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
) -> Result<GeneratedDocument, CodecError> {
    let built = built_document(ir, encoding, step_exporter)?;
    Ok((
        built.document,
        built.blob,
        built.frozen_imports > 0,
        built.sketches,
        built.losses,
    ))
}

fn check_marker_picks(
    value: &dyn ErasedSerialize,
    omitted: &BTreeMap<&str, &FeatureId>,
    lineage: &super::lower::Lineage,
) -> Result<(), CodecError> {
    let mut named = BTreeSet::new();
    string_values(value, &mut |text| named.extend(omitted.get(text)))?;
    named
        .into_iter()
        .try_for_each(|id| lineage.require_feature(id))
}

/// The timeline of `lowered` as the shared planner reads it.
fn planned<'a>(
    ir: &'a CadIr,
    lowered: &'a LoweredDesign,
    omitted: &BTreeSet<FeatureId>,
) -> Option<Timeline<'a>> {
    let configuration = lowered.configuration.as_ref();
    let steps = lowered.features.iter().map(|item| {
        let feature = &item.feature.id;
        let effect = if item.rolled_back {
            Effect::RolledBack
        } else if omitted.contains(feature) {
            Effect::Keeps
        } else {
            Effect::of(ir, feature, configuration)
        };
        Step { feature, effect }
    });
    let scope = lowered.scope.as_ref()?;
    Some(Timeline::new(ir, scope, configuration, steps.collect()))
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

/// What can make the bodies of a part that the writer does not count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Uncounted {
    /// Patterns that make only bodies of their own.
    Copies,
    /// Also a feature that makes several bodies or parts one.
    Pieces,
}

/// What makes the bodies that the writer does not count, where the features of
/// `counts` can make each body. The design is one part, the stated state after
/// each earlier feature holds the bodies that the writer counts and those that
/// such a feature adds, and the current state after the last feature holds each
/// body.
fn features_make_several_bodies(
    ir: &CadIr,
    states: &RefCell<EvaluationResolver<'_>>,
    assembly: &AssemblyPlan,
    lowered: &LoweredDesign,
    counts: &[BodyCount],
    limits: &cadmpeg_core::decode::ResourceLimits,
) -> Result<Option<Uncounted>, CodecError> {
    let (Some(definition), Some((last, earlier))) = (&lowered.scope, counts.split_last()) else {
        return Ok(None);
    };
    let configuration = lowered.configuration.as_ref();
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == *definition);
    let Some([current]) = scope.map(|scope| scope.current.as_slice()) else {
        return Ok(None);
    };
    // The state after a feature is that of its container alone.
    let in_one_container = ir.design.containers.iter().any(|container| {
        let Container::Ordered { id, members, .. } = container else {
            return false;
        };
        let index = |feature: &FeatureId| {
            let is_feature =
                |member: &Member| matches!(member, Member::Feature(id) if id == feature);
            members.iter().position(is_feature)
        };
        let current_is_later = |last: usize| match &current.at {
            Position::After(Member::Container(built)) => built == id,
            Position::After(Member::Feature(feature)) => {
                index(feature).is_some_and(|at| at >= last)
            }
            _ => false,
        };
        index(&last.feature).is_some_and(current_is_later)
            && earlier.iter().all(|count| index(&count.feature).is_some())
    });
    let bodies = &ir.geometry.bodies;
    if !in_one_container
        || !assembly.is_part(ir)
        || !bodies.iter().all(|body| current.bodies.contains(&body.id))
    {
        return Ok(None);
    }
    // The bodies after each earlier feature that the writer does not count.
    let (mut has_pieces, mut uncounted) = (false, 0);
    for count in earlier {
        let after = Position::After(Member::Feature(count.feature.clone()));
        let state = states
            .borrow_mut()
            .usable_state_at(definition, configuration, [&after], limits)
            .map_err(CodecError::ResourceLimit)?;
        let more = state.and_then(|(_, state)| {
            let more = state.records().bodies.len().checked_sub(count.bodies)?;
            let is_stated = more == 0 && uncounted == 0
                || !count.followed && (more == uncounted || (more > uncounted && count.several));
            is_stated.then_some(more)
        });
        let Some(more) = more else {
            return Ok(None);
        };
        has_pieces |= more > uncounted && !count.copies;
        uncounted = more;
    }
    let known = last.bodies + uncounted;
    let is_counted = known == bodies.len();
    let is_assumed = last.several && known < bodies.len();
    if last.followed || !is_counted && !is_assumed {
        return Ok(None);
    }
    has_pieces |= !is_counted && !last.copies;
    let after = Position::After(Member::Feature(last.feature.clone()));
    let states = &mut states.borrow_mut();
    let stated =
        super::lower::identity_state(ir, states, definition, configuration, &after, limits)?;
    let is_stated = stated.is_none_or(|state| state.records().bodies.len() == bodies.len());
    Ok(is_stated.then_some(if has_pieces {
        Uncounted::Pieces
    } else {
        Uncounted::Copies
    }))
}

fn written_body_groups<'a>(
    ir: &'a CadIr,
    assembly: &AssemblyPlan,
) -> Result<BTreeMap<u64, &'a cadmpeg_ir::products::ProductDefinition>, CodecError> {
    let mut groups = assembly_body_groups(ir, assembly)?;
    groups.retain(|_, product| assembly.writes(product));
    Ok(groups)
}

/// The current bodies of the components `groups`, each component as one STEP
/// import from the start of the timeline.
fn component_imports(
    ir: &CadIr,
    groups: &BTreeMap<u64, &cadmpeg_ir::products::ProductDefinition>,
    lowered: &LoweredDesign,
    write: &FeatureWrite<'_, '_>,
) -> Result<ComponentImports, CodecError> {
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
        let current = lowered
            .scope
            .as_ref()
            .is_some_and(|scope| current_is_after(ir, scope, lowered.configuration.as_ref(), &at));
        if !current {
            return Err(refuse(
                "assembly STEP import requires the final current body set",
            ));
        }
    }
    let mut final_state = CadIr::empty();
    final_state.tolerances = ir.tolerances;
    final_state.geometry = ir.geometry.clone();
    let import_id = FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
        cadmpeg_ir::identity_key!("import"),
    );
    let mut imports = ComponentImports::default();
    for (&component, product) in groups {
        let id = cadmpeg_core::decode::u64_from_index(imports.records.len()) + 1;
        let counter = crate::body_counter::BodyCounter::<FeatureId>::from_count(
            cadmpeg_core::decode::u64_from_index(imports.bodies.len()),
        );
        let request = super::stored::StoredRequest {
            ir: &final_state,
            scope: Some(&product.id),
            configuration: None,
            feature_id: &import_id,
            name: &format!("Import{id}"),
            suppressed: false,
            id,
            bodies: &product.bodies,
            tessellations: &[],
            native_options: &NO_OPTIONS,
            has_later_features: false,
            encoding: write.encoding,
            step_exporter: write.exporter,
        };
        let names = counter
            .preview_implicit(request.bodies.len())
            .ok_or_else(|| refuse("SolidCraft body counter is unavailable"))?;
        let states = &mut final_state.evaluation_resolver();
        let mut import = super::stored::import(write.ctx, states, &request, &names)?;
        import.record["component"] = json!(component);
        imports.losses.extend(import.losses);
        let bodies = product.bodies.iter().cloned().zip(names);
        imports
            .bodies
            .extend(bodies.map(|(body, name)| (body, name, component)));
        imports.records.push(import.record);
        imports.blobs.extend(import.blob);
    }
    Ok(imports)
}

#[derive(Default)]
struct ComponentImports {
    records: Vec<Value>,
    blobs: Vec<super::import::Blob>,
    /// Each body with its name and its component.
    bodies: Vec<(BodyId, String, u64)>,
    losses: Vec<LossNote>,
}

impl ComponentImports {
    fn state(&self, lineage: &mut super::lower::Lineage, components: &mut BTreeMap<String, u64>) {
        for (body, name, component) in &self.bodies {
            components.insert(name.clone(), *component);
            lineage.body_ids.insert(body.clone(), name.clone());
        }
    }
}

fn assembly_imports(
    ir: &CadIr,
    groups: &BTreeMap<u64, &cadmpeg_ir::products::ProductDefinition>,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_, '_>,
    body_components: &mut BTreeMap<String, u64>,
    failure: Option<(usize, &CodecError)>,
) -> Result<WrittenTimeline, CodecError> {
    let imports = component_imports(ir, groups, lowered, write)?;
    let losses = lowered.lineage.losses.get_mut();
    losses.extend(imports.losses.iter().cloned());
    body_components.clear();
    lowered.lineage.body_ids.clear();
    lowered.lineage.sketches.clear();
    imports.state(&mut lowered.lineage, body_components);
    Ok(WrittenTimeline {
        frozen_imports: imports.records.len(),
        cut: lowered.features.len(),
        reported: failure
            .map(|(at, _)| lowered.features[at].feature.id.clone())
            .into_iter()
            .collect(),
        freezes: failure
            .and_then(|failure| freeze_all(ir, lowered, write, failure, &imports.records))
            .into_iter()
            .collect(),
        records: imports.records,
        blobs: imports.blobs,
        ..WrittenTimeline::default()
    })
}

/// Reports that the STEP imports `records` hold the results of all features,
/// because the writer refused the one at `at`.
fn freeze_all(
    ir: &CadIr,
    lowered: &LoweredDesign,
    write: &FeatureWrite<'_, '_>,
    (at, reason): (usize, &CodecError),
    records: &[Value],
) -> Option<FreezeCut> {
    let trigger = &lowered.features[at].feature;
    let boundary = planned(ir, lowered, &write.omitted).and_then(|plan| plan.at_end(Some(at)));
    if let Some(boundary) = boundary {
        let targets = records.iter().filter_map(record_name).collect();
        return Some(freeze(&lowered.lineage, trigger, reason, targets, boundary));
    }
    let effect = "The STEP imports hold the bodies.";
    let loss = refused_feature(trigger, reason, effect);
    lowered.lineage.losses.borrow_mut().push(loss);
    None
}

/// The timeline in which a STEP import holds the bodies of each component with
/// a refused feature, and the features of the other components are written.
/// `None` where no other component has a feature that stands alone.
fn component_cut(
    ir: &CadIr,
    groups: &BTreeMap<u64, &cadmpeg_ir::products::ProductDefinition>,
    lowered: &LoweredDesign,
    write: &mut FeatureWrite<'_, '_>,
    assembly: &AssemblyPlan,
    body_components: &mut BTreeMap<String, u64>,
    (at, reason): (usize, &CodecError),
) -> Result<Option<(LoweredDesign, WrittenTimeline)>, CodecError> {
    let component = |item: &LoweredFeature| {
        let id = item.feature.component.as_ref();
        id.and_then(|id| assembly.components.get(id))
            .copied()
            .unwrap_or(0)
    };
    let omitted = write.omitted.clone();
    let mut refusals = BTreeMap::new();
    let mut refusal = (at, refuse(reason.to_string()));
    let cut = loop {
        let refused = component(&lowered.features[refusal.0]);
        let Some(product) = groups.get(&refused) else {
            break None;
        };
        if refusals.insert(refused, refusal).is_some() {
            break None;
        }
        let frozen: BTreeSet<_> = lowered
            .features
            .iter()
            .filter(|item| refusals.contains_key(&component(item)))
            .map(|item| item.feature.id.clone())
            .collect();
        write.omitted = omitted.union(&frozen).cloned().collect();
        if !lowered.features.iter().any(|item| write.emits_record(item)) {
            break None;
        }
        let written = |product: &cadmpeg_ir::products::ProductDefinition| {
            let id = assembly.components.get(&product.id);
            assembly.writes(product) && !id.is_some_and(|id| refusals.contains_key(id))
        };
        let bodies = OmittedBodies::new(ir, written, &frozen);
        let mut changes = lowered
            .features
            .iter()
            .filter(|item| frozen.contains(&item.feature.id) && changes_bodies(item));
        if !changes.try_fold(true, |confined, item| {
            Ok::<_, CodecError>(confined && bodies.confine(&item.feature.definition.operation)?)
        })? {
            break None;
        }
        // A component without an import refuses the design: the import of all
        // components holds it too.
        component_imports(ir, &BTreeMap::from([(refused, *product)]), lowered, write)?;
        let held: BTreeMap<_, _> = groups
            .iter()
            .filter(|(component, _)| refusals.contains_key(component))
            .map(|(component, product)| (*component, *product))
            .collect();
        let held_bodies = held.values().map(|product| product.bodies.len()).sum();
        let mut trial = built_on(lowered, held_bodies, 0, held.len());
        trial.lineage.omits_bodies = true;
        for id in &write.omitted {
            trial.lineage.leave_out(id);
        }
        body_components.clear();
        match serialize_features(ir, &mut trial, write, assembly, body_components) {
            Ok(done) => break Some((trial, held, done)),
            Err(error @ CodecError::NotImplemented(_)) => {
                refusal = (write.failed_at.get(), error);
            }
            Err(error) => return Err(error),
        }
    };
    let cut = cut.and_then(|(trial, held, done)| {
        let imports = component_imports(ir, &held, lowered, write).ok()?;
        Some((trial, imports, done))
    });
    let Some((mut trial, imports, done)) = cut else {
        write.omitted = omitted;
        return Ok(None);
    };
    imports.state(&mut trial.lineage, body_components);
    let names = imports.bodies.iter().map(|(_, name, _)| name.clone());
    trial.lineage.active_bodies.extend(names);
    let owned = require_owned_bodies(ir, assembly, &trial.lineage, body_components, || Ok(false));
    if owned.is_err() {
        write.omitted = omitted;
        return Ok(None);
    }
    let mut freezes = Vec::new();
    for ((component_id, (at, reason)), record) in refusals.iter().zip(&imports.records) {
        let trigger = &lowered.features[*at].feature;
        let frozen = lowered
            .features
            .iter()
            .filter(|item| component(item) == *component_id && !omitted.contains(&item.feature.id))
            .map(|item| &item.feature.id)
            .filter(|id| Effect::of(ir, id, lowered.configuration.as_ref()) == Effect::Builds)
            .cloned()
            .collect();
        freezes.push(freeze(
            &trial.lineage,
            trigger,
            reason,
            record_name(record).into_iter().collect(),
            Boundary::around(&trigger.id, frozen),
        ));
    }
    let timeline = WrittenTimeline {
        frozen_imports: imports.records.len(),
        emitted: emitted_names(&done.sources, &done.records),
        records: imports.records.into_iter().chain(done.records).collect(),
        blobs: imports.blobs.into_iter().chain(done.blobs).collect(),
        stored_imports: done.stored_imports,
        cut: 0,
        freezes,
        reported: refusals
            .values()
            .map(|(at, _)| lowered.features[*at].feature.id.clone())
            .collect(),
    };
    Ok(Some((trial, timeline)))
}

/// The design `base` before its features are written, where `imports` STEP
/// imports of `bodies` bodies stand in place of the features before `end`.
fn built_on(base: &LoweredDesign, bodies: usize, end: usize, imports: usize) -> LoweredDesign {
    let mut built = LoweredDesign {
        scope: base.scope.clone(),
        configuration: base.configuration.clone(),
        parameters: base.parameters.clone(),
        features: base.features.clone(),
        order: base.order,
        lineage: super::lower::Lineage {
            parameters: base.lineage.parameters.clone(),
            losses: base.lineage.losses.clone(),
            partial_sets: base.lineage.partial_sets,
            refused_partial_set: Rc::clone(&base.lineage.refused_partial_set),
            body_counter: crate::body_counter::BodyCounter::from_count(
                cadmpeg_core::decode::u64_from_index(bodies),
            ),
            ..Default::default()
        },
    };
    for (index, item) in built.features.iter_mut().enumerate().skip(end) {
        item.id = cadmpeg_core::decode::u64_from_index(index - end + imports + 1);
        built
            .lineage
            .features
            .insert(item.feature.id.clone(), item.id);
    }
    built
}

/// The timeline of a history that no part of can be written: one STEP import
/// holds the bodies.
fn bodies_alone(
    ir: &CadIr,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_, '_>,
    failure: (usize, &CodecError),
) -> Result<WrittenTimeline, CodecError> {
    lowered.lineage.body_ids.clear();
    lowered.lineage.sketches.clear();
    let mut timeline = history_free(ir, lowered, write)?;
    timeline.cut = lowered.features.len();
    timeline.freezes = freeze_all(ir, lowered, write, failure, &timeline.records)
        .into_iter()
        .collect();
    Ok(timeline)
}

/// The feature records of the document, and what became of the timeline.
#[derive(Default)]
struct WrittenTimeline {
    records: Vec<Value>,
    blobs: Vec<super::import::Blob>,
    /// The STEP imports that hold the results of features.
    frozen_imports: usize,
    stored_imports: usize,
    /// The number of features that one import before the others replaces.
    cut: usize,
    emitted: BTreeMap<FeatureId, Vec<NonBlankString>>,
    freezes: Vec<FreezeCut>,
    /// The refused features that a loss names.
    reported: BTreeSet<FeatureId>,
}

/// Reports each refused feature that no freeze of `timeline` names.
fn report_refused(
    lowered: &LoweredDesign,
    write: &FeatureWrite<'_, '_>,
    timeline: &WrittenTimeline,
) {
    for item in &lowered.features {
        let id = &item.feature.id;
        if let Some(reason) = write
            .refused
            .get(id)
            .filter(|_| !timeline.reported.contains(id))
        {
            let effect = "The document has no record of the feature.";
            let loss = refused_feature(&item.feature, &refuse(reason.as_str()), effect);
            lowered.lineage.losses.borrow_mut().push(loss);
        }
    }
}

/// Reports that the STEP imports `targets` hold the results that `boundary`
/// freezes, because the writer refused `trigger`.
fn freeze(
    lineage: &super::lower::Lineage,
    trigger: &Feature,
    reason: &CodecError,
    targets: Vec<NonBlankString>,
    boundary: Boundary,
) -> FreezeCut {
    let imports: Vec<_> = targets.iter().map(NonBlankString::as_str).collect();
    let ids: Vec<_> = boundary.frozen().iter().map(FeatureId::as_str).collect();
    lineage.losses.borrow_mut().push(refused_feature(
        trigger,
        reason,
        &format!(
            "The STEP imports {} freeze feature ids {}.",
            imports.join(", "),
            ids.join(", ")
        ),
    ));
    boundary.written_as(targets)
}

fn refused_feature(feature: &Feature, reason: &CodecError, effect: &str) -> LossNote {
    SolidcraftLossCode::WriterHistoryStepFallback.note(format!(
        "The writer refused feature {} name {} operation {}. {reason}. {effect}",
        feature.id,
        feature.name.as_deref().unwrap_or(""),
        operation_kind(&feature.definition.operation)
    ))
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
    let listed: std::collections::HashMap<_, _> =
        cadmpeg_ir::products::first_listing(groups.values().copied(), |product| &product.bodies);
    let mut owners: BTreeMap<_, _> = listed
        .into_iter()
        .map(|(body, product)| (body, &product.id))
        .collect();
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
            let (Some(feature), [body]) = (state.at.feature(), state.bodies.as_slice()) else {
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
                    || is_partial(&feature)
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
                    | FeatureOperation::MirrorComponents(_)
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
                    in_placed_container: false,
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
            order: Order::Stated,
        },
        results,
    ))
}

/// The generated document. An edge set that nothing states refuses its
/// feature, which a stored result then replaces. Where the design cannot be
/// written so, each such feature is written with the edges that the set's
/// members name.
fn build_document(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    encoding: Encoding,
    step_exporter: Option<crate::StepExporter>,
) -> Result<BuiltDocument, CodecError> {
    // An attempt at a stored-result cut can meet the set after another feature
    // has failed, and its error is then not the one that comes back.
    let refused = Rc::<Cell<bool>>::default();
    let own = super::assembly::with_own_bodies(ir);
    let ir = own.as_ref();
    let build = |sets| build_once(ctx, ir, encoding, step_exporter, sets, &refused);
    match build(PartialSets::Refuse) {
        Err(CodecError::NotImplemented(_)) if refused.get() => build(PartialSets::Write),
        result => result,
    }
}

/// The document and cut boundary of `ir`.
fn build_once(
    ctx: &DecodeContext<'_>,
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
        Ok(lowered) if lowered.order == Order::Stated => (lowered, None),
        outcome @ (Ok(_) | Err(CodecError::NotImplemented(_)))
            if ir.design.scopes.len() > 1
                || ir
                    .design
                    .containers
                    .iter()
                    .any(|c| matches!(c, Container::Unordered { .. })) =>
        {
            match (independent_histories(ir, &assembly), outcome) {
                (Ok((lowered, results)), _) => (lowered, Some(results)),
                (Err(CodecError::NotImplemented(_)), Ok(lowered)) => (lowered, None),
                (Err(CodecError::NotImplemented(detail)), Err(reason)) => {
                    return Err(name_refusal(reason, &detail))
                }
                (Err(error), _) => return Err(error),
            }
        }
        Ok(lowered) => (lowered, None),
        Err(error) => return Err(error),
    };
    lowered.lineage.partial_sets = partial_sets;
    lowered.lineage.refused_partial_set = Rc::clone(refused_partial_set);
    if lowered.order == Order::Stated && !lowered.features.iter().map(|f| f.rolled_back).is_sorted()
    {
        return Err(refuse(
            "nested rollback cannot be represented by one SolidCraft marker",
        ));
    }
    let has_assembly = !assembly.component_records.is_empty()
        || !assembly.occurrence_records.is_empty()
        || assembly.has_omissions();
    lowered
        .lineage
        .losses
        .borrow_mut()
        .extend(assembly.omission_losses(ir, &lowered.features));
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
    let mut refused = BTreeMap::new();
    let mut joint_targets: BTreeMap<FeatureId, Vec<NonBlankString>> = BTreeMap::new();
    let placements: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence.transform))
        .collect();
    for item in &lowered.features {
        if suppressed.contains(&item.feature.id) {
            continue;
        }
        let omits = |has_joints| {
            let parameters = &lowered.lineage.parameters;
            is_omitted_timeline_marker(ir, item, parameters, &assembly, has_joints)
        };
        let is_omitted = match omits(has_joints) {
            // A position capture that only a joint prevents.
            Err(CodecError::NotImplemented(_))
                if has_joints && matches!(omits(false), Ok(true)) =>
            {
                true
            }
            omits => omits?,
        };
        if is_omitted {
            omit_marker(item, &mut lowered.lineage, &assembly);
            omitted.insert(item.feature.id.clone());
        }
        if let FeatureOperation::Joint(joint) = &item.feature.definition.operation {
            if matches!(joint.kind, JointKind::Coupling { .. }) {
                continue;
            }
            let name = item.feature.name.as_deref().unwrap_or("Joint");
            let stated = super::assembly::joint_record(joint, item.id, name, &assembly, |id| {
                placements.get(id).copied().flatten()
            });
            let (mut record, loss) = match stated {
                Err(CodecError::NotImplemented(reason)) if has_assembly => {
                    refused.insert(item.feature.id.clone(), reason);
                    continue;
                }
                stated => stated?,
            };
            lowered.lineage.losses.borrow_mut().extend(loss);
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
            let references = (&feature.definition, &feature.placement, &feature.driven_by);
            check_marker_picks(&references, &ids, &lowered.lineage)?;
        }
    }
    omitted.extend(suppressed.iter().cloned());
    let failed_at = std::cell::Cell::new(0);
    let has_pieces = std::cell::Cell::new(false);
    let states = RefCell::new(ir.evaluation_resolver());
    let exported = RefCell::new(BTreeSet::new());
    let mut write = FeatureWrite {
        start: 0,
        omitted,
        suppressed,
        refused,
        independent,
        failed_at: &failed_at,
        ctx,
        states: &states,
        exported: &exported,
        encoding,
        exporter: step_exporter,
    };
    let timeline = if lowered.features.is_empty() && !has_assembly {
        history_free(ir, &mut lowered, &write)?
    } else {
        let initial_losses = lowered.lineage.losses.borrow().len();
        let unusable = matches!(lowered.order, Order::Unusable(_));
        let result = if let Order::Unusable(reason) = lowered.order {
            Err(refuse(reason))
        } else {
            serialize_features(ir, &mut lowered, &write, &assembly, &mut body_components)
        };
        let refused = write.failed_at.get();
        let holds_no_body = assembly.has_omissions() && !assembly.holds_bodies(ir);
        let needs_import = !holds_no_body
            && (lowered.features.is_empty()
                || (!ir.geometry.bodies.is_empty()
                    && result.as_ref().is_ok_and(|done| done.records.is_empty())));
        match result {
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
                let groups = written_body_groups(ir, &assembly)?;
                let failure = failure.as_ref().map(|reason| (refused, reason));
                let cut = match failure.filter(|_| !unusable) {
                    Some(failure) => component_cut(
                        ir,
                        &groups,
                        &lowered,
                        &mut write,
                        &assembly,
                        &mut body_components,
                        failure,
                    )?,
                    None => None,
                };
                let timeline = if let Some((trial, timeline)) = cut {
                    lowered = trial;
                    timeline
                } else {
                    assembly_imports(
                        ir,
                        &groups,
                        &mut lowered,
                        &write,
                        &mut body_components,
                        failure,
                    )?
                };
                report_refused(&lowered, &write, &timeline);
                timeline
            }
            Ok(done)
                if !has_assembly && done.records.is_empty() && !ir.geometry.bodies.is_empty() =>
            {
                history_free(ir, &mut lowered, &write)?
            }
            Ok(done) => {
                if has_assembly && !ir.geometry.bodies.is_empty() {
                    let counts = &done.body_counts;
                    let assumed = require_owned_bodies(
                        ir,
                        &assembly,
                        &lowered.lineage,
                        &body_components,
                        || {
                            let limits = &ctx.policy().limits;
                            let uncounted = features_make_several_bodies(
                                ir, &states, &assembly, &lowered, counts, limits,
                            )?;
                            has_pieces.set(uncounted == Some(Uncounted::Pieces));
                            Ok(uncounted.is_some())
                        },
                    )?;
                    lowered.lineage.losses.get_mut().extend(assumed);
                }
                live_timeline(&lowered, &write, done)?
            }
            Err(error) => {
                let cut = if unusable {
                    Err(error)
                } else {
                    prefix_cut(
                        ir,
                        &lowered,
                        &mut write,
                        &assembly,
                        &mut body_components,
                        error,
                    )
                };
                let states = ir.design.features.iter().any(|feature| {
                    matches!(
                        feature.definition.operation,
                        FeatureOperation::Stored { .. }
                    )
                }) || !ir.design.evaluations.is_empty()
                    || ir
                        .design
                        .scopes
                        .iter()
                        .any(|scope| !scope.current.is_empty());
                match cut {
                    Ok((trial, timeline)) => {
                        lowered = trial;
                        timeline
                    }
                    Err(error @ CodecError::NotImplemented(_)) if unusable || !states => {
                        lowered.lineage.losses.borrow_mut().truncate(initial_losses);
                        bodies_alone(ir, &mut lowered, &write, (refused, &error))
                            .map_err(|_| error)?
                    }
                    Err(error) => return Err(error),
                }
            }
        }
    };
    let marker = lowered
        .features
        .iter()
        .skip(timeline.cut)
        .filter(|item| write.emits_record(item))
        .position(|item| item.rolled_back)
        .map(|index| index + timeline.frozen_imports);
    let name = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("document_name"))
        .or(assembly.document_name.as_ref())
        .map_or(DEFAULT_NAME, String::as_str);
    let appearances = super::assembly::appearances(ir, &lowered.lineage);
    lowered.lineage.losses.get_mut().extend(appearances.losses);
    let (records, looks) = (&timeline.records, &appearances.record);
    let assumed_names = assumed_body_names(
        ir,
        &assembly,
        &lowered.lineage,
        has_pieces.get(),
        records,
        looks,
    );
    lowered.lineage.losses.get_mut().extend(assumed_names);
    let mut records = timeline.records;
    if lowered.lineage.keeps_source_names {
        for record in &mut records {
            let id = record.get("id").and_then(Value::as_u64);
            let stated = lowered.features.iter().find(|item| Some(item.id) == id);
            if let Some(item) = stated {
                restore_settings(record, &item.feature.definition.operation);
            }
        }
    }
    let mut document = json!({
        "format": format!("{}{}", crate::document::FORMAT_PREFIX, design_format(ir, encoding)),
        "name": name,
        "units": "mm",
        "params": parameter_records(&lowered.parameters),
        "features": records,
        "marker": marker,
        "appearances": appearances.record,
    });
    if !assembly.component_records.is_empty() {
        document["components"] = json!(assembly.component_records);
    }
    if !assembly.occurrence_records.is_empty() {
        document["occurrences"] = json!(assembly.occurrence_records);
    }
    if !assembly.hidden_occurrences.is_empty() {
        document["visibility"]["hidden_occurrences"] = json!(assembly.hidden_occurrences);
    }
    if !appearances.hidden_bodies.is_empty() {
        document["visibility"]["hidden_bodies"] = json!(appearances.hidden_bodies);
    }
    if !body_components.is_empty() {
        document["body_components"] = json!(body_components);
    }
    if !joints.is_empty() {
        document["assembly"] = json!({"joints": joints});
    }
    let mut record_losses = Vec::new();
    let coverage = {
        let written = super::records::Written {
            ir,
            lineage: &lowered.lineage,
            assembly: &assembly,
            features: timeline
                .emitted
                .keys()
                .chain(joint_targets.keys())
                .collect(),
        };
        let couplings = lowered.features.iter().filter_map(|item| {
            let FeatureOperation::Joint(joint) = &item.feature.definition.operation else {
                return None;
            };
            let coupling = matches!(joint.kind, JointKind::Coupling { .. })
                && !write.suppressed.contains(&item.feature.id);
            coupling.then_some((&item.feature.id, &**joint, item.suppressed))
        });
        let (coverage, links) = super::records::write(
            &written,
            &joints,
            couplings,
            &mut document,
            &mut record_losses,
        );
        for link in links {
            joint_targets.entry(link).or_default();
        }
        coverage
    };
    lowered.lineage.losses.get_mut().extend(record_losses);
    let imports = (timeline.frozen_imports, timeline.stored_imports);
    let live_count = lowered.features[timeline.cut..]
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
    let feature_outcomes = (!lowered.features.is_empty() && imports != (0, 0)).then(|| {
        let subsumed = timeline.freezes.iter().map(|cut| cut.frozen().len()).sum();
        outcome_note(live_count, imports.0, subsumed, imports.1)
    });
    let losses = std::mem::take(&mut *lowered.lineage.losses.borrow_mut());
    let lowering = lowering_report(
        ir,
        lowered.features.iter().map(|item| {
            let id = &item.feature.id;
            let targets = timeline.emitted.get(id).or_else(|| joint_targets.get(id));
            (&item.feature, targets.cloned())
        }),
        timeline.freezes,
    )?;
    Ok(BuiltDocument {
        document,
        blob: timeline.blobs,
        frozen_imports: timeline.frozen_imports,
        stored_imports: timeline.stored_imports,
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
            history: if ir.design.features.is_empty() || imports == (0, 0) {
                HistoryState::Written
            } else if live_count == 0 {
                HistoryState::Frozen
            } else {
                HistoryState::Partial
            },
        },
        appearances: appearances.coverage,
        records: coverage,
        losses,
        lowering,
    })
}

/// The loss of a design with more bodies to write than the writer counts, where
/// one of `records` or of `looks` refers to a body by its name. The target names
/// each body that a feature makes and each piece of a body, so the name can be
/// that of another body. The names of an import are certain where no other
/// record changes a body and no `new_body` comes before the import. The writer
/// counts no copy that a pattern or a move makes, so records with a live copy
/// give no such loss, except where the writer finds that another feature, or a
/// pattern that joins its instances, can make bodies that it does not count
/// (`has_pieces`).
fn assumed_body_names<'a>(
    ir: &CadIr,
    assembly: &AssemblyPlan,
    lineage: &super::lower::Lineage,
    has_pieces: bool,
    records: &'a [Value],
    looks: &Value,
) -> Option<LossNote> {
    let products = ir.model.product_definitions.iter();
    let omitted = products.filter(|product| !assembly.writes(product));
    let omitted = omitted.flat_map(|product| &product.bodies);
    let unproduced = ir.design.scopes.iter().flat_map(|scope| &scope.unproduced);
    let unwritten = omitted.chain(unproduced).collect::<BTreeSet<_>>();
    let bodies = ir.geometry.bodies.iter().map(|body| &body.id);
    let bodies = bodies.filter(|id| !unwritten.contains(id)).count();
    let total = lineage.live_total.unwrap_or_else(|| lineage.body_total());
    let count = total.count;
    if count >= bodies || (total.has_copies && !has_pieces) {
        return None;
    }
    let names_of = |record: &'a Value| {
        let names = record["body_names"].as_array().into_iter().flatten();
        names.filter_map(Value::as_str)
    };
    let keeps_bodies = |record: &Value| {
        let kind = record["type"].as_str();
        record["operation"] == "new_body"
            || matches!(kind, Some("import" | "sketch" | "construction_plane"))
    };
    let effective = || records.iter().filter(|it| it["suppressed"] != true);
    let imported = effective().flat_map(names_of).collect::<BTreeSet<_>>();
    let certain = if effective().all(keeps_bodies) {
        let before = effective().take_while(|record| record["operation"] != "new_body");
        before.flat_map(names_of).collect()
    } else {
        BTreeSet::new()
    };
    let is_assumed = |name: &str| {
        let is_body = lineage.body_counter.has_made(name) || imported.contains(name);
        is_body && !certain.contains(name)
    };
    let refers = |record: &Value| {
        let mut fields = record.as_object().into_iter().flatten();
        fields.any(|(key, field)| {
            let strings = strings_in(field);
            !matches!(key.as_str(), "name" | "body_names")
                && strings.iter().any(|name| is_assumed(name))
        })
    };
    let mut bodies_with_look = looks["bodies"].as_object().into_iter().flatten();
    let mut faces_with_look = looks["faces"].as_array().into_iter().flatten();
    let assumed = bodies_with_look.any(|(name, _)| is_assumed(name))
        || faces_with_look.any(|look| look["body"].as_str().is_some_and(is_assumed))
        || records.iter().any(refers);
    assumed.then(|| {
        SolidcraftLossCode::WriterBodyNameAssumed.note(format!(
            "The design has {bodies} bodies to write, and the writer counts {count}. It assumes that each record and look that names a body names the right one."
        ))
    })
}

fn parameter_records(parameters: &[super::lower::LoweredParameter]) -> Vec<Value> {
    parameters
        .iter()
        .map(|parameter| {
            let mut record =
                json!({"name": parameter.name, "expr": parameter.expression, "model": parameter.model});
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
        .collect()
}

fn body_names(topology: &Topology) -> Vec<String> {
    crate::body_counter::BodyCounter::<()>::default()
        .preview_implicit(topology.bodies.len())
        .unwrap_or_default()
}

/// One STEP import of the solids of a model without features.
fn history_free(
    ir: &CadIr,
    lowered: &mut LoweredDesign,
    write: &FeatureWrite<'_, '_>,
) -> Result<WrittenTimeline, CodecError> {
    let bodies = &ir.geometry.bodies;
    if bodies.is_empty()
        || bodies
            .iter()
            .any(|body| !matches!(body.kind, BodyKind::Solid | BodyKind::Sheet))
    {
        return Err(refuse(
            "the model has no feature history or exportable solid or sheet bodies",
        ));
    }
    let names = body_names(&ir.geometry);
    let (record, blob) =
        super::import::record(ir, write.encoding, 1, IMPORT_NAME, &names, write.exporter)?;
    let ids = bodies.iter().map(|body| body.id.clone());
    lowered.lineage.body_ids.extend(ids.zip(names));
    lowered
        .lineage
        .losses
        .get_mut()
        .extend(cadmpeg_ir::codec::write::stale_current_geometry(
            ir,
            <crate::SolidcraftEncoder as cadmpeg_ir::codec::write::EncoderBackend>::NAME,
        ));
    Ok(WrittenTimeline {
        records: vec![record],
        blobs: blob.into_iter().collect(),
        frozen_imports: 1,
        ..WrittenTimeline::default()
    })
}

/// Refuses a component whose written features make another number of bodies
/// than it owns. Where `several`, the features can make more bodies than the
/// writer counts, and the loss names the component.
fn require_owned_bodies(
    ir: &CadIr,
    assembly: &AssemblyPlan,
    lineage: &super::lower::Lineage,
    body_components: &BTreeMap<String, u64>,
    several: impl Fn() -> Result<bool, CodecError>,
) -> Result<Option<LossNote>, CodecError> {
    let mut produced = BTreeMap::<u64, usize>::new();
    for body in &lineage.active_bodies {
        let component = body_components.get(body).copied().unwrap_or(0);
        *produced.entry(component).or_default() += 1;
    }
    let groups = written_body_groups(ir, assembly)?;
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
    let mut loss = None;
    for (component, product) in groups {
        let (id, owned) = (&product.id, product.bodies.len());
        let count = produced.get(&component).copied().unwrap_or(0);
        if count >= owned {
            continue;
        }
        if !several()? {
            return Err(refuse(format!(
                "component {id} has bodies without a producing feature"
            )));
        }
        loss = Some(SolidcraftLossCode::WriterFeatureBodiesAssumed.note(format!(
            "The writer counts {count} of the {owned} bodies of component {id}. It assumes that the features that can make several bodies make the others."
        )));
    }
    Ok(loss)
}

/// The timeline of `done`, in which each independent result without a record
/// is an import.
fn live_timeline(
    lowered: &LoweredDesign,
    write: &FeatureWrite<'_, '_>,
    done: SerializedFeatures,
) -> Result<WrittenTimeline, CodecError> {
    let mut emitted = emitted_names(&done.sources, &done.records);
    let mut freezes = Vec::new();
    for item in lowered
        .features
        .iter()
        .filter(|item| write.freezes_independent(item))
    {
        let id = &item.feature.id;
        let targets = emitted
            .remove(id)
            .filter(|targets| !targets.is_empty())
            .ok_or_else(|| refuse("missing independent import"))?;
        freezes.push(freeze(
            &lowered.lineage,
            &item.feature,
            &refuse("the operation has no serializer"),
            targets,
            Boundary::around(id, vec![id.clone()]),
        ));
    }
    Ok(WrittenTimeline {
        records: done.records,
        blobs: done.blobs,
        frozen_imports: freezes.len(),
        stored_imports: done.stored_imports,
        cut: 0,
        emitted,
        freezes,
        reported: BTreeSet::new(),
    })
}

/// The timeline in which one STEP import holds the first usable state from the
/// refused feature on, and the features after that state are written, as the
/// design that states them.
fn prefix_cut(
    ir: &CadIr,
    lowered: &LoweredDesign,
    write: &mut FeatureWrite<'_, '_>,
    assembly: &AssemblyPlan,
    body_components: &mut BTreeMap<String, u64>,
    native_err: CodecError,
) -> Result<(LoweredDesign, WrittenTimeline), CodecError> {
    let trigger = write.failed_at.get();
    let mut later = BTreeMap::new();
    let template = std::cell::OnceCell::new();
    let ctx = write.ctx;
    if let (Some(scope), Some(plan)) = (&lowered.scope, planned(ir, lowered, &write.omitted)) {
        for candidate in plan.boundaries(trigger, &ctx.policy().limits) {
            let (boundary, stored) = candidate.map_err(CodecError::ResourceLimit)?;
            let (topology, end) = (stored.topology(), boundary.end());
            let names = body_names(topology);
            let Ok(base) = template.get_or_init(|| super::lower::lower(ir)) else {
                return Err(native_err);
            };
            let mut trial = built_on(base, names.len(), end, 1);
            trial.lineage.partial_sets = lowered.lineage.partial_sets;
            trial.lineage.refused_partial_set = Rc::clone(&lowered.lineage.refused_partial_set);
            let omissions = assembly.omission_losses(ir, &lowered.features);
            trial.lineage.losses.get_mut().extend(omissions);
            trial.lineage.active_bodies.clone_from(&names);
            for (body, name) in topology.bodies.iter().zip(&names) {
                trial.lineage.body_ids.insert(body.id.clone(), name.clone());
            }
            for item in &trial.features {
                if write.omitted.contains(&item.feature.id) {
                    omit_marker(item, &mut trial.lineage, assembly);
                }
            }
            body_components.clear();
            write.start = end;
            let written = serialize_features(ir, &mut trial, write, assembly, body_components);
            let downstream = match written {
                Ok(downstream) => downstream,
                Err(CodecError::ResourceLimit(limit)) => {
                    return Err(CodecError::ResourceLimit(limit));
                }
                Err(error) => {
                    let at = write.failed_at.get();
                    let refused = &lowered.features[at].feature;
                    later.entry(at).or_insert_with(|| {
                        refused_feature(refused, &error, "It moves the cut behind it.")
                    });
                    continue;
                }
            };
            let imported = super::import::boundary_ir(ir, topology, scope);
            let Ok((import, blob)) = super::import::record(
                &imported,
                write.encoding,
                1,
                IMPORT_NAME,
                &names,
                write.exporter,
            ) else {
                continue;
            };
            let freezes = vec![freeze(
                &trial.lineage,
                &lowered.features[trigger].feature,
                &native_err,
                record_name(&import).into_iter().collect(),
                boundary,
            )];
            let passed = later.into_iter().filter(|(at, _)| *at < end);
            let losses = trial.lineage.losses.get_mut();
            losses.extend(passed.map(|(_, loss)| loss));
            let timeline = WrittenTimeline {
                emitted: emitted_names(&downstream.sources, &downstream.records),
                records: std::iter::once(import).chain(downstream.records).collect(),
                blobs: blob.into_iter().chain(downstream.blobs).collect(),
                frozen_imports: 1,
                stored_imports: downstream.stored_imports,
                cut: end,
                freezes,
                reported: BTreeSet::new(),
            };
            return Ok((trial, timeline));
        }
    }
    Err(native_err)
}

fn coverage(
    ir: &CadIr,
    geometry_written: bool,
    sketches: &std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchId>,
    omissions: &Omissions,
    assembly_written: bool,
    appearances: ArenaDisposition,
    records: super::records::Coverage,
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
        saved_views: records.saved_views,
        appearances,
        appearance_bindings: appearances,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: records.physical_materials,
        mass_properties: records.mass_properties,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: DesignArenaDispositions {
            scopes: if omissions.history == HistoryState::Frozen {
                Reported
            } else {
                Written
            },
            containers: if omissions.history == HistoryState::Frozen {
                Reported
            } else {
                Written
            },
            features: if omissions.history == HistoryState::Written {
                Written
            } else {
                Reported
            },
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
            sketch_constraints: if ir
                .design
                .sketch_constraints
                .iter()
                .all(|c| represented(&c.sketch))
            {
                let has_inactive = ir
                    .design
                    .sketch_constraints
                    .iter()
                    .any(|c| matches!(c.active, Some(Dimension::Literal(false))));
                if !omissions.sketches.is_empty() || has_inactive {
                    Reported
                } else {
                    Written
                }
            } else {
                Omitted
            },
            welds: records.welds,
            cable_routes: records.cable_routes,
            configuration_rules: records.configuration_rules,
            motion_studies: records.motion_studies,
            motion_traces: records.motion_traces,
            contact_sets: records.contact_sets,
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

#[cfg(test)]
fn exported(ir: &CadIr, encoding: Encoding, exporter: crate::StepExporter) -> ExportBody {
    crate::test_support::with_context(|ctx| {
        let input = EncodeInput::new(ir, None);
        write(
            ctx,
            input,
            encoding,
            Consumption::NotConsumed,
            Some(exporter),
        )
    })
    .unwrap()
}

pub(super) fn write(
    ctx: &DecodeContext<'_>,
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
        appearances,
        records,
        losses,
        lowering,
    } = build_document(ctx, input.ir(), encoding, step_exporter)?;
    let bytes = if encoding.is_json() {
        let mut out =
            serde_json::to_vec_pretty(&document).map_err(|error| refuse(error.to_string()))?;
        out.push(b'\n');
        out
    } else {
        let marker = format!("{{\"format\":\"{CONTAINER_FORMAT}\"}}");
        let blobs: BTreeMap<_, _> = blob.iter().map(|(path, bytes)| (path, bytes)).collect();
        let blobs = blobs.into_iter().map(|(path, bytes)| {
            Ok((path.as_str(), CompressionMethod::Deflated, bytes.as_slice()))
        });
        super::container(marker.as_bytes(), &document, blobs)?
    };
    let mut body = ExportBody::new(
        bytes,
        EntityCensus {
            counts: input.ir().census(),
            ..EntityCensus::new(CensusBasis::IrArenas)
        },
        WritePath::Synthesized { consumption },
        ArenaCoverage::Declared(coverage(
            input.ir(),
            frozen_imports > 0 || stored_imports > 0,
            &sketches,
            &omissions,
            document.get("components").is_some() || document.get("occurrences").is_some(),
            appearances,
            records,
        )),
        NativeDispositions::dropped("is not written by SolidCraft generation"),
    );
    body.notes = vec![format!(
        "a {} design was generated from {} parameters and {} features",
        design_format(input.ir(), encoding),
        input.ir().design.parameters.len(),
        input.ir().design.features.len()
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
    use crate::package::DOCUMENT_MEMBER;
    use crate::test_support::{run_eval, solidcraft_cli, with_expr, without_assumed_joints};
    use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
    use cadmpeg_ir::design::ops::body::Combine;
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOptions};
    use cadmpeg_ir::design::refs::{EntityRef, Evaluated, RecordRef};
    use cadmpeg_test_support::design::construction;
    use cadmpeg_test_support::design::unread_offset;
    use cadmpeg_test_support::solidcraft::feature;
    use std::collections::BTreeMap;
    use std::io::Cursor;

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
    use cadmpeg_ir::scalar::UnitVector3;
    use cadmpeg_test_support::design;

    #[test]
    fn nested_rollback_refuses_before_dependency_cut() {
        use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
        use cadmpeg_ir::design::feature::Driver;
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
        let grouped = members.iter().cloned().collect();
        assert!(
            matches!(document(&ir, Encoding::Json, Some(super::super::import::test_step_exporter)), Err(CodecError::NotImplemented(reason)) if reason.contains("nested rollback"))
        );
        let root = root.clone();
        ir.design.features[1].driven_by = Some(Driver::Feature(ir.design.features[0].id.clone()));
        ir.design
            .containers
            .retain(|container| container.id() != &root);
        ir.design.containers.push(Container::Unordered {
            id: root,
            name: None,
            kind: UnorderedKind::Group,
            members: grouped,
        });
        let written = document(
            &ir,
            Encoding::Json,
            Some(super::super::import::test_step_exporter),
        )
        .unwrap();
        assert_eq!(written.0["features"][0]["type"], "import");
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
        let body = exported(
            &ir,
            Encoding::Container,
            super::super::import::test_step_exporter,
        );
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
            resolved: Some(vec![EntityRef::Body(id)]),
            ..Picked::new(PickTarget::Native { within: None })
        };
        let target = Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(vec![pick(body1.id.clone())]).unwrap()),
        );
        let tools = Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(vec![pick(body2.id.clone())]).unwrap()),
        );
        design::push_feature(
            &mut ir,
            "Combine",
            FeatureOperation::Combine(Box::new(Combine {
                target: Some(target),
                op: Some(BooleanOp::Cut),
                tools_after: Some(ToolDisposition::Kept),
                ..Combine::new(tools)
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
                content: Some(StateContent {
                    base: StateBase::Evaluation(later.clone()),
                    delta: earlier,
                }),
                ..Evaluation::new(
                    "synthetic:test:evaluation#earlier".try_into().unwrap(),
                    scope.clone(),
                    Evaluated::State(Position::After(Member::Feature(first))),
                    EvaluationStatus::Current,
                )
            },
            Evaluation {
                content: Some(StateContent {
                    base: StateBase::Empty,
                    delta: full,
                }),
                ..Evaluation::new(
                    later,
                    scope,
                    Evaluated::State(Position::After(Member::Feature(second))),
                    EvaluationStatus::Current,
                )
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

    fn point3(x: f64, y: f64, z: f64) -> cadmpeg_ir::scalar::FinitePoint3 {
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).unwrap()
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
            ..ConstructionInput::new()
        }
    }

    fn push_plane(ir: &mut CadIr, plane: Construction<kinds::Plane>) {
        design::push_feature(
            ir,
            "Plane",
            FeatureOperation::Datum(Box::new(Datum::new(DatumElement::Plane(plane)))),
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
        plane.after = vec![PostStep::Translate {
            axis: cadmpeg_ir::design::construction::FrameAxis::X,
            distance: Dimension::Literal(Length::new(1.0).unwrap()),
        }];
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
            FeatureOperation::Datum(Box::new(Datum::new(DatumElement::Plane(construction(
                vec![plane_input(
                    Relation::Offset,
                    xz_origin(),
                    Some(ScalarDimension::Length(split_x)),
                    None,
                )],
                Some(split_frame.clone()),
            ))))),
        );
        design::push_feature(
            &mut ir,
            "SplitFace1",
            FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
                targets: Some(Selection::new(
                    Anchor::Input,
                    Picks::Named(
                        Members::new(vec![Picked {
                            witness: Some(witness_at([20.0, 15.0, 10.0])),
                            ..Picked::new(PickTarget::Entity(TopoName::Generated {
                                kind: NameKind::Face,
                                feature: design::feature_id("Extrude1"),
                                role: Some(GenerationRole::End),
                                generator: None,
                                index: None,
                            }))
                        }])
                        .unwrap(),
                    ),
                )),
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
            }))),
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
        let losses = without_assumed_joints(losses);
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
            FeatureOperation::Split(Box::new(Split::new(SplitMode::Mutual {
                elements: Selection::new(
                    Anchor::Input,
                    Picks::Named(Members::new(Vec::<Picked>::new()).unwrap()),
                ),
                kept: None,
            }))),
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
        FeatureOperation::Pattern(Box::new(Pattern::new(
            PatternSeeds::Features {
                features: design::picked(PickTarget::FeatureResult(design::feature_id(seed))),
                method: Some(PatternMethod::Identical),
            },
            x_layout(
                count,
                Dimension::Literal(Length::new(pitch).expect("pitch")),
            ),
            PatternInstances::Implicit(Vec::new()),
        )))
    }

    fn x_layout(
        count: Dimension<u32>,
        pitch: Dimension<Length>,
    ) -> cadmpeg_ir::design::ops::shared::PatternLayout {
        use cadmpeg_ir::design::ops::shared::{
            LinearLayout, LinearRun, PatternLayout, PatternRun, Spacing,
        };
        PatternLayout::Linear(LinearLayout::new(LinearRun {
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
        }))
    }

    fn translate(seed: &str) -> FeatureOperation {
        use cadmpeg_ir::design::ops::body::{
            TransformBodies, TransformMode, TransformStep, Transformation,
        };
        FeatureOperation::TransformBodies(Box::new(TransformBodies {
            mode: Some(TransformMode::Move),
            ..TransformBodies::new(
                design::picked(PickTarget::FeatureResult(design::feature_id(seed))),
                Transformation {
                    steps: vec![TransformStep::Components {
                        frame: None,
                        delta: [
                            Some(Dimension::Literal(Length::new(30.0).expect("x"))),
                            Some(Dimension::Literal(Length::new(0.0).expect("y"))),
                            Some(Dimension::Literal(Length::new(0.0).expect("z"))),
                        ],
                    }],
                    ..Transformation::new()
                },
            )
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
        let losses = without_assumed_joints(losses);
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
        assert!(
            refusal(document(&ir, Encoding::Json, None)).contains("unresolved pattern direction")
        );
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

    mod assembly_unlock;
    mod external_documents;
    mod live_history;
    mod lowering;
    mod native_unlock;
    mod profile_correctness;
    mod projected_curves;
    mod record_rules;
    mod several_bodies;
    mod split_face_pattern;
    mod stale_import;
    mod stored_base;
}
