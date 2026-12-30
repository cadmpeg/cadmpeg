// SPDX-License-Identifier: Apache-2.0
//! The design operation of one Part Studio feature (§6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;
use std::rc::Rc;

use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, InputReference, InputRole,
    PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::shared::{Law, Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Planar, SketchEntity};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin, Revolve, ScalingLaw,
    SpineLimits, Sweep, SweepControls, SweepOrientation, SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LimitOffset, NativeOptions, SolidOutput, SymmetricMeasure,
    Targets, ThinWall,
};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use serde_json::Value;

use super::{Read, Source};
use crate::loss::OnshapeLossCode;
use crate::reader::features;
use crate::reader::history::OffsetPlane;
use crate::reader::refusal::{Cause, Reading, Refusal};
use crate::reader::selection::Axis;
use crate::reader::thin::Thin;
use crate::reader::topology::InputState;

mod dressup;
mod face_edit;
mod helix;
mod patterns;
pub(in crate::reader::design) mod picks;
mod planes;
pub(super) mod sheet_metal;
mod solid;
mod split;
mod surface;

use picks::selection;

const FULL_TURN_TOLERANCE_RAD: f64 = 1e-12;

pub(super) struct Context<'c, 'a> {
    pub(super) sources: &'c super::Sources<'a>,
    pub(super) sketches: &'c BTreeSet<&'c str>,
    pub(super) entities: &'c std::collections::BTreeMap<&'c str, &'c str>,
    pub(super) preceding: &'c BTreeSet<String>,
    pub(super) seeds: &'c BTreeSet<String>,
    pub(super) curves: &'c [SketchEntity<Planar>],
    pub(super) arrangements: &'c cadmpeg_ir::design::regions::Arrangements,
    pub(super) topology: &'c crate::reader::topology::Inputs<'a>,
}

impl Context<'_, '_> {
    pub(super) fn states_sketch(&self, native: &str) -> bool {
        self.sketches
            .contains(crate::reader::id("sketch", native).as_str())
    }

    fn state(&self, source: &Source<'_>) -> Option<Rc<InputState>> {
        self.topology.input_state(source.ordinal, source.record)
    }

    fn earlier_plane(
        &self,
        source: &Source<'_>,
        native: &str,
    ) -> Reading<crate::reader::sketch::SketchFrame> {
        let id = crate::reader::id("feature", native);
        let plane = self
            .sources
            .features
            .iter()
            .find(|candidate| {
                candidate.id == id
                    && candidate.ordinal < source.ordinal
                    && candidate.suppressed != Some(true)
            })
            .ok_or("the picked plane feature is not an earlier active plane")?;
        match &plane.read {
            Read::Plane(plane) => Ok(plane.support.offset(plane.distance.get())),
            _ => Err("the picked plane feature has no mapped plane".into()),
        }
    }
}

pub(super) struct Fallback {
    pub(super) operation: FeatureOperation,
    pub(super) refusal: Option<Box<(Refusal, OnshapeLossCode)>>,
}

fn sketch(source: &Source<'_>, context: &Context<'_, '_>) -> Option<Reading<FeatureOperation>> {
    let sketches = context.topology.sketches.borrow();
    let sketch = sketches.iter().find(|sketch| sketch.owner == source.id)?;
    Some(if context.sketches.contains(sketch.id.as_str()) {
        Ok(FeatureOperation::Sketch(sketch.id.clone()))
    } else {
        Err("the sketch has no resolved frame and curves".into())
    })
}

pub(super) fn family(kind: &str) -> Option<OperationFamily> {
    spec(kind).map(|(family, _)| family)
}

pub(super) fn independently_projected(record: &Value) -> bool {
    !features::is_custom(record)
        && record
            .get("featureType")
            .and_then(Value::as_str)
            .is_some_and(|kind| match kind {
                "boundarySurface" | "ruledSurface" => true,
                _ => spec(kind).is_some_and(|(_, projected)| projected),
            })
}

fn spec(kind: &str) -> Option<(OperationFamily, bool)> {
    Some(match kind {
        "newSketch" => (OperationFamily::Sketch, false),
        "cPlane" | "mateConnector" => (OperationFamily::Datum, false),
        "extrude" => (OperationFamily::Extrude, true),
        "revolve" => (OperationFamily::Revolve, true),
        "sweep" => (OperationFamily::Sweep, true),
        "loft" => (OperationFamily::Loft, true),
        "rib" => (OperationFamily::Rib, true),
        "fillet" => (OperationFamily::Fillet, true),
        "chamfer" => (OperationFamily::Chamfer, true),
        "shell" => (OperationFamily::Shell, true),
        "draft" => (OperationFamily::Draft, true),
        "thicken" => (OperationFamily::Thicken, true),
        "offsetSurface" => (OperationFamily::Offset, true),
        "hole" => (OperationFamily::Hole, true),
        "linearPattern" | "circularPattern" | "mirror" => (OperationFamily::Pattern, true),
        "curvePattern" => (OperationFamily::Pattern, false),
        "booleanBodies" => (OperationFamily::Combine, true),
        "split" | "splitPart" => (OperationFamily::Split, true),
        "deleteBodies" => (OperationFamily::DeleteBodies, true),
        "transform" => (OperationFamily::TransformBodies, true),
        "moveFace" => (OperationFamily::MoveFaces, true),
        "deleteFace" => (OperationFamily::DeleteFaces, true),
        "replaceFace" => (OperationFamily::ReplaceFaces, false),
        "fill" => (OperationFamily::Patch, true),
        "extendSurface" => (OperationFamily::Extend, true),
        "enclose" => (OperationFamily::BoundaryFill, true),
        "helix" => (OperationFamily::Curve, false),
        kind if kind.starts_with("sheetMetal") => (OperationFamily::SheetMetal, false),
        _ => return None,
    })
}

fn thin(thin: &Thin, source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let mut picks = Vec::with_capacity(thin.curves.len());
    for entity in &thin.curves {
        let Some(sketch) = context.entities.get(entity.as_str()) else {
            return Err("the thin profile's sketch is not stated in the design".into());
        };
        if !context.preceding.contains(*sketch) {
            return Err("the thin profile's sketch does not precede it in the timeline".into());
        }
        picks.push(Picked::new(PickTarget::SketchEntity(entity.clone())));
    }
    let boolean = applied(source, thin.boolean.clone())?;
    Ok(FeatureOperation::Extrude(Box::new(Extrude {
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(thin.reversed)),
        }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(thin.span.clone()),
        ..Extrude::new(
            selection(picks)?,
            SolidOutput {
                body: Some(BodyForm::Thin(ThinWall::new(thin.thickness.clone()))),
                boolean: Some(boolean),
                ..SolidOutput::new()
            },
        )
    })))
}

pub(super) fn project<'a>(
    source: &Source<'a>,
    context: &Context<'_, 'a>,
) -> Result<FeatureOperation, Fallback> {
    let mut projected = read(source, context);
    if let Read::Frozen(snapshot) = &source.read {
        let operation = match &mut projected {
            Ok(operation) => operation,
            Err(fallback) => &mut fallback.operation,
        };
        keep_snapshot(operation, snapshot);
    }
    projected
}

fn keep_snapshot(operation: &mut FeatureOperation, snapshot: &Value) {
    let (FeatureOperation::Native { native_options, .. }
    | FeatureOperation::Unresolved { native_options, .. }
    | FeatureOperation::Stored { native_options, .. }) = operation
    else {
        return;
    };
    if let (Some(key), Some(value)) = (
        cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
            "bodydetails",
        ),
        cadmpeg_core::text::NonBlankString::new(snapshot.to_string()),
    ) {
        native_options.insert(
            key,
            cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(value)),
        );
    }
}

fn read<'a>(source: &Source<'a>, context: &Context<'_, 'a>) -> Result<FeatureOperation, Fallback> {
    if let Ok(scope) = features::parameter(source.record, "booleanScope") {
        if crate::reader::rows(scope, "queries").is_err() {
            return Err(Fallback {
                operation: native(source, source.stored()),
                refusal: Some(Box::new((
                    Refusal::form("booleanScope queries is malformed"),
                    OnshapeLossCode::ScopeMalformed,
                ))),
            });
        }
    }
    let kind = source.kind();
    if let Read::Thin(wall) = &source.read {
        return thin(wall, source, context).map_err(|refusal| unresolved(source, refusal));
    }
    if !features::is_custom(source.record) {
        if Source::independently_projected(source.record)
            || kind.is_some_and(|value| value.starts_with("sheetMetal"))
        {
            distinct_parameters(source.record)
                .map_err(|reason| unresolved(source, Refusal::new(Cause::Parameters, reason)))?;
        }
        let typed = match kind {
            Some(kind) if kind.starts_with("sheetMetal") => {
                return sheet_metal::project(source, context).map_err(|refusal| {
                    if matches!(refusal.cause, Cause::Parameter(_) | Cause::Parameters) {
                        unresolved(source, refusal)
                    } else {
                        Fallback {
                            operation: native(source, source.stored()),
                            refusal: Some(Box::new((refusal, OnshapeLossCode::SheetMetalNative))),
                        }
                    }
                });
            }
            Some("moveFace") => {
                return face_edit::move_face(source, context).map_err(|refusal| Fallback {
                    operation: family_operation(source, Some(OperationFamily::MoveFaces)),
                    refusal: Some(Box::new((refusal, OnshapeLossCode::MoveFaceNative))),
                });
            }
            Some("modifyFillet") => {
                return Err(Fallback {
                    operation: native(source, source.stored()),
                    refusal: Some(Box::new((
                        Refusal::form("modifying an existing fillet radius or removing a fillet has no exact CADIR fillet operation"),
                        OnshapeLossCode::ModifyFilletNative,
                    ))),
                });
            }
            Some("cPlane") if source.tag("cplaneType") != Some("OFFSET") => {
                Some(planes::project(source, context))
            }
            Some("linearPattern" | "circularPattern") => Some(patterns::project(source, context)),
            Some("split" | "splitPart" | "deleteFace") => Some(split::project(source, context)),
            Some("extrude") => Some(extrude(source, context)),
            Some("revolve") => Some(revolve(source, context)),
            Some("fillet") => Some(dressup::fillet(source, context)),
            Some("chamfer") => Some(dressup::chamfer(source, context)),
            Some("hole") => Some(dressup::hole(source, context)),
            Some("helix") => Some(helix::standalone(source, context)),
            Some("sweep") => Some(sweep(source, context)),
            Some("loft") => Some(loft(source, context)),
            Some("shell") => Some(dressup::shell(source, context)),
            Some("offsetSurface") => Some(surface::offset(source, context)),
            Some("extendSurface") => Some(surface::extend(source)),
            Some("fill" | "boundarySurface" | "ruledSurface") => {
                return Err(surface::native(source));
            }
            Some("booleanBodies") => Some(combine(source, context)),
            Some("deleteBodies") => Some(solid::delete(source)),
            Some("transform") => Some(solid::transform(source, context)),
            Some("mirror") => Some(solid::mirror(source, context)),
            Some("thicken") => Some(solid::thicken(source, context)),
            Some("draft" | "rib" | "enclose") => Some(solid::unmapped(source)),
            Some("importDerived" | "derived") => Some(linked(source)),
            _ => None,
        };
        if let Some(typed) = typed {
            return typed.map_err(|refusal| unresolved(source, refusal));
        }
    }
    if let Some(sketch) = sketch(source, context) {
        return sketch.map_err(|refusal| refused(source, Some(OperationFamily::Sketch), refusal));
    }
    match &source.read {
        Read::Plane(plane) => {
            offset_plane(*plane, source).map_err(|refusal| unresolved(source, refusal))
        }
        Read::Variable => Err(Fallback {
            operation: native(source, source.unread()),
            refusal: None,
        }),
        Read::Refused | Read::Thin(_) | Read::Frozen(_) => Err(Fallback {
            operation: family_operation(source, source.kind().and_then(family)),
            refusal: None,
        }),
        Read::Stated => Err(Fallback {
            operation: native(source, source.stored()),
            refusal: Some(Box::new((
                "the design does not state the derived feature's captured design".into(),
                OnshapeLossCode::DesignOperationNative,
            ))),
        }),
    }
}

fn distinct_parameters(record: &Value) -> crate::reader::Mapping<()> {
    let mut seen = BTreeSet::new();
    for parameter in crate::reader::rows(record, "parameters")? {
        if !seen.insert(crate::reader::text(parameter, "parameterId")?) {
            return Err("feature parameter keys repeat".into());
        }
    }
    Ok(())
}

fn bound<Q>(parameter: Option<ParameterId>, value: Q) -> Dimension<Q> {
    parameter.map_or(Dimension::Literal(value), Dimension::Parameter)
}

fn native(source: &Source<'_>, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
            source.kind().unwrap_or("feature"),
        )
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("onshape:feature")),
        marker: None,
        geometry: None,
        native_options,
        source_settings: NativeOptions::new(),
    }
}

fn family_operation(source: &Source<'_>, family: Option<OperationFamily>) -> FeatureOperation {
    match family {
        Some(family) => FeatureOperation::Unresolved {
            family,
            native_options: source.stored(),
            source_settings: NativeOptions::new(),
        },
        None => native(source, source.stored()),
    }
}

fn unresolved(source: &Source<'_>, refusal: Refusal) -> Fallback {
    refused(source, source.kind().and_then(family), refusal)
}

fn refused(source: &Source<'_>, family: Option<OperationFamily>, refusal: Refusal) -> Fallback {
    let operation = family_operation(source, family);
    let code = if refusal.cause == Cause::BodyFaceProfile {
        OnshapeLossCode::ExtrudeBodyFaceUnsupported
    } else if source.kind() == Some("shell")
        && refusal.cause != Cause::Parameters
        && features::shell_record_valid(source.record)
    {
        OnshapeLossCode::ShellNotSupported
    } else if source.kind() == Some("sweep")
        && !matches!(refusal.cause, Cause::Parameters | Cause::PathBudget)
    {
        OnshapeLossCode::SweepNotSupported
    } else if refusal.cause == Cause::Absent
        && matches!(source.kind(), Some("linearPattern" | "circularPattern"))
    {
        OnshapeLossCode::PatternDefaultMissing
    } else if matches!(
        refusal.cause,
        Cause::Parameters | Cause::Parameter(_) | Cause::Absent
    ) {
        OnshapeLossCode::DesignOperationUnresolved
    } else if source.kind() == Some("hole") && refusal.reason.starts_with("versioned hole row ") {
        OnshapeLossCode::HoleVersionUnsupported
    } else if source.kind() == Some("cPlane") {
        OnshapeLossCode::PlaneNotSupported
    } else if source.kind() == Some("loft") {
        OnshapeLossCode::LoftNotSupported
    } else if matches!(refusal.cause, Cause::Form) && refusal.reason.starts_with("centered pattern")
    {
        OnshapeLossCode::PatternCenteredUnresolved
    } else if matches!(source.kind(), Some("linearPattern" | "circularPattern")) {
        OnshapeLossCode::PatternNotSupported
    } else if matches!(source.kind(), Some("split" | "splitPart" | "deleteFace")) {
        OnshapeLossCode::SplitDeleteFaceNotSupported
    } else if let Some(code) = solid::loss(source.kind()).filter(|_| refusal.cause == Cause::Form) {
        code
    } else if matches!(operation, FeatureOperation::Unresolved { .. }) {
        OnshapeLossCode::DesignOperationUnresolved
    } else {
        OnshapeLossCode::DesignOperationNative
    };
    Fallback {
        operation,
        refusal: Some(Box::new((refusal, code))),
    }
}

fn boolean(source: &Source<'_>) -> Reading<Boolean> {
    let op = features::operation(source.record)?;
    source.usage.account(&["operationType"]);
    applied(source, op)
}

fn applied(source: &Source<'_>, op: Option<BooleanOp>) -> Reading<Boolean> {
    let Some(op) = op else {
        source.usage.account(&["defaultScope", "booleanScope"]);
        return Ok(Boolean::NewBody);
    };
    Ok(Boolean::Apply {
        op,
        targets: Some(targets(source, "defaultScope", "booleanScope")?),
    })
}

pub(super) fn unread_targets(
    source: &Source<'_>,
    key: &'static str,
    parameter: &serde_json::Value,
) -> Targets {
    source.usage.remark(key, picks::UNREADABLE);
    let native = parameter
        .get("queries")
        .and_then(serde_json::Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    row.get("queryString")
                        .and_then(serde_json::Value::as_str)
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>()
        })
        .filter(|texts| !texts.is_empty())
        .or_else(|| parameter.get("queries").map(|raw| vec![raw.to_string()]))
        .and_then(|texts| texts.try_into().ok());
    Targets::Selected(cadmpeg_ir::design::selection::Selection {
        native,
        ..cadmpeg_ir::design::selection::Selection::new(
            Anchor::Input,
            cadmpeg_ir::design::selection::Picks::Unread,
        )
    })
}

fn targets(source: &Source<'_>, default: &'static str, key: &'static str) -> Reading<Targets> {
    if source.flag(default)? || features::parameter(source.record, default).is_err() {
        source.usage.account(&[key]);
        return Ok(Targets::All);
    }
    let Ok(parameter) = features::parameter(source.record, key) else {
        return Ok(Targets::unread(Anchor::Input));
    };
    let ids = picks::references(source, key)?;
    if ids.is_empty() && crate::reader::query::has_unresolved_ids(parameter) {
        return Ok(unread_targets(source, key, parameter));
    }
    Ok(Targets::Selected(picks::native_ids(
        &ids,
        Some((source, key)),
    )?))
}

fn source_profile(
    source: &Source<'_>,
    key: &'static str,
    context: &Context<'_, '_>,
) -> Reading<cadmpeg_ir::design::selection::OrderedSelection> {
    if source
        .record
        .get("featureType")
        .and_then(serde_json::Value::as_str)
        == Some("extrude")
        && key == "entities"
        && features::body_face_profile(source.record, key)?
    {
        if source.tag("endBound") == Some("UP_TO_NEXT") {
            return Err(Refusal::new(
                Cause::BodyFaceProfile,
                "UP_TO_NEXT from a body face is not supported yet",
            ));
        }
        features::face_profile(source.record, source.ordinal, context.topology)?;
        return picks::face_profile(source, context);
    }
    let profile = features::profile(source.record, key, context.topology)?;
    let picks = picks::profile(&profile, context)?;
    source.usage.account(&[key]);
    Ok(picks)
}

fn signed_value<Q>(
    source: &Source<'_>,
    key: &'static str,
    parameter: Option<ParameterId>,
    convert: impl FnOnce(f64) -> Option<Q>,
    reverse: bool,
) -> Reading<Dimension<Q>> {
    let dimension = match parameter {
        Some(id) if reverse => Dimension::Negated(id),
        Some(id) => Dimension::Parameter(id),
        None => Dimension::Literal(
            source.quantity_value(key, |value| convert(if reverse { -value } else { value }))?,
        ),
    };
    source.usage.account(&[key]);
    Ok(dimension)
}

fn positive_length(
    source: &Source<'_>,
    key: &'static str,
    role: &str,
) -> Reading<Dimension<PositiveLength>> {
    if source.quantities.contains_key(key) {
        source.quantity_value(key, PositiveLength::new)?;
    }
    signed_value(
        source,
        key,
        source.owned_parameter(role),
        PositiveLength::new,
        false,
    )
}

fn signed_length(
    source: &Source<'_>,
    key: &'static str,
    parameter: Option<ParameterId>,
    reverse: bool,
) -> Reading<Dimension<Length>> {
    signed_value(source, key, parameter, Length::new, reverse)
}

fn signed_angle(
    source: &Source<'_>,
    key: &'static str,
    parameter: Option<ParameterId>,
    reverse: bool,
) -> Reading<Dimension<Angle>> {
    signed_value(source, key, parameter, Angle::new, reverse)
}

fn second_end(
    source: &Source<'_>,
    parameter: Option<ParameterId>,
    reversed: bool,
) -> Reading<Option<Limit<Length>>> {
    Ok(Some(match source.tag("secondDirectionBound") {
        Some("BLIND") => Limit::Amount(signed_length(
            source,
            "secondDirectionDepth",
            parameter,
            source.flag("secondDirectionOppositeDirection")? != reversed,
        )?),
        Some("THROUGH_ALL") => Limit::ThroughAll,
        Some("UP_TO_NEXT") => Limit::Next,
        _ => return Ok(None),
    }))
}

fn extrude(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let body = match source.tag("bodyType") {
        Some("SOLID") => BodyForm::Solid,
        Some("SURFACE") => BodyForm::Sheet,
        _ => return Err("bodyType is outside the solid and surface extrusion forms".into()),
    };
    source
        .usage
        .ignore_value(&["domain"], &Value::from("MODEL"));
    source.usage.ignore_false(&["hasExtrudeDirection"]);
    if source.peek_flag("hasExtrudeDirection") == Ok(false) {
        source.usage.account(&["extrudeDirection"]);
    }
    if source
        .peek_tag("domain")
        .is_none_or(|domain| domain == "MODEL")
    {
        source.usage.account(&["flatOperationType"]);
    }
    source.usage.account(&[
        "wallShape",
        "midplane",
        "flipWall",
        "thickness",
        "thickness1",
        "thickness2",
    ]);
    if matches!(body, BodyForm::Sheet) {
        source
            .usage
            .account(&["entities", "operationType", "defaultScope", "booleanScope"]);
    } else {
        source.usage.account(&[
            "surfaceEntities",
            "surfaceOperationType",
            "defaultSurfaceScope",
            "booleanSurfaceScope",
        ]);
    }
    let profile = source_profile(
        source,
        if matches!(body, BodyForm::Sheet) {
            "surfaceEntities"
        } else {
            "entities"
        },
        context,
    )?;
    let distance =
        |key, role, reverse| signed_length(source, key, source.owned_parameter(role), reverse);
    features::check_symmetric_bound(source.record)?;
    let symmetric = source.symmetric_extrude()?;
    let bound = source.tag("endBound");
    if matches!(bound, Some("BLIND" | "THROUGH_ALL" | "SYMMETRIC")) {
        source.usage.account(&["symmetric"]);
    } else {
        source.usage.ignore_false(&["symmetric"]);
    }
    for (key, active_bound) in [
        ("depth", "BLIND"),
        ("endBoundEntityFace", "UP_TO_SURFACE"),
        ("endBoundEntityBody", "UP_TO_BODY"),
        ("endBoundEntityVertex", "UP_TO_VERTEX"),
    ] {
        if bound != Some(active_bound) {
            source.usage.account(&[key]);
        }
    }
    let end_offset_active = matches!(bound, Some("UP_TO_NEXT" | "UP_TO_SURFACE" | "UP_TO_BODY"));
    if !end_offset_active {
        source.usage.account(&["hasOffset"]);
    } else if bound == Some("UP_TO_NEXT") {
        source.usage.ignore_false(&["hasOffset"]);
    }
    if !end_offset_active || source.peek_flag("hasOffset") == Ok(false) {
        source
            .usage
            .account(&["offsetDistance", "offsetOppositeDirection"]);
    }
    let end = match bound {
        Some("BLIND" | "SYMMETRIC") => Limit::Amount(distance(
            "depth",
            if symmetric {
                "TotalDistance"
            } else {
                "AlongDistance"
            },
            false,
        )?),
        Some("THROUGH_ALL") => Limit::ThroughAll,
        Some("UP_TO_NEXT") => Limit::Next,
        Some(bound @ ("UP_TO_SURFACE" | "UP_TO_BODY")) => {
            let key = if bound == "UP_TO_SURFACE" {
                "endBoundEntityFace"
            } else {
                "endBoundEntityBody"
            };
            let offset = source
                .flag("hasOffset")?
                .then(|| {
                    source.assume(
                        OnshapeLossCode::LimitOffsetSideAssumed,
                        "offsetOppositeDirection false is read as an offset against the extrusion direction (ONSHAPE-047)",
                    );
                    distance(
                        "offsetDistance",
                        "LimitOffset",
                        !source.flag("offsetOppositeDirection")?,
                    )
                    .map(LimitOffset::Translated)
                })
                .transpose()?;
            let plane = if offset.is_none() {
                picks::plane_construction(source, key, false)?
            } else {
                None
            };
            if let Some(plane) = plane {
                Limit::ToPlane(plane)
            } else {
                Limit::ToGeometry {
                    target: match picks::datum_native(source, key)? {
                        Some(target) => target,
                        None => picks::selected_in(source, key, context.state(source).as_deref())?,
                    },
                    offset,
                    extend: (bound == "UP_TO_SURFACE").then_some(Dimension::Literal(true)),
                    far: None,
                }
            }
        }
        _ => return Err("endBound is outside the admitted extrusion limits".into()),
    };
    source.usage.account(&["oppositeDirection"]);
    let reversed = source.flag(features::extrude_reversal_key(source.record))?;
    let second = !symmetric && source.flag("hasSecondDirection")?;
    if !second {
        source.usage.account(&[
            "hasSecondDirection",
            "secondDirectionBound",
            "hasSecondDirectionDraft",
        ]);
    }
    let second_bound = second.then(|| source.tag("secondDirectionBound")).flatten();
    for (key, active_bound) in [
        ("secondDirectionDepth", "BLIND"),
        ("secondDirectionBoundEntityFace", "UP_TO_SURFACE"),
        ("secondDirectionBoundEntityBody", "UP_TO_BODY"),
        ("secondDirectionBoundEntityVertex", "UP_TO_VERTEX"),
    ] {
        if second_bound != Some(active_bound) {
            source.usage.account(&[key]);
        }
    }
    if !second {
        source.usage.account(&[
            "secondDirectionOppositeDirection",
            "secondDirectionOppositeExtrudeDirection",
        ]);
    }
    let second_offset_active = second_bound == Some("UP_TO_NEXT");
    if second_offset_active {
        source.usage.ignore_false(&["hasSecondDirectionOffset"]);
    } else {
        source.usage.account(&["hasSecondDirectionOffset"]);
    }
    if !second_offset_active || source.peek_flag("hasSecondDirectionOffset") == Ok(false) {
        source.usage.account(&[
            "secondDirectionOffsetDistance",
            "secondDirectionOffsetOppositeDirection",
        ]);
    }
    let span = features::assemble_extrusion_span(
        end,
        symmetric,
        second.then(|| {
            second_end(source, source.owned_parameter("AgainstDistance"), reversed)?.ok_or_else(
                || Refusal::from("secondDirectionBound is outside the admitted extrusion limits"),
            )
        }),
    )?;
    let span_unresolved = (bound == Some("UP_TO_NEXT")
        && source.peek_flag("hasOffset") != Ok(false))
        || (second_offset_active && source.peek_flag("hasSecondDirectionOffset") != Ok(false));
    let origin = if source.flag("startOffset")? {
        match source.tag("startOffsetBound") {
            Some("BLIND") => {
                source.usage.account(&["startOffsetEntity"]);
                ExtrudeOrigin::Offset(distance(
                    "startOffsetDistance",
                    "StartOffset",
                    source.flag("startOffsetOppositeDirection")?,
                )?)
            }
            Some("ENTITY") => {
                source.usage.account(&["startOffsetDistance"]);
                source.usage.account(&["startOffsetOppositeDirection"]);
                match picks::plane_construction(source, "startOffsetEntity", false)? {
                    Some(plane) => ExtrudeOrigin::Plane(plane),
                    None => ExtrudeOrigin::Faces {
                        faces: picks::selected_in(
                            source,
                            "startOffsetEntity",
                            context.state(source).as_deref(),
                        )?,
                        offset: None,
                    },
                }
            }
            _ => return Err("startOffsetBound does not name an admitted start".into()),
        }
    } else {
        source.usage.account(&[
            "startOffsetBound",
            "startOffsetDistance",
            "startOffsetOppositeDirection",
            "startOffsetEntity",
        ]);
        ExtrudeOrigin::ProfilePlane
    };
    let boolean = if matches!(body, BodyForm::Sheet) {
        surface::boolean(source, source.tag("surfaceOperationType").or(Some("NEW")))?
    } else {
        boolean(source)?
    };
    let draft_angle =
        |key, role, inward: bool| signed_angle(source, key, source.owned_parameter(role), !inward);
    let end_draft = source
        .flag("hasDraft")?
        .then(|| {
            draft_angle(
                "draftAngle",
                "DraftAngle",
                source.flag("draftPullDirection")?,
            )
        })
        .transpose()?;
    if end_draft.is_none() {
        source.usage.account(&["draftAngle", "draftPullDirection"]);
    }
    let second_draft = second && source.flag("hasSecondDirectionDraft")?;
    if !second_draft {
        source.usage.account(&[
            "secondDirectionDraftAngle",
            "secondDirectionDraftPullDirection",
        ]);
    }
    let start_draft = second_draft
        .then(|| {
            draft_angle(
                "secondDirectionDraftAngle",
                "AgainstDraftAngle",
                source.flag("secondDirectionDraftPullDirection")?,
            )
        })
        .transpose()?;
    if end_draft.is_some() || start_draft.is_some() {
        source.assume(
            OnshapeLossCode::DraftSideAssumed,
            "a draft pull direction flag of true is read as a section that narrows away from the sketch plane (ONSHAPE-047)",
        );
    }
    let draft = ExtrudeDraft::for_span(
        Some(&span),
        end_draft,
        start_draft,
        symmetric,
        Some(DraftNeutral::Origin),
        None,
    );
    Ok(FeatureOperation::Extrude(Box::new(Extrude {
        direction: (source.peek_flag("hasExtrudeDirection") == Ok(false)).then_some(
            ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            },
        ),
        origin: Some(origin),
        span: (!span_unresolved).then_some(span),
        draft,
        ..Extrude::new(
            profile,
            SolidOutput {
                body: Some(body),
                boolean: Some(boolean),
                ..SolidOutput::new()
            },
        )
    })))
}

fn revolve(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let sheet = match source.tag("bodyType") {
        Some("SOLID") => false,
        Some("SURFACE") => true,
        _ => return Err("bodyType is outside the solid and surface revolve forms".into()),
    };
    source.usage.account(&[
        "wallShape",
        "midplane",
        "flipWall",
        "thickness",
        "thickness1",
        "thickness2",
    ]);
    let output_boolean = if sheet {
        source
            .usage
            .account(&["entities", "operationType", "defaultScope", "booleanScope"]);
        let word = source.tag("surfaceOperationType");
        if word == Some("ADD") {
            source.required_flag("defaultSurfaceScope")?;
        }
        surface::boolean(source, word)?
    } else {
        source.usage.account(&[
            "surfaceEntities",
            "surfaceOperationType",
            "defaultSurfaceScope",
            "booleanSurfaceScope",
        ]);
        boolean(source)?
    };
    let profile = source_profile(
        source,
        if sheet { "surfaceEntities" } else { "entities" },
        context,
    )?;
    let queries = features::queries(source.record, "axis")?;
    let sketch_axis = queries.iter().any(|query| {
        crate::reader::query::resolved(query)
            .is_ok_and(|query| query["queryType"] == "SKETCH_ENTITY")
    });
    let axis = if sketch_axis {
        features::sketch_axis(source.record, &context.topology.sketches.borrow())?
    } else {
        features::load(context.topology, source.ordinal, source.record)?
            .axis(source.record, "axis")
            .map_err(|reason| Refusal::new(Cause::Axis, reason))?
    };
    let axis = axis_construction(&axis)?;
    source.usage.account(&["axis"]);
    let reverse = source.peek_flag("oppositeDirection")?;
    let angle =
        |key, role, reverse| signed_angle(source, key, source.owned_parameter(role), reverse);
    let revolve_type = source.peek_tag("revolveType");
    let full = revolve_type == Some("FULL") || source.flag("fullRevolve")?;
    let end_bound = source.peek_tag("endBound");
    let blind = revolve_type == Some("ONE_DIRECTION")
        || end_bound == Some("BLIND")
        || end_bound.is_none() && features::parameter(source.record, "fullRevolve").is_ok();
    if !full
        && source
            .quantity_value("angle", Some)
            .is_ok_and(|angle| angle < 0.0)
    {
        return Err(features::negative_angle());
    }
    source.usage.ignore_false(&[
        "endBoundHasOffset",
        "startBoundHasOffset",
        "startOppositeDirection",
    ]);
    let end = if full {
        source.usage.account(&[
            "angle",
            "endBound",
            "hasStartBound",
            "fullRevolve",
            "oppositeDirection",
        ]);
        if revolve_type == Some("FULL") {
            source.usage.account(&["revolveType"]);
        }
        Limit::ThroughAll
    } else if blind {
        if revolve_type == Some("ONE_DIRECTION") {
            source.usage.account(&["revolveType"]);
        }
        if end_bound == Some("BLIND") {
            source.usage.account(&["endBound"]);
        }
        source.usage.account(&["oppositeDirection"]);
        let amount = angle("angle", "AlongAngle", reverse)?;
        if matches!(amount, Dimension::Literal(angle) if
            (angle.get().abs() - std::f64::consts::TAU).abs() <= FULL_TURN_TOLERANCE_RAD)
        {
            Limit::ThroughAll
        } else {
            Limit::Amount(amount)
        }
    } else {
        return Err("endBound does not name a full or blind revolve".into());
    };
    let span = match end {
        Limit::Amount(total) if source.flag("symmetric")? => {
            source
                .usage
                .account(&["hasStartBound", "startBound", "angleBack"]);
            Span::symmetric(total, SymmetricMeasure::Total)
        }
        end if !full && source.flag("hasStartBound")? => {
            if source.tag("startBound") != Some("BLIND") {
                return Err("startBound does not name a blind revolve".into());
            }
            // `angleBack` runs forward to the start, so a start behind the end
            // is one turn less against the direction.
            let back = source.quantity_value("angleBack", Some);
            let behind = back.is_ok_and(|back| {
                source
                    .quantity_value("angle", Some)
                    .is_ok_and(|end| back >= end)
            });
            let start = if behind {
                Dimension::Literal(source.quantity_value("angleBack", |back| {
                    let against = std::f64::consts::TAU - back;
                    Angle::new(if reverse { -against } else { against })
                })?)
            } else {
                angle("angleBack", "AgainstAngle", !reverse)?
            };
            source.usage.remark(
                "angleBack",
                "is read as the angle, in the direction of the turn, at which the revolve starts",
            );
            Span::between(Limit::Amount(start), end)
        }
        end => {
            source.usage.account(&["startBound", "angleBack"]);
            Span::one_side(end)
        }
    };
    source.usage.ignore_false(&["symmetric"]);
    Ok(FeatureOperation::Revolve(Box::new(Revolve {
        axis: Some(axis),
        span: Some(span),
        ..Revolve::new(
            profile,
            SolidOutput {
                body: Some(if sheet {
                    BodyForm::Sheet
                } else {
                    BodyForm::Solid
                }),
                boolean: Some(output_boolean),
                ..SolidOutput::new()
            },
        )
    })))
}

fn axis_construction(axis: &Axis) -> Reading<Construction<kinds::Axis>> {
    let direction = FiniteVector3::new(axis.direction.into())
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or("the revolve axis is degenerate")?;
    let mut inputs = Vec::new();
    if let Some((_, line)) = &axis.line {
        inputs.push(ConstructionInput::coincident(selection(vec![
            Picked::new(PickTarget::SketchEntity(line.clone())),
        ])?));
    }
    Ok(Construction::new(
        inputs,
        Some(AxisValue {
            origin: FinitePoint3::new(axis.origin.into())
                .ok_or("the revolve axis origin is not finite")?,
            direction,
        }),
    ))
}

/// An offset input on the resolved support plane (§6.2).
fn offset_plane(
    OffsetPlane {
        support,
        distance,
        axis_assumed,
    }: OffsetPlane,
    source: &Source<'_>,
) -> Reading<FeatureOperation> {
    let resolved = support.offset(distance.get()).plane()?;
    let parameter = source.owned_parameter("OffsetDistance");
    let reversed = source.flag("oppositeDirection")?;
    let distance = signed_length(source, "offset", parameter, reversed)?;
    let support = Construction::<kinds::Plane>::new(
        picks::support(source, "entities")?,
        Some(support.plane()?),
    );
    if axis_assumed {
        source.assume(
            OnshapeLossCode::PlaneAxisAssumed,
            crate::reader::planes::FACE_AXIS_ASSUMED,
        );
    }
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Built(Box::new(AnyConstruction::Plane(
            support,
        )))),
        value: Some(ScalarDimension::Length(distance)),
        ..ConstructionInput::new()
    };
    Ok(planes::datum(
        source,
        Construction::new(vec![input], Some(resolved)),
    ))
}

fn sweep(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    crate::reader::sweep::validate_record(source.record)?;
    if source.tag("bodyType") != Some("SOLID") {
        return Err("bodyType is outside the solid sweep form".into());
    }
    source.usage.account(&[
        "surfaceProfiles",
        "surfaceOperationType",
        "defaultSurfaceScope",
        "booleanSurfaceScope",
        "wallShape",
        "midplane",
        "thickness",
        "thickness1",
        "thickness2",
        "flipWall",
    ]);
    source
        .usage
        .ignore_false(&["extendToFullPath", "trimEnds", "keepProfileOrientation"]);
    let (profile, path) = if let Some(helix) = helix::swept_path(source, context)? {
        (
            features::profile(source.record, "profiles", context.topology)?,
            selection(vec![Picked::new(PickTarget::FeatureResult(helix))])?,
        )
    } else {
        let (profile, mut path, directed) =
            crate::reader::sweep::operands(source.record, "profiles", context.topology)?;
        if !directed {
            source.assume(
                OnshapeLossCode::SweepPathDirectionAssumed,
                "the path curves do not state one direction; the path runs the way in which more of them run forward",
            );
        }
        if source.flag("pathOppositeDirection")? {
            path.entities.reverse();
        }
        (profile, picks::path(&path, context)?)
    };
    source.usage.account(&["profiles", "path"]);
    let profile_control = source.tag("profileControl");
    source
        .usage
        .ignore_empty_queries(&["lockFaces", "lockDirectionQuery"]);
    let orientation = match profile_control {
        None => None,
        Some("NONE") => Some(SweepOrientation::FollowPath),
        Some("KEEP_ORIENTATION") => Some(SweepOrientation::Fixed),
        Some("LOCK_FACES") => Some(SweepOrientation::Surface(picks::selected_in(
            source,
            "lockFaces",
            context.state(source).as_deref(),
        )?)),
        Some("LOCK_DIRECTION") => {
            let axis = features::load(context.topology, source.ordinal, source.record)?
                .axis(source.record, "lockDirectionQuery")?;
            let direction = FiniteVector3::new(axis.direction.into())
                .and_then(UnitVector3::normalized_nonzero)
                .ok_or("lockDirectionQuery is degenerate")?;
            let input = ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Parallel,
                }),
                reference: Some(InputReference::Picks(picks::selected(
                    source,
                    "lockDirectionQuery",
                )?)),
                ..ConstructionInput::new()
            };
            Some(SweepOrientation::Direction(Construction::new(
                vec![input],
                Some(direction),
            )))
        }
        _ => return Err("profileControl does not name a supported sweep orientation".into()),
    };
    let can_twist = !matches!(
        orientation,
        Some(SweepOrientation::Surface(_) | SweepOrientation::Direction(_))
    );
    source.flag("hasScale")?;
    let scaling = source
        .quantity_active("scaleFactor")
        .then(|| {
            Ok::<_, Refusal>(ScalingLaw::Law(Law::Linear {
                start: Some(Dimension::Literal(FiniteReal::ONE)),
                end: Some(signed_value(
                    source,
                    "scaleFactor",
                    source.owned_parameter("ScaleFactor"),
                    FiniteReal::new,
                    false,
                )?),
            }))
        })
        .transpose()?;
    if scaling.is_none() {
        source.usage.account(&["scaleFactor"]);
    } else {
        source.assume(
            OnshapeLossCode::SweepScaleAssumed,
            "the sweep uses a linear ramp from unity to the stored end scale",
        );
    }
    let section = SweepSection::Profile(picks::profile(&profile, context)?);
    let output = SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(boolean(source)?),
        ..SolidOutput::new()
    };
    if !(can_twist && source.peek_flag("hasTwist")?) {
        source
            .usage
            .account(&["hasTwist", "twistType", "angle", "turns", "pitch", "ccw"]);
    }
    Ok(FeatureOperation::Sweep(Box::new(Sweep::new(
        section,
        path,
        SweepControls {
            orientation,
            scaling,
            ..SweepControls::new()
        },
        SpineLimits::new(),
        output,
    ))))
}

fn combine(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let crate::reader::derived::BooleanInputs {
        operation,
        keep,
        target,
        tools,
    } = crate::reader::derived::boolean_inputs(
        source.record,
        source.ordinal,
        context.topology,
        Some(&source.usage),
    )?;
    Ok(FeatureOperation::Combine(Box::new(Combine {
        target: (!target.is_empty())
            .then(|| picks::bodies(&target))
            .transpose()?,
        op: Some(match operation {
            "UNION" => BooleanOp::Join,
            "SUBTRACTION" => BooleanOp::Cut,
            "INTERSECTION" => BooleanOp::Intersect,
            _ => return Err("the Boolean operation is not supported yet".into()),
        }),
        tools_after: Some(if keep {
            ToolDisposition::Kept
        } else {
            ToolDisposition::Consumed
        }),
        ..Combine::new(picks::bodies(&tools)?)
    })))
}

fn linked(source: &Source<'_>) -> Reading<FeatureOperation> {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::feature::{Link, StoredOrigin};
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::{
        DefinitionRef, Members, PickContext, Picked, Picks, SetSelection,
    };

    if let Read::Frozen(snapshot) = &source.read {
        let bodies = crate::reader::rows(snapshot, "bodies")?
            .iter()
            .map(|body| {
                let native = crate::reader::text(body, "id")?;
                cadmpeg_ir::ids::BodyId::mint(crate::reader::id("body", native))
                    .map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, String>>()?;
        source.usage.account(&[
            "partStudio",
            "newUI",
            "preserveActiveSheetMetal",
            "location",
            "placement",
            "mateConnectorIndex",
            "mateConnectorId",
            "mateConnectorIndexInFeature",
            "includeMateConnectors",
            "includeProperties",
            "parts",
            "buildFunction",
        ]);
        return Ok(FeatureOperation::Stored {
            bodies: Some(bodies),
            tessellations: Vec::new(),
            origin: StoredOrigin::Imported {},
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        });
    }
    let (document, version, element) = match &source.derived {
        Some(captured) => (
            captured.document_id.as_str(),
            captured.version_id.as_str(),
            captured.element_id.as_str(),
        ),
        None => crate::reader::derived::reference(source.record)?,
    };
    let part_studio = features::parameter(source.record, "partStudio")?;
    source.usage.account(&["partStudio"]);
    let modern = source.peek_flag("newUI") != Ok(false)
        || features::parameter(source.record, "newUI").is_err();
    if modern
        && part_studio.get("partQuery").is_some_and(|query| {
            !query.is_null()
                && (!query.is_object()
                    || query
                        .get("queries")
                        .is_some_and(|rows| rows.as_array().is_none_or(|rows| !rows.is_empty())))
        })
    {
        source
            .usage
            .partial("partStudio", "has an unprojected partQuery selection");
    } else if modern
        && part_studio
            .get("configuration")
            .is_some_and(|config| config.as_array().is_none_or(|entries| !entries.is_empty()))
    {
        source
            .usage
            .partial("partStudio", "has an unprojected configuration");
    }
    source.usage.ignore_value(&["newUI"], &Value::Bool(true));
    source.usage.ignore_false(&[
        "includeProperties",
        "includeMateConnectors",
        "preserveActiveSheetMetal",
    ]);
    source.usage.ignore_empty_queries(&["parts", "location"]);
    if features::parameter(source.record, "buildFunction")
        .is_ok_and(crate::reader::derived::empty_build_function)
    {
        source.usage.account(&["buildFunction"]);
    }
    if matches!(source.peek_tag("placement"), None | Some("AT_ORIGIN")) {
        source.usage.account(&[
            "placement",
            "mateConnectorIndex",
            "mateConnectorId",
            "mateConnectorIndexInFeature",
        ]);
    }
    let def_ref = DefinitionRef::new(super::external_definition_id(document, version, element)?);
    let mut source_selection = None;
    let mut source_settings = NativeOptions::new();
    if let Some(captured) = &source.derived {
        let mut picks = Vec::with_capacity(captured.bodies.len());
        let mut bindings = Vec::with_capacity(captured.bodies.len());
        for body in &captured.bodies {
            let picked = Picked {
                context: Some(PickContext::Definition(def_ref.clone())),
                native: body.ref_native_name.clone(),
                resolved: Some(vec![EntityRef::Body(body.ref_body_id.clone())]),
                ..Picked::new(match &body.ref_topo_name {
                    Some(topo_name) => PickTarget::Entity(topo_name.clone()),
                    None => PickTarget::Native { within: None },
                })
            };
            let selection =
                SetSelection {
                    at: Anchor::Current,
                    picks: Picks::Named(Members::new(vec![picked.clone()]).map_err(|_| {
                        Refusal::new(Cause::Other, "duplicate derived body binding")
                    })?),
                    native: None,
                };
            let host_native = NonBlankString::new(body.host_native_key.clone())
                .ok_or_else(|| Refusal::new(Cause::Other, "blank host derived body id"))?;
            bindings.push(NativeOption::List(vec![
                NativeOption::Text(Dimension::Literal(host_native)),
                NativeOption::Selection(selection),
            ]));
            picks.push(picked);
        }
        if !picks.is_empty() {
            source_selection = Some(SetSelection {
                at: Anchor::Current,
                picks: Picks::Named(
                    Members::new(picks)
                        .map_err(|_| Refusal::new(Cause::Other, "duplicate derived body pick"))?,
                ),
                native: None,
            });
        }
        if !bindings.is_empty() {
            if let Some(key) = CodecName::new(
                &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
                "body_bindings",
            ) {
                source_settings.insert(key, NativeOption::List(bindings));
            }
        }
    }
    Ok(FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(Link {
            source: source_selection,
            document: Some(def_ref),
            ..Link::new()
        })),
        native_options: NativeOptions::new(),
        source_settings,
    })
}

fn loft(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};
    let (body, array, entities, entity_type) = match source.tag("bodyType") {
        Some("SOLID") => (
            BodyForm::Solid,
            "sheetProfilesArray",
            "sheetProfileEntities",
            "VERTEX",
        ),
        Some("SURFACE") => (
            BodyForm::Sheet,
            "wireProfilesArray",
            "wireProfileEntities",
            "EDGE",
        ),
        _ => return Err(Refusal::form("bodyType: thin loft walls are unresolved")),
    };
    for key in ["startCondition", "endCondition"] {
        if source
            .tag(key)
            .is_some_and(|value| !matches!(value, "DEFAULT" | "NORMAL_TO_PROFILE"))
        {
            return Err(Refusal::form(format!(
                "{key}: derivative direction and magnitude are unresolved"
            )));
        }
    }
    for key in ["addSections", "matchConnections", "trimProfiles"] {
        if source.flag(key)? {
            return Err(Refusal::form(format!(
                "{key}: loft construction inputs are unresolved"
            )));
        }
    }
    let items = crate::reader::rows(features::parameter(source.record, array)?, "items")?;
    if items.len() < 2 {
        return Err(Refusal::form(format!(
            "{array}: at least two profile sections are required"
        )));
    }
    let mut sections = Vec::new();
    let mut first_error = None;
    for (index, item) in items.iter().enumerate() {
        let selection =
            match features::profile_queries(item, entities, entity_type, context.topology)
                .and_then(|profile| picks::profile(&profile, context).map_err(Refusal::from))
            {
                Ok(selection) => selection,
                Err(refusal) => {
                    let message = format!("{array}[{index}].{entities}: {}", refusal.reason);
                    first_error.get_or_insert_with(|| Refusal::form(message.clone()));
                    source.assume(OnshapeLossCode::DesignParameterUnprojected, message);
                    cadmpeg_ir::design::selection::Selection::new(
                        Anchor::Input,
                        cadmpeg_ir::design::selection::Picks::Unread,
                    )
                }
            };
        sections.push(Section {
            condition: if index == 0 {
                loft_condition(source, "startCondition", "startMagnitude", "StartMagnitude")?
            } else if index.checked_add(1) == Some(items.len()) {
                loft_condition(source, "endCondition", "endMagnitude", "EndMagnitude")?
            } else {
                None
            },
            ..Section::of(selection)
        });
    }
    if let Some(error) = first_error {
        if sections.iter().all(|section| {
            matches!(
                &section.form,
                SectionForm::Profile(selection)
                    if matches!(selection.picks, cadmpeg_ir::design::selection::Picks::Unread)
            )
        }) {
            return Err(error);
        }
    }
    let mut guides = Vec::new();
    if source.flag("addGuides")? {
        if !source.peek_flag("trimGuidesByProfiles")? {
            return Err(Refusal::form(
                "trimGuidesByProfiles: untrimmed guides are unresolved",
            ));
        }
        for (index, item) in
            crate::reader::rows(features::parameter(source.record, "guidesArray")?, "items")?
                .iter()
                .enumerate()
        {
            if features::value(item, "guideDerivativeType").is_some_and(|value| value != "DEFAULT")
            {
                return Err(Refusal::form(format!(
                    "guidesArray[{index}].guideDerivativeType: guide continuity is unresolved"
                )));
            }
            let profile =
                features::profile_queries(item, "guideEntities", "EDGE", context.topology)?;
            if !matches!(profile, crate::reader::selection::Profile::Entities(_)) {
                return Err(Refusal::form(format!(
                    "guidesArray[{index}].guideEntities: an ordered sketch curve path is required"
                )));
            }
            guides.push(cadmpeg_ir::design::ops::swept::Guide::new(picks::profile(
                &profile, context,
            )?));
        }
        source
            .usage
            .account(&["guidesArray", "trimGuidesByProfiles"]);
    }
    let boolean = if body == BodyForm::Sheet {
        match source.tag("surfaceOperationType") {
            word @ Some("NEW" | "ADD") => surface::boolean(source, word)?,
            _ => {
                return Err(Refusal::form(
                    "surfaceOperationType: unsupported surface Boolean",
                ))
            }
        }
    } else {
        boolean(source)?
    };
    source
        .usage
        .account(&[array, "bodyType", "startCondition", "endCondition"]);
    Ok(FeatureOperation::Loft(Box::new(Loft {
        sections,
        guides,
        ..Loft::new(
            LoftShape {
                closed: Some(Dimension::Literal(source.flag("makePeriodic")?)),
                relimit: Some(Dimension::Literal(
                    if features::parameter(source.record, "trimEnds").is_ok() {
                        source.flag("trimEnds")?
                    } else {
                        true
                    },
                )),
                ..LoftShape::new()
            },
            SolidOutput {
                body: Some(body),
                boolean: Some(boolean),
                ..SolidOutput::new()
            },
        )
    })))
}

fn loft_condition(
    source: &Source<'_>,
    key: &'static str,
    magnitude: &'static str,
    role: &str,
) -> Reading<Option<cadmpeg_ir::design::options::SectionCondition>> {
    use cadmpeg_ir::design::options::SectionCondition;
    use cadmpeg_ir::scalar::PositiveReal;
    Ok(match source.tag(key) {
        Some("DEFAULT") => Some(SectionCondition::Default),
        Some("NORMAL_TO_PROFILE") if source.quantity_active(magnitude) => {
            if source.quantities.contains_key(magnitude) {
                source
                    .quantity_value(magnitude, PositiveReal::new)
                    .map_err(|_| {
                        Refusal::form(format!(
                            "{magnitude}: a positive scalar magnitude is required"
                        ))
                    })?;
            }
            let weight = signed_value(
                source,
                magnitude,
                source.owned_parameter(role),
                PositiveReal::new,
                false,
            )
            .map_err(|_| {
                Refusal::form(format!(
                    "{magnitude}: a positive scalar magnitude is required"
                ))
            })?;
            Some(SectionCondition::NormalToProfile {
                angle: None,
                weight: Some(weight),
            })
        }
        _ => None,
    })
}
