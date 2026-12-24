// SPDX-License-Identifier: Apache-2.0
//! The design operation of one Part Studio feature (§6).

use std::collections::{BTreeMap, BTreeSet};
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
use cadmpeg_ir::design::selection::{Anchor, PickTarget};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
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

use picks::{pick, selection};

/// The side assumption a one-side split makes, or `None` when the split
/// keeps both sides.
pub(super) fn split_side_assumed(source: &Source<'_>) -> Option<&'static str> {
    let one_side = crate::reader::features::parameter(source.record, "keepBothSides").is_ok()
        && source.peek_flag("keepBothSides").is_ok_and(|both| !both);
    if !one_side {
        return None;
    }
    Some(
        if crate::reader::features::parameter(source.record, "keepFront").is_err() {
            "an absent keepFront is read as false; the front side is read as the side the tool's oriented normal points to"
        } else {
            "the front side is read as the side the tool's oriented normal points to"
        },
    )
}

pub(super) fn retained_split_tools(source: &Source<'_>, context: &Context<'_, '_>) -> Vec<String> {
    if source.peek_tag("splitType") != Some("PART") || source.peek_flag("keepTools").unwrap_or(true)
    {
        return Vec::new();
    }
    let Ok(parameter) = features::parameter(source.record, "tool") else {
        return Vec::new();
    };
    crate::reader::rows(parameter, "queries")
        .unwrap_or_default()
        .iter()
        .filter(|query| {
            matches!(query["bodyType"].as_str(), Some("SHEET" | "WIRE"))
                || split::extruded_sheets(query, source, context).is_some()
        })
        .filter(|query| {
            !matches!(
                query["entityType"].as_str(),
                Some("FACE" | "EDGE" | "PLANE" | "SKETCH")
            )
        })
        .flat_map(|query| query["deterministicIds"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .filter(|id| !context.states_sketch(id))
        .map(str::to_owned)
        .collect()
}

/// A full turn within this many radians is a full revolve.
const FULL_TURN_TOLERANCE_RAD: f64 = 1e-12;

/// What the design states before a feature.
pub(super) struct Context<'c, 'a> {
    pub(super) sources: &'c super::Sources<'a>,
    /// The sketches the design states.
    pub(super) sketches: &'c BTreeSet<&'c str>,
    /// The sketch of each sketch entity the design states.
    pub(super) entities: &'c std::collections::BTreeMap<&'c str, &'c str>,
    /// The sketches of the earlier timeline members.
    pub(super) preceding: &'c BTreeSet<String>,
    /// The earlier projected features that are not suppressed.
    pub(super) seeds: &'c BTreeSet<String>,
    /// The parameter each feature owns for an input, by the feature and the
    /// input's `FeatureScript` role.
    pub(super) owned: &'c std::collections::BTreeMap<(&'c str, &'c str), &'c ParameterId>,
    /// The sketch entities the design states.
    pub(super) curves: &'c [SketchEntity<Planar>],
    /// The sketch arrangements built so far.
    pub(super) arrangements: &'c cadmpeg_ir::design::regions::Arrangements,
    pub(super) topology: &'c crate::reader::topology::Inputs<'a>,
}

impl Context<'_, '_> {
    /// Whether a stored deterministic id names a sketch the design states.
    pub(super) fn states_sketch(&self, native: &str) -> bool {
        self.sketches
            .contains(crate::reader::id("sketch", native).as_str())
    }

    fn state(&self, source: &Source<'_>) -> Option<Rc<InputState>> {
        self.topology.input_state(source.ordinal, source.record)
    }

    /// The parameter `source` owns for `role`.
    fn owned(&self, source: &Source<'_>, role: &str) -> Option<ParameterId> {
        self.owned
            .get(&(source.id.as_str(), role))
            .map(|id| (*id).clone())
    }
}

/// The operation a feature falls back to, with the refusal of its typed
/// operation.
pub(super) struct Fallback {
    pub(super) operation: FeatureOperation,
    pub(super) refusal: Option<Box<(Refusal, OnshapeLossCode)>>,
}

/// The sketch the Part Studio holds of `source`, when that feature owns one.
fn sketch(source: &Source<'_>, context: &Context<'_, '_>) -> Option<Reading<FeatureOperation>> {
    let sketches = context.topology.sketches.borrow();
    let sketch = sketches.iter().find(|sketch| sketch.owner == source.id)?;
    Some(if context.sketches.contains(sketch.id.as_str()) {
        Ok(FeatureOperation::Sketch(sketch.id.clone()))
    } else {
        Err("the sketch has no resolved frame and curves".into())
    })
}

/// The family of the Onshape standard feature type `kind`
/// (`FeatureScript` standard library).
fn family(kind: &str) -> Option<OperationFamily> {
    Some(match kind {
        "newSketch" => OperationFamily::Sketch,
        "cPlane" | "mateConnector" => OperationFamily::Datum,
        "extrude" => OperationFamily::Extrude,
        "revolve" => OperationFamily::Revolve,
        "sweep" => OperationFamily::Sweep,
        "loft" => OperationFamily::Loft,
        "rib" => OperationFamily::Rib,
        "fillet" => OperationFamily::Fillet,
        "chamfer" => OperationFamily::Chamfer,
        "shell" => OperationFamily::Shell,
        "draft" => OperationFamily::Draft,
        "thicken" => OperationFamily::Thicken,
        "offsetSurface" => OperationFamily::Offset,
        "hole" => OperationFamily::Hole,
        "linearPattern" | "circularPattern" | "curvePattern" | "mirror" => OperationFamily::Pattern,
        "booleanBodies" => OperationFamily::Combine,
        "split" | "splitPart" => OperationFamily::Split,
        "deleteBodies" => OperationFamily::DeleteBodies,
        "transform" => OperationFamily::TransformBodies,
        "moveFace" => OperationFamily::MoveFaces,
        "deleteFace" => OperationFamily::DeleteFaces,
        "replaceFace" => OperationFamily::ReplaceFaces,
        "fill" => OperationFamily::Patch,
        "extendSurface" => OperationFamily::Extend,
        "enclose" => OperationFamily::BoundaryFill,
        "helix" => OperationFamily::Curve,
        kind if kind.starts_with("sheetMetal") => OperationFamily::SheetMetal,
        _ => return None,
    })
}

/// The design operation of a thin extrude, admitted where every sketch
/// entity its profile picks is a stated entity of a sketch earlier in the
/// timeline.
fn thin(thin: &Thin, source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let mut picks = Vec::with_capacity(thin.curves.len());
    for entity in &thin.curves {
        let Some(sketch) = context.entities.get(entity.as_str()) else {
            return Err("the thin profile's sketch is not stated in the design".into());
        };
        if !context.preceding.contains(*sketch) {
            return Err("the thin profile's sketch does not precede it in the timeline".into());
        }
        picks.push(pick(PickTarget::SketchEntity(entity.clone())));
    }
    let boolean = match &thin.boolean {
        Some(op) => Boolean::Apply {
            op: op.clone(),
            targets: Some(targets(source, "defaultScope", "booleanScope")?),
        },
        None => {
            source.usage.account(&["defaultScope", "booleanScope"]);
            Boolean::NewBody
        }
    };
    Ok(FeatureOperation::Extrude(Box::new(Extrude {
        profile: selection(picks)?,
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(thin.reversed)),
        }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(thin.span.clone()),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(BodyForm::Thin(ThinWall::new(thin.thickness.clone()))),
            boolean: Some(boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// A reading the decoder applies, and the loss code that names it.
pub(super) fn mirror_plane_unresolved(
    source: &Source<'_>,
    operation: &FeatureOperation,
) -> Option<String> {
    let FeatureOperation::Pattern(pattern) = operation else {
        return None;
    };
    let cadmpeg_ir::design::ops::shared::PatternLayout::Mirror(layout) = &pattern.layout else {
        return None;
    };
    if layout.plane.resolved.is_some() {
        return None;
    }
    let kinds = features::queries(source.record, "mirrorPlane")
        .ok()?
        .iter()
        .map(|query| {
            crate::reader::query::resolved(query)
                .ok()
                .and_then(|q| q["queryType"].as_str().map(str::to_owned))
                .or_else(|| query["queryType"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".to_owned())
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "mirrorPlane query kind {kinds} has no resolved frame; source picks retained"
    ))
}

pub(super) type Assumption = (OnshapeLossCode, &'static str);

/// The design operation of `source` and the assumption it states, or the
/// operation it falls back to.
pub(super) fn project<'a>(
    source: &Source<'a>,
    context: &Context<'_, 'a>,
) -> Result<(FeatureOperation, Option<Assumption>), Fallback> {
    let mut projected = read(source, context);
    if let Read::Frozen(snapshot) = &source.read {
        let operation = match &mut projected {
            Ok((operation, _)) => operation,
            Err(fallback) => &mut fallback.operation,
        };
        keep_snapshot(operation, snapshot);
    }
    projected
}

/// Preserve rollback geometry at the feature that owns the freeze boundary.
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

fn read<'a>(
    source: &Source<'a>,
    context: &Context<'_, 'a>,
) -> Result<(FeatureOperation, Option<Assumption>), Fallback> {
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
        return thin(wall, source, context)
            .map(|operation| (operation, None))
            .map_err(|refusal| unresolved(source, refusal));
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
                return sheet_metal::project(source, context)
                    .map(|operation| (operation, sheet_metal::assumption(source)))
                    .map_err(|refusal| {
                        if matches!(refusal.cause, Cause::Parameter(_) | Cause::Parameters) {
                            unresolved(source, refusal)
                        } else {
                            Fallback {
                                operation: native(source, source.stored()),
                                refusal: Some(Box::new((
                                    refusal,
                                    OnshapeLossCode::SheetMetalNative,
                                ))),
                            }
                        }
                    });
            }
            Some("moveFace") => {
                return face_edit::move_face(source, context)
                    .map(|operation| (operation, None))
                    .map_err(|refusal| Fallback {
                        operation: native(source, source.stored()),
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
                let assumed = matches!(&source.read, Read::Plane(plane) if plane.axis_assumed);
                return planes::project(source, context)
                    .map(|operation| {
                        let framed = matches!(
                            &operation,
                            FeatureOperation::Datum(datum) if matches!(
                                &datum.element,
                                DatumElement::Plane(plane) if plane.resolved.is_some()
                            )
                        );
                        let loss = (assumed && framed).then_some((
                            OnshapeLossCode::PlaneAxisAssumed,
                            crate::reader::planes::HELIX_END_AXIS_ASSUMED,
                        ));
                        (operation, loss)
                    })
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("linearPattern" | "circularPattern") => Some(patterns::project(source, context)),
            Some("split" | "splitPart" | "deleteFace") => {
                return split::project(source, context)
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("extrude") => {
                return extrude(source, context).map_err(|refusal| unresolved(source, refusal));
            }
            Some("revolve") => Some(revolve(source, context)),
            Some("fillet") => {
                let default_section = source.peek_tag("crossSection").is_none();
                return dressup::fillet(source, context)
                    .map(|(operation, filled)| {
                        (
                            operation,
                            if filled {
                                Some((OnshapeLossCode::FilletEndRadiusAssumed, dressup::FILLET_END))
                            } else {
                                default_section.then_some((
                                    OnshapeLossCode::FilletCrossSectionAssumed,
                                    dressup::FILLET_SECTION,
                                ))
                            },
                        )
                    })
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("chamfer") => {
                return dressup::chamfer(source, context)
                    .map(|(operation, sided)| {
                        (
                            operation,
                            sided.then_some((
                                OnshapeLossCode::ChamferSideAssumed,
                                dressup::CHAMFER_SIDE,
                            )),
                        )
                    })
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("hole") => {
                return dressup::hole(source, context)
                    .map(|(operation, defaulted)| {
                        (
                            operation,
                            defaulted.then_some((
                                OnshapeLossCode::HoleDefaultAssumed,
                                dressup::HOLE_DEFAULTS,
                            )),
                        )
                    })
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("helix") => {
                return helix::standalone(source, context)
                    .map_err(|refusal| unresolved(source, refusal));
            }
            Some("sweep") => {
                return sweep(source, context).map_err(|refusal| unresolved(source, refusal));
            }
            Some("loft") => Some(loft(source, context)),
            Some("shell") => Some(dressup::shell(source, context)),
            Some("offsetSurface") => Some(surface::offset(source, context)),
            Some("extendSurface") => Some(surface::extend(source, context)),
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
            return typed
                .map(|operation| (operation, None))
                .map_err(|refusal| unresolved(source, refusal));
        }
    }
    if let Some(sketch) = sketch(source, context) {
        return sketch
            .map(|operation| (operation, None))
            .map_err(|refusal| refused(source, Some(OperationFamily::Sketch), refusal));
    }
    match &source.read {
        Read::Plane(plane) => offset_plane(*plane, source)
            .map(|datum| {
                (
                    FeatureOperation::Datum(Box::new(datum)),
                    plane.axis_assumed.then_some((
                        OnshapeLossCode::PlaneAxisAssumed,
                        crate::reader::planes::FACE_AXIS_ASSUMED,
                    )),
                )
            })
            .map_err(|refusal| unresolved(source, refusal)),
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

/// Refuse a parameter list that repeats an id.
fn distinct_parameters(record: &Value) -> crate::reader::Mapping<()> {
    let mut seen = BTreeSet::new();
    for parameter in crate::reader::rows(record, "parameters")? {
        if !seen.insert(crate::reader::text(parameter, "parameterId")?) {
            return Err("feature parameter keys repeat".into());
        }
    }
    Ok(())
}

/// The dimension of `value`, bound to the parameter `parameter` where the
/// feature owns one for it.
fn bound<Q>(parameter: Option<ParameterId>, value: Q) -> Dimension<Q> {
    parameter.map_or(Dimension::Literal(value), Dimension::Parameter)
}

/// A native operation of the Onshape feature type of `source`, or of the kind
/// `onshape:feature` where that type holds only white space.
fn native(source: &Source<'_>, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
            source.kind().unwrap_or("feature"),
        )
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("onshape:feature")),
        marker: None,
        native_options,
        source_settings: NativeOptions::new(),
    }
}

/// The operation of `family` with the stored parameters of `source`, or a
/// native operation where Onshape's type has no family.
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
    } else if matches!(refusal.cause, Cause::Parameters | Cause::Parameter(_)) {
        OnshapeLossCode::DesignOperationUnresolved
    } else if source.kind() == Some("hole") && refusal.reason.starts_with("versioned hole row ") {
        OnshapeLossCode::HoleVersionUnsupported
    } else if source.kind() == Some("cPlane") {
        OnshapeLossCode::PlaneNotSupported
    } else if source.kind() == Some("loft") {
        OnshapeLossCode::LoftNotSupported
    } else if matches!(refusal.cause, Cause::Form) && refusal.reason.ends_with(" is absent") {
        OnshapeLossCode::PatternDefaultMissing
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
    let op = match source.tag("operationType") {
        Some("NEW") => {
            source.usage.account(&["defaultScope", "booleanScope"]);
            return Ok(Boolean::NewBody);
        }
        Some("ADD") => BooleanOp::Join,
        Some("REMOVE") => BooleanOp::Cut,
        Some("INTERSECT") => BooleanOp::Intersect,
        _ => return Err("operationType does not name a supported Boolean".into()),
    };
    Ok(Boolean::Apply {
        op,
        targets: Some(targets(source, "defaultScope", "booleanScope")?),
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
        source.usage.remark(key, picks::UNREADABLE);
        return Ok(Targets::unread(Anchor::Input));
    }
    Ok(Targets::Selected(picks::owned_ids(source, key, ids)?))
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

fn signed<Q>(
    source: &Source<'_>,
    key: &'static str,
    parameter: Option<ParameterId>,
    literal: impl FnOnce() -> Reading<Q>,
    reverse: bool,
) -> Reading<Dimension<Q>> {
    let dimension = match parameter {
        Some(id) if reverse => Dimension::Negated(id),
        Some(id) => Dimension::Parameter(id),
        None => Dimension::Literal(literal()?),
    };
    source.usage.account(&[key]);
    Ok(dimension)
}

/// The extension assumption of an extrude that ends on a selected face.
pub(super) fn face_extension_assumed(operation: &FeatureOperation) -> Option<&'static str> {
    let FeatureOperation::Extrude(extrude) = operation else {
        return None;
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        return None;
    };
    matches!(end.as_ref(), Limit::ToGeometry { extend: Some(_), .. }).then_some(
        "the file does not state whether the terminating face extends beyond its boundary; it is read as extended",
    )
}

const FIRST_INTERSECTION: &str =
    "the file does not state which intersection with the terminating face ends the extrude; the first along the travel is read";

fn extrude(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, Option<Assumption>)> {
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
    let distance = |key, role, reverse| {
        signed(
            source,
            key,
            context.owned(source, role),
            || {
                source.quantity_value(key, |value| {
                    Length::new(if reverse { -value } else { value })
                })
            },
            reverse,
        )
    };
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
    let mut assumed = None;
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
                    distance(
                        "offsetDistance",
                        "LimitOffset",
                        !source.flag("offsetOppositeDirection")?,
                    )
                    .map(LimitOffset::Translated)
                })
                .transpose()?;
            let plane = if offset.is_none() {
                picks::datum_construction(source, key)?
            } else {
                None
            };
            if let Some(plane) = plane {
                Limit::ToPlane(plane)
            } else {
                Limit::ToGeometry {
                    target: match picks::datum_native(source, key)? {
                        Some(target) => target,
                        None => {
                            let state = context.state(source);
                            if bound == "UP_TO_SURFACE"
                                && !picks::planar(source, key, state.as_deref())?
                            {
                                assumed = Some((
                                    OnshapeLossCode::ExtrudeFirstIntersectionAssumed,
                                    FIRST_INTERSECTION,
                                ));
                            }
                            picks::selected_in(source, key, state.as_deref())?
                        }
                    },
                    offset,
                    extend: (bound == "UP_TO_SURFACE").then_some(Dimension::Literal(true)),
                    far: None,
                }
            }
        }
        _ => return Err("endBound is outside the admitted extrusion limits".into()),
    };
    let reversed = if features::parameter(source.record, "oppositeExtrudeDirection").is_ok() {
        source.usage.account(&["oppositeDirection"]);
        source.flag("oppositeExtrudeDirection")?
    } else {
        source.flag("oppositeDirection")?
    };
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
    let span = match end {
        Limit::Amount(amount) if symmetric => Span::Symmetric {
            amount: Some(amount),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        },
        end => Span::Between {
            start: Box::new(if second {
                match second_bound {
                    Some("BLIND") => Limit::Amount(distance(
                        "secondDirectionDepth",
                        "AgainstDistance",
                        source.flag("secondDirectionOppositeDirection")? != reversed,
                    )?),
                    Some("THROUGH_ALL") => Limit::ThroughAll,
                    Some("UP_TO_NEXT") => Limit::Next,
                    _ => {
                        return Err(
                            "secondDirectionBound is outside the admitted extrusion limits".into(),
                        )
                    }
                }
            } else if symmetric && matches!(end, Limit::ThroughAll) {
                Limit::ThroughAll
            } else {
                Limit::AtOrigin
            }),
            end: Box::new(end),
        },
    };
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
                match picks::datum_construction(source, "startOffsetEntity")? {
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
        match source.tag("surfaceOperationType") {
            None | Some("NEW") => {
                source
                    .usage
                    .account(&["defaultSurfaceScope", "booleanSurfaceScope"]);
                Boolean::NewBody
            }
            Some("ADD") => Boolean::Apply {
                op: BooleanOp::Join,
                targets: Some(targets(
                    source,
                    "defaultSurfaceScope",
                    "booleanSurfaceScope",
                )?),
            },
            _ => return Err("surfaceOperationType does not name a supported operation".into()),
        }
    } else {
        boolean(source)?
    };
    let draft_angle = |key, role, inward: bool| {
        signed(
            source,
            key,
            context.owned(source, role),
            || source.quantity_value(key, |value| Angle::new(if inward { value } else { -value })),
            !inward,
        )
    };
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
    let start_draft = if symmetric && matches!(span, Span::Between { .. }) {
        end_draft.clone()
    } else {
        second_draft
            .then(|| {
                draft_angle(
                    "secondDirectionDraftAngle",
                    "AgainstDraftAngle",
                    source.flag("secondDirectionDraftPullDirection")?,
                )
            })
            .transpose()?
    };
    let draft = (start_draft.is_some() || end_draft.is_some()).then_some(ExtrudeDraft {
        end: end_draft,
        start: start_draft,
        neutral: Some(DraftNeutral::Origin),
        holes: None,
    });
    let operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops: None,
        direction: (source.peek_flag("hasExtrudeDirection") == Ok(false)).then_some(
            ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            },
        ),
        origin: Some(origin),
        span: (!span_unresolved).then_some(span),
        draft,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(body),
            boolean: Some(boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }));
    Ok((operation, assumed))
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
        surface::boolean(source)?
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
    let angle = |key, role, reverse| {
        signed(
            source,
            key,
            context.owned(source, role),
            || {
                source.quantity_value(key, |value| {
                    Angle::new(if reverse { -value } else { value })
                })
            },
            reverse,
        )
    };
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
        Limit::Amount(amount) if source.flag("symmetric")? => {
            source
                .usage
                .account(&["hasStartBound", "startBound", "angleBack"]);
            Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            }
        }
        end => Span::Between {
            start: Box::new(if !full && source.flag("hasStartBound")? {
                if source.tag("startBound") != Some("BLIND") {
                    return Err("startBound does not name a blind revolve".into());
                }
                Limit::Amount(angle("angleBack", "AgainstAngle", !reverse)?)
            } else {
                source.usage.account(&["startBound", "angleBack"]);
                Limit::AtOrigin
            }),
            end: Box::new(end),
        },
    };
    source.usage.ignore_false(&["symmetric"]);
    Ok(FeatureOperation::Revolve(Box::new(Revolve {
        profile,
        loops: None,
        axis: Some(axis),
        span: Some(span),
        fit: None,
        output: SolidOutput {
            body: Some(if sheet {
                BodyForm::Sheet
            } else {
                BodyForm::Solid
            }),
            boolean: Some(output_boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// The revolve axis: its resolved line, and a `Coincident` pick of the
/// sketch line it was read from, which runs along it.
fn axis_construction(axis: &Axis) -> Reading<Construction<kinds::Axis>> {
    let direction = FiniteVector3::new(axis.direction.into())
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or("the revolve axis is degenerate")?;
    let mut construction = Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(AxisValue {
            origin: FinitePoint3::new(axis.origin.into())
                .ok_or("the revolve axis origin is not finite")?,
            direction,
        }),
        resolved_in: std::collections::BTreeMap::new(),
    };
    if let Some((_, line)) = &axis.line {
        construction.inputs.push(ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(selection(vec![pick(
                PickTarget::SketchEntity(line.clone()),
            )])?)),
            value: None,
            reversed: None,
        });
    }
    Ok(construction)
}

/// An offset input on the resolved support plane (§6.2).
fn offset_plane(
    OffsetPlane {
        support, distance, ..
    }: OffsetPlane,
    source: &Source<'_>,
) -> Reading<Datum> {
    let axis = |axis: [f64; 3]| {
        FiniteVector3::new(axis.into())
            .and_then(UnitVector3::normalized_nonzero)
            .ok_or("the plane frame is degenerate")
    };
    let support = PlaneValue {
        origin: FinitePoint3::new(support.origin.into()).ok_or("the plane frame is degenerate")?,
        normal: axis(support.normal)?,
        x_axis: axis(support.u_axis)?,
    };
    let normal = support.normal.as_raw();
    let origin = support.origin.get();
    let offset = FinitePoint3::new(cadmpeg_ir::math::Point3::new(
        origin.x + distance.get() * normal.x,
        origin.y + distance.get() * normal.y,
        origin.z + distance.get() * normal.z,
    ))
    .ok_or("the offset plane origin is not finite")?;
    let resolved = PlaneValue {
        origin: offset,
        normal: support.normal,
        x_axis: support.x_axis,
    };
    let support = Construction::<kinds::Plane> {
        inputs: picks::support(source, "entities")?,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(support),
        resolved_in: std::collections::BTreeMap::new(),
    };
    Ok(Datum {
        element: DatumElement::Plane(Construction {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Offset,
                }),
                reference: Some(InputReference::Built(Box::new(AnyConstruction::Plane(
                    support,
                )))),
                value: Some(ScalarDimension::Length(Dimension::Literal(distance))),
                reversed: None,
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(resolved),
            resolved_in: std::collections::BTreeMap::new(),
        }),
        link: None,
        native_options: NativeOptions::new(),
        source_settings: planes::display_settings(source),
    })
}

fn sweep(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, Option<Assumption>)> {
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
    if let Some(operation) = helix::sweep(source, context)? {
        return Ok(operation);
    }
    let (profile, mut path) =
        crate::reader::sweep::operands(source.record, "profiles", context.topology)?;
    if source.flag("pathOppositeDirection")? {
        path.entities.reverse();
    }
    let path = picks::path(&path, context)?;
    source.usage.account(&["profiles", "path"]);
    let profile_control = source.tag("profileControl");
    if profile_control != Some("LOCK_FACES") {
        source.usage.account(&["lockFaces"]);
    }
    if profile_control != Some("LOCK_DIRECTION") {
        source.usage.account(&["lockDirectionQuery"]);
    }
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
            Some(SweepOrientation::Direction(Construction {
                inputs: vec![ConstructionInput {
                    role: Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Parallel,
                    }),
                    reference: Some(InputReference::Picks(picks::selected(
                        source,
                        "lockDirectionQuery",
                    )?)),
                    value: None,
                    reversed: None,
                }],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(direction),
                resolved_in: BTreeMap::new(),
            }))
        }
        _ => return Err("profileControl does not name a supported sweep orientation".into()),
    };
    let can_twist = !matches!(
        orientation,
        Some(SweepOrientation::Surface(_) | SweepOrientation::Direction(_))
    );
    let scaling = source
        .flag("hasScale")?
        .then(|| {
            Ok::<_, Refusal>(ScalingLaw::Law(Law::Linear {
                start: Some(Dimension::Literal(FiniteReal::ONE)),
                end: Some(signed(
                    source,
                    "scaleFactor",
                    context.owned(source, "ScaleFactor"),
                    || source.quantity_value("scaleFactor", FiniteReal::new),
                    false,
                )?),
            }))
        })
        .transpose()?;
    if scaling.is_none() {
        source.usage.account(&["scaleFactor"]);
    }
    let section = SweepSection::Profile(picks::profile(&profile, context)?);
    let output = SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(boolean(source)?),
    };
    // `ccw` is not shown to be a right-hand twist about the path, so the
    // typed member stays absent and the twist parameters stay unread.
    if !(can_twist && source.peek_flag("hasTwist")?) {
        source
            .usage
            .account(&["hasTwist", "twistType", "angle", "turns", "pitch", "ccw"]);
    }
    Ok((
        FeatureOperation::Sweep(Box::new(Sweep {
            section,
            path,
            controls: SweepControls {
                orientation,
                twist: None,
                scaling,
            },
            guides: Vec::new(),
            extent: None,
            placement: None,
            limits: SpineLimits {
                start: None,
                end: None,
            },
            transition: None,
            output,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        None,
    ))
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
        tools: picks::bodies(&tools)?,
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
        new_component: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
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
    let def_ref = DefinitionRef {
        definition: super::external_definition_id(document, version, element)?,
        configuration: None,
    };
    let mut source_selection = None;
    let mut source_settings = NativeOptions::new();
    if let Some(captured) = &source.derived {
        let mut picks = Vec::with_capacity(captured.bodies.len());
        let mut bindings = Vec::with_capacity(captured.bodies.len());
        for body in &captured.bodies {
            let picked = Picked {
                target: match &body.ref_topo_name {
                    Some(topo_name) => PickTarget::Entity(topo_name.clone()),
                    None => PickTarget::Native { within: None },
                },
                context: Some(PickContext::Definition(def_ref.clone())),
                native: body.ref_native_name.clone(),
                domain: None,
                witness: None,
                resolved: Some(vec![EntityRef::Body(body.ref_body_id.clone())]),
                resolution: None,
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
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: None,
        })),
        native_options: NativeOptions::new(),
        source_settings,
    })
}

fn loft(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section, SectionForm};
    let (body, array, entities) = match source.tag("bodyType") {
        Some("SOLID") => (
            BodyForm::Solid,
            "sheetProfilesArray",
            "sheetProfileEntities",
        ),
        Some("SURFACE") => (BodyForm::Sheet, "wireProfilesArray", "wireProfileEntities"),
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
    // Each section and guide states its own id and parameters in this record.
    let mut record = source.record.clone();
    let mut sections = Vec::new();
    for (index, item) in items.iter().enumerate() {
        record["featureId"] = Value::from(format!("{}:loft-section-{index}", source.id));
        record["parameters"] = item
            .get("parameters")
            .cloned()
            .ok_or("loft section parameters are missing")?;
        let profile =
            features::profile(&record, entities, context.topology).map_err(|refusal| {
                Refusal::form(format!("{array}[{index}].{entities}: {}", refusal.reason))
            })?;
        sections.push(Section {
            form: SectionForm::Profile(picks::profile(&profile, context)?),
            flip: None,
            seam: None,
            condition: if index == 0 {
                loft_condition(source, "startCondition", "startMagnitude")?
            } else if index + 1 == items.len() {
                loft_condition(source, "endCondition", "endMagnitude")?
            } else {
                None
            },
            trim_support: None,
            spine_point: None,
        });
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
            record["featureId"] = Value::from(format!("{}:loft-guide-{index}", source.id));
            record["parameters"] = item
                .get("parameters")
                .cloned()
                .ok_or("guidesArray item parameters are missing")?;
            if features::value(&record, "guideDerivativeType")
                .is_some_and(|value| value != "DEFAULT")
            {
                return Err(Refusal::form(format!(
                    "guidesArray[{index}].guideDerivativeType: guide continuity is unresolved"
                )));
            }
            let profile = features::profile(&record, "guideEntities", context.topology)?;
            if !matches!(profile, crate::reader::selection::Profile::Entities(_)) {
                return Err(Refusal::form(format!(
                    "guidesArray[{index}].guideEntities: an ordered sketch curve path is required"
                )));
            }
            guides.push(cadmpeg_ir::design::ops::swept::Guide {
                path: picks::profile(&profile, context)?,
                tangency: None,
                influence: None,
            });
        }
        source
            .usage
            .account(&["guidesArray", "trimGuidesByProfiles"]);
    }
    let boolean = if body == BodyForm::Sheet {
        match source.tag("surfaceOperationType") {
            Some("NEW") => Boolean::NewBody,
            Some("ADD") => Boolean::Apply {
                op: BooleanOp::Join,
                targets: Some(targets(
                    source,
                    "defaultSurfaceScope",
                    "booleanSurfaceScope",
                )?),
            },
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
        start: None,
        sections,
        end: None,
        cross: Vec::new(),
        spine: None,
        guides,
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed: Some(Dimension::Literal(source.flag("makePeriodic")?)),
            relimit: Some(Dimension::Literal(
                if features::parameter(source.record, "trimEnds").is_ok() {
                    source.flag("trimEnds")?
                } else {
                    true
                },
            )),
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: SolidOutput {
            body: Some(body),
            boolean: Some(boolean),
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn loft_condition(
    source: &Source<'_>,
    key: &'static str,
    magnitude: &'static str,
) -> Reading<Option<cadmpeg_ir::design::options::SectionCondition>> {
    use cadmpeg_ir::design::options::SectionCondition;
    use cadmpeg_ir::scalar::PositiveReal;
    Ok(match source.tag(key) {
        Some("DEFAULT") => Some(SectionCondition::Default),
        Some("NORMAL_TO_PROFILE") => {
            let value = features::parameter(source.record, magnitude)?;
            let weight = crate::reader::expression::stored(
                value,
                crate::reader::expression::Dimension::Scalar,
            )
            .and_then(PositiveReal::new)
            .ok_or_else(|| {
                Refusal::form(format!(
                    "{magnitude}: a positive scalar magnitude is required"
                ))
            })?;
            source.usage.account(&[magnitude]);
            Some(SectionCondition::NormalToProfile {
                angle: None,
                weight: Some(Dimension::Literal(weight)),
            })
        }
        _ => None,
    })
}
