use crate::bytes::reference_fields::ReadField;
use crate::design::decode::scopes::point_data::POINT_DATA_TYPE_GUID;
use crate::loss::F3dLossCode;
use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::work_axes::{
    AxisEndpointReading, AxisReference, AxisReferenceRun, DesignWorkAxisCandidate,
    DesignWorkAxisSource,
};
use crate::records::feature::work_geometry::PointDirectionVersion;
use cadmpeg_ir::design::construction::{
    AxisValue, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{Base64Bytes, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, Witness,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use std::collections::HashMap;

use super::MM_PER_CM;

const EPS_ENDPOINT_CM: f64 = 1.0e-9;
const NORMAL_TO_FACE_AT_POINT: u32 = 18;
const PERPENDICULAR_AT_POINT: u32 = 19;
const FACE_RECIPE_SELECTION_TYPE_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const DIRECT_SELECTION_TYPE_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

fn values<const N: usize>(fields: &[ReadField<FiniteReal>; N]) -> Option<[f64; N]> {
    fields
        .iter()
        .map(|field| field.value().copied().map(FiniteReal::get))
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn point(values: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(
        values[0] * MM_PER_CM,
        values[1] * MM_PER_CM,
        values[2] * MM_PER_CM,
    ))
}

fn endpoint(readings: &[AxisEndpointReading]) -> Option<[f64; 3]> {
    let mut eligible = readings
        .iter()
        .filter(|reading| reading.complete || readings.len() == 1);
    let first = eligible.next()?;
    let position = own_point(&first.frame, &first.position)?;
    eligible.next().is_none().then_some(position)
}

fn finite(fields: &[ReadField<FiniteReal>; 3]) -> Option<[FiniteReal; 3]> {
    let [x, y, z] = fields.each_ref().map(|field| field.value().copied());
    Some([x?, y?, z?])
}

/// The stored point `fields` in the frame of the component that owns the axis.
fn own_point(
    frame: &DesignDirectionFrame,
    fields: &[ReadField<FiniteReal>; 3],
) -> Option<[f64; 3]> {
    Some(frame.point(finite(fields)?)?.map(FiniteReal::get))
}

/// The stored vector `fields` in the frame of the component that owns the axis.
fn own_vector(
    frame: &DesignDirectionFrame,
    fields: &[ReadField<FiniteReal>; 3],
) -> Option<[f64; 3]> {
    Some(frame.vector(finite(fields)?)?.map(FiniteReal::get))
}

/// The native name of a reference read in full: the target entity ID of a
/// same-segment reference, otherwise the reference's stored bytes.
fn native_name(reference: &AxisReference) -> Option<NativeNameValue> {
    if let Some(target) = reference
        .local()
        .and_then(|(target, _)| i64::try_from(target).ok())
    {
        return Some(NativeNameValue::Integers(vec![target]));
    }
    Some(NativeNameValue::Bytes(Base64Bytes(reference.encoded()?)))
}

/// An input whose reference the decoder could not resolve: a `Native` pick
/// named by the stored reference, with the point the source stores for it
/// as its witness.
fn native_input(
    name: NativeNameValue,
    position: Option<FinitePoint3>,
) -> Option<ConstructionInput> {
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("f3d"),
            value: name,
        }),
        domain: None,
        witness: position.map(|point| Witness {
            point: Some(point),
            direction: None,
            endpoints: None,
            frame: None,
            curves: Vec::new(),
            surface: None,
            body: None,
        }),
        resolved: None,
        resolution: None,
    };
    Some(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(OrderedSelection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(vec![pick]).ok()?),
            native: None,
        })),
        value: None,
        reversed: None,
    })
}

/// The input standing for the references the source stores and the decoder
/// did not read in full, however many there are.
fn unread_input() -> ConstructionInput {
    ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(OrderedSelection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
        value: None,
        reversed: None,
    }
}

fn is_unread(input: &ConstructionInput) -> bool {
    matches!(
        &input.reference,
        Some(InputReference::Picks(OrderedSelection {
            picks: Picks::Unread,
            ..
        }))
    )
}

/// The inputs of a reference run, with the stored point of each reference
/// in run order. Each reference read in full is a `Native` pick; a null
/// reference states no input; the references of an incomplete run from the
/// first not read in full on are one `Unread` input.
fn inputs(
    candidate: &DesignWorkAxisCandidate,
    run: &AxisReferenceRun,
) -> (Vec<ConstructionInput>, Vec<Option<[f64; 3]>>) {
    let mut positions = HashMap::new();
    for evidence in candidate.endpoints.iter().filter(|v| v.unique_frame) {
        let position = endpoint(&evidence.readings);
        positions
            .entry(evidence.record_index)
            .and_modify(|known| {
                if *known != position {
                    *known = None;
                }
            })
            .or_insert(position);
    }
    let mut points = Vec::new();
    let inputs = run
        .references
        .iter()
        .filter_map(|reference| {
            let local = reference.local();
            let position = local
                .filter(|(_, inline)| {
                    inline.is_none_or(|guid| guid.eq_ignore_ascii_case(POINT_DATA_TYPE_GUID))
                })
                .and_then(|(target, _)| u32::try_from(target).ok())
                .and_then(|target| positions.get(&target).copied().flatten());
            points.push(position);
            native_input(native_name(reference)?, position.and_then(point))
        })
        .chain((!run.complete()).then(unread_input))
        .collect();
    (inputs, points)
}

/// Charges the null references of `run`, which state no input.
fn note_null(scope: &DesignParameterScope, run: &AxisReferenceRun, losses: &mut Vec<LossNote>) {
    let null = run
        .references
        .iter()
        .filter(|reference| reference.complete && reference.present == ReadField::Value(0))
        .count();
    if null > 0 {
        losses.push(F3dLossCode::FeatureWorkAxisInputNull.note(format!("WorkAxis scope {} states no construction input for {null} null input reference(s); the run's occurrences remain in its native evidence.", scope.id)));
    }
}

/// Whether the run of a `refType` 18 axis can hold its face and then its
/// point: two inputs read in full, an inline class that matches its slot
/// where one is stored, no stored point for the face, and a stored point for
/// the point only at the stored origin.
fn normal_at_point_inputs(
    run: &AxisReferenceRun,
    points: &[Option<[f64; 3]>],
    origin: Option<[f64; 3]>,
) -> bool {
    let [face, point] = run.references.as_slice() else {
        return false;
    };
    let class_fits = |reference: &AxisReference, class: &str| {
        reference
            .local()
            .is_some_and(|(_, inline)| inline.is_none_or(|guid| guid.eq_ignore_ascii_case(class)))
    };
    run.complete()
        && class_fits(face, FACE_RECIPE_SELECTION_TYPE_GUID)
        && class_fits(point, DIRECT_SELECTION_TYPE_GUID)
        && match points {
            [None, None] => true,
            [None, Some(stored)] => origin.is_some_and(|origin| {
                stored
                    .iter()
                    .zip(origin)
                    .all(|(stored, origin)| (stored - origin).abs() <= EPS_ENDPOINT_CM)
            }),
            _ => false,
        }
}

fn scalar_option(
    options: &mut NativeOptions,
    key: cadmpeg_ir::design::names::CodecName,
    value: ReadField<FiniteReal>,
) {
    if let ReadField::Value(value) = value {
        options.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }
}

fn integer_option(
    options: &mut NativeOptions,
    key: cadmpeg_ir::design::names::CodecName,
    value: ReadField<u32>,
) {
    if let ReadField::Value(value) = value {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(value))),
        );
    }
}

/// The line of a work axis and the references that construct it.
#[derive(Default)]
pub(crate) struct Axis {
    pub(crate) inputs: Vec<ConstructionInput>,
    pub(crate) line: Option<AxisValue>,
    pub(crate) native_options: NativeOptions,
}

/// The frames of the stored line of the axis of `scope` and of the points that
/// its inputs store, where it stores one reading.
pub(crate) fn frames(scope: &DesignParameterScope) -> Vec<&DesignDirectionFrame> {
    let candidates = scope
        .work_axis_construction()
        .map_or(&[][..], |axis| axis.candidates.as_slice());
    let [candidate] = candidates else {
        return Vec::new();
    };
    let points = candidate
        .endpoints
        .iter()
        .filter(|point| point.unique_frame && endpoint(&point.readings).is_some())
        .flat_map(|point| &point.readings)
        .map(|reading| &reading.frame);
    std::iter::once(&candidate.frame).chain(points).collect()
}

/// The direction of the axis that `scope` stores in its one reading, in the
/// frame of the component that owns the axis.
pub(crate) fn direction(scope: &DesignParameterScope) -> Option<UnitVector3> {
    let [candidate] = scope.work_axis_construction()?.candidates.as_slice() else {
        return None;
    };
    let [x, y, z] = own_vector(&candidate.frame, &candidate.displacement)?;
    UnitVector3::normalized(Vector3::new(x, y, z))
}

/// Whether the carrier of `source` has the form whose position and direction
/// are the solved line.
fn holds_line(source: Option<&DesignWorkAxisSource>) -> bool {
    match source {
        None => true,
        Some(DesignWorkAxisSource::DirectCarrier {
            value_count,
            reserved,
            reference_count,
            reference_preamble,
            ..
        }) => {
            *value_count == ReadField::Value(8)
                && values(reserved) == Some([0.0, 0.0])
                && *reference_count == ReadField::Value(6)
                && *reference_preamble == ReadField::Value(1)
        }
        Some(DesignWorkAxisSource::TwoPoint {
            value_count,
            reserved,
            ..
        }) => *value_count == ReadField::Value(8) && values(reserved) == Some([0.0, 0.0]),
        Some(DesignWorkAxisSource::PointDirection {
            bounding_box_index, ..
        }) => *bounding_box_index == ReadField::Value(8),
    }
}

/// The unit direction of a stored nonzero `displacement`.
fn unit(displacement: [f64; 3]) -> Option<UnitVector3> {
    let [x, y, z] = displacement;
    (x.hypot(y).hypot(z) > f64::EPSILON)
        .then(|| UnitVector3::normalized(Vector3::new(x, y, z)))
        .flatten()
}

/// The solved line of the one reading that `scope` stores, the line that
/// [`read`] states.
pub(crate) fn solved_line(scope: &DesignParameterScope) -> Option<AxisValue> {
    let [candidate] = scope.work_axis_construction()?.candidates.as_slice() else {
        return None;
    };
    if !holds_line(candidate.source.as_ref()) {
        return None;
    }
    let origin = own_point(&candidate.frame, &candidate.origin).and_then(point)?;
    let direction = own_vector(&candidate.frame, &candidate.displacement).and_then(unit)?;
    Some(AxisValue { origin, direction })
}

/// The axis that `scope` stores, empty where it stores no one reading.
pub(crate) fn read(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &DesignParameterScope,
    losses: &mut Vec<LossNote>,
) -> Result<Axis, cadmpeg_core::CodecError> {
    let Some(evidence) = scope.work_axis_construction() else {
        return Ok(Axis::default());
    };
    let [candidate] = evidence.candidates.as_slice() else {
        if evidence.candidates.len() > 1 {
            losses.push(F3dLossCode::FeatureWorkAxisCandidatesUnresolved.note(format!("WorkAxis scope {} retains {} independently attributable carrier readings; their competition leaves the neutral line and construction unresolved.", scope.id, evidence.candidates.len())));
        }
        return Ok(Axis::default());
    };
    let run = match &candidate.source {
        Some(
            DesignWorkAxisSource::PointDirection { inputs, .. }
            | DesignWorkAxisSource::TwoPoint { inputs, .. },
        ) => Some(inputs),
        _ => None,
    };
    let count = run.map_or(0, |v| v.references.len()) + 1;
    let width = std::mem::size_of::<ConstructionInput>()
        + std::mem::size_of::<Option<[f64; 3]>>()
        + std::mem::size_of::<Picked>();
    let bytes = count
        .checked_mul(width)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("WorkAxis input allocation overflow"))?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(bytes),
        "WorkAxis neutral inputs",
    )?;
    let mut axis = Axis::default();
    let leading_layout_assumed =
        matches!(candidate.prefix.leading_block, ReadField::Value(value) if value != 0);
    let legacy_version_assumed = matches!(
        candidate.source,
        Some(DesignWorkAxisSource::TwoPoint { .. } | DesignWorkAxisSource::DirectCarrier { .. })
    ) && candidate
        .version
        .value()
        .is_some_and(|version| PointDirectionVersion::new(*version).is_none());
    let origin = own_point(&candidate.frame, &candidate.origin);
    let displacement = own_vector(&candidate.frame, &candidate.displacement);
    let geometry = holds_line(candidate.source.as_ref());
    let mut two_point = None;
    let mut parameters_zero = true;
    let mut roles_from_rule = false;
    let mut tangent_zero = true;
    match &candidate.source {
        None => axis.inputs.push(unread_input()),
        Some(DesignWorkAxisSource::DirectCarrier { .. }) => axis.inputs.push(unread_input()),
        Some(DesignWorkAxisSource::TwoPoint { inputs: run, .. }) => {
            let (known_inputs, points) = inputs(candidate, run);
            note_null(scope, run, losses);
            axis.inputs = known_inputs;
            two_point = Some((
                run.complete() && run.declared == ReadField::Value(2),
                points,
            ));
        }
        Some(DesignWorkAxisSource::PointDirection {
            bounding_box_index,
            point_parameters,
            reference_type,
            tangent_prefix,
            tangent,
            inputs: run,
        }) => {
            integer_option(
                &mut axis.native_options,
                cadmpeg_ir::codec_name!("f3d:bounding_box_index"),
                *bounding_box_index,
            );
            integer_option(
                &mut axis.native_options,
                cadmpeg_ir::codec_name!("f3d:reference_type"),
                *reference_type,
            );
            for (key, value) in [
                cadmpeg_ir::codec_name!("f3d:point_parameter_0"),
                cadmpeg_ir::codec_name!("f3d:point_parameter_1"),
            ]
            .into_iter()
            .zip(point_parameters)
            {
                scalar_option(&mut axis.native_options, key, *value);
            }
            if let ReadField::Value(prefix) = tangent_prefix {
                integer_option(
                    &mut axis.native_options,
                    cadmpeg_ir::codec_name!("f3d:tangent_prefix"),
                    ReadField::Value(u32::from(*prefix)),
                );
            }
            for ((index, value), key) in tangent.iter().enumerate().zip([
                cadmpeg_ir::codec_name!("f3d:tangent_0"),
                cadmpeg_ir::codec_name!("f3d:tangent_1"),
                cadmpeg_ir::codec_name!("f3d:tangent_2"),
            ]) {
                if let ReadField::Value(value) = value {
                    if let Some(length) = Length::new(value.get() * MM_PER_CM) {
                        axis.native_options
                            .insert(key, NativeOption::Length(Dimension::Literal(length)));
                    } else {
                        losses.push(F3dLossCode::FeatureWorkAxisGeometryUnrepresentable.note(format!("WorkAxis scope {} retains tangent component {index} natively because its millimetre value is not finite.", scope.id)));
                    }
                }
            }
            let (known_inputs, points) = inputs(candidate, run);
            note_null(scope, run, losses);
            axis.inputs = known_inputs;
            parameters_zero = values(point_parameters) == Some([0.0, 0.0]);
            tangent_zero = tangent_prefix.value().is_none_or(|prefix| *prefix == 0)
                && tangent
                    .iter()
                    .filter_map(ReadField::value)
                    .all(|value| value.get() == 0.0);
            if point_parameters
                .iter()
                .filter_map(ReadField::value)
                .any(|value| value.get() != 0.0)
                && geometry
            {
                losses.push(F3dLossCode::FeatureWorkAxisNonzeroParametersSolvedAssumed.note(format!("WorkAxis scope {} assumes its stored position and direction remain the solved line with nonzero point parameters; all source parameters remain in its native evidence.", scope.id)));
            }
            if *reference_type == ReadField::Value(12) {
                two_point = Some((
                    run.complete() && run.declared == ReadField::Value(2),
                    points,
                ));
            } else if *reference_type == ReadField::Value(NORMAL_TO_FACE_AT_POINT)
                && normal_at_point_inputs(run, &points, origin)
            {
                for (input, relation) in axis
                    .inputs
                    .iter_mut()
                    .zip([Relation::Perpendicular, Relation::Coincident])
                {
                    input.role = Some(InputRole {
                        subject: Subject::Whole,
                        relation,
                    });
                }
                losses.push(F3dLossCode::FeatureWorkAxisNormalAtPointRolesAssumed.note(format!("WorkAxis scope {} states its first input as the face and its second as the point of an axis normal to a face at a point; the decoder checks the input classes only where the carrier stores them, and does not check every input against the stored line.", scope.id)));
            } else if reference_type.value().is_some() {
                if let Some(relations) = rule_roles(*reference_type, run, &candidate.endpoints)
                    .filter(|relations| {
                        relations.len() == axis.inputs.len()
                            && geometry
                            && (parameters_zero
                                || *reference_type == ReadField::Value(PERPENDICULAR_AT_POINT))
                            && candidate.complete
                            && !leading_layout_assumed
                    })
                {
                    for (input, relation) in axis.inputs.iter_mut().zip(relations) {
                        input.role = Some(InputRole {
                            subject: Subject::Whole,
                            relation,
                        });
                    }
                    roles_from_rule = true;
                    if !inputs_agree_with_line(scope, run) {
                        losses.push(F3dLossCode::FeatureWorkAxisInputRolesUnchecked.note(format!("WorkAxis scope {} states the roles of its inputs from refType {}; it assumes that an input without an inline class is a recipe selection, and it does not check those roles against the stored line for every input.", scope.id, reference_type.value().map_or_else(String::new, u32::to_string))));
                    }
                } else {
                    losses.push(F3dLossCode::FeatureWorkAxisRuleUnassigned.note(format!("WorkAxis scope {} retains refType {:?} and its input occurrences with unresolved construction roles; its position and direction supply the stored solved line where representable.", scope.id, reference_type.value())));
                }
            }
        }
    }
    if geometry && !candidate.complete && candidate.source.is_some() {
        losses.push(F3dLossCode::FeatureWorkAxisPartialCarrierSolvedAssumed.note(format!("WorkAxis scope {} assumes independently readable stored line components retain their solved meaning after a damaged carrier member; unreadable parts retain the source bytes.", scope.id)));
    }
    if geometry && leading_layout_assumed {
        losses.push(F3dLossCode::FeatureWorkAxisLeadingBlockLayoutAssumed.note(format!("WorkAxis scope {} assumes its nonzero leading-block byte has the prior one-byte extent before the property and stored-line fields; the prologue remains retained as unreadable source evidence.", scope.id)));
    }
    if geometry
        && matches!(
            candidate.source,
            Some(
                DesignWorkAxisSource::TwoPoint { .. } | DesignWorkAxisSource::DirectCarrier { .. }
            )
        )
    {
        if legacy_version_assumed {
            losses.push(F3dLossCode::FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed.note(format!("WorkAxis scope {} assumes its registered unsupported point-direction revision {:?} retains the independently framed legacy carrier and endpoint layout; the stored line and known operand points follow that alternative reading with unresolved authored roles.", scope.id, candidate.version.value())));
        } else if matches!(
            candidate.source,
            Some(DesignWorkAxisSource::DirectCarrier { .. })
        ) {
            losses.push(F3dLossCode::FeatureWorkAxisLegacyLayoutAssumed.note(format!("WorkAxis scope {} assumes its admitted scope and fixed carrier/support frames identify the legacy solved-axis layout independently of segment-local class spellings.", scope.id)));
        }
    }
    if let Some((arity, points)) = two_point {
        let expected = origin.zip(displacement).map(|(origin, displacement)| {
            [
                origin,
                std::array::from_fn(|index| origin[index] + displacement[index]),
            ]
        });
        let mut deviation: f64 = 0.0;
        let mut comparable = false;
        let corroborated = if let (Some(expected), [Some(first), Some(second)]) =
            (expected, points.as_slice())
        {
            comparable = expected.iter().flatten().all(|value| value.is_finite());
            if comparable {
                deviation = [*first, *second]
                    .iter()
                    .flatten()
                    .zip(expected.iter().flatten())
                    .map(|(actual, expected)| (actual - expected).abs())
                    .fold(0.0, f64::max);
            }
            arity
                && geometry
                && !leading_layout_assumed
                && !legacy_version_assumed
                && comparable
                && parameters_zero
                && displacement
                    .is_some_and(|value| value[0].hypot(value[1]).hypot(value[2]) > f64::EPSILON)
                && deviation <= EPS_ENDPOINT_CM
        } else {
            false
        };
        if corroborated {
            for input in &mut axis.inputs {
                input.role = Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                });
            }
            if deviation > 0.0 {
                losses.push(F3dLossCode::FeatureWorkAxisEndpointToleranceAssumed.note(format!("WorkAxis scope {} assumes its source point operands agree with the stored endpoints within {EPS_ENDPOINT_CM:e} cm; maximum deviation is {deviation:e} cm.", scope.id)));
            }
        } else if geometry {
            let code = if comparable && deviation > EPS_ENDPOINT_CM {
                F3dLossCode::FeatureWorkAxisTwoPointConflictSolvedAssumed
            } else {
                F3dLossCode::FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed
            };
            losses.push(code.note(format!("WorkAxis scope {} assumes its separately stored line remains the solved result while its two-point construction is unresolved; known operand points retain unknown roles.", scope.id)));
        }
    }
    if geometry {
        let line_origin = origin.and_then(point);
        let line_direction = displacement.and_then(unit);
        if origin.is_some() && line_origin.is_none()
            || displacement.is_some() && line_direction.is_none()
        {
            losses.push(F3dLossCode::FeatureWorkAxisGeometryUnrepresentable.note(format!("WorkAxis scope {} states no solved line because its source origin conversion or nonzero direction admission is unresolved; every component read remains typed in the scope's native record.", scope.id)));
        } else if origin.is_some() != displacement.is_some() {
            losses.push(F3dLossCode::FeatureWorkAxisPartialLineNative.note(format!("WorkAxis scope {} states no solved line because only its {} was read; the part read remains typed in the scope's native record.", scope.id, if origin.is_some() { "origin" } else { "direction" })));
        }
        axis.line = line_origin
            .zip(line_direction)
            .map(|(origin, direction)| AxisValue { origin, direction });
    }
    // The line and the input roles then state all that the carrier says.
    if roles_from_rule && parameters_zero && tangent_zero && axis.line.is_some() {
        axis.native_options = NativeOptions::new();
    }
    if axis.inputs.iter().all(is_unread) && axis.line.is_none() {
        return Ok(Axis::default());
    }
    Ok(axis)
}

/// Whether each input of `run` selects the one entity that agrees with the
/// stored line of `scope`. A ranked entity does not count: the names alone can
/// select another entity before it.
fn inputs_agree_with_line(scope: &DesignParameterScope, run: &AxisReferenceRun) -> bool {
    run.references.iter().all(|reference| {
        reference.local().is_some_and(|(target, _)| {
            scope.datum_inputs.iter().any(|input| {
                u64::from(input.record_index) == target
                    && input.entity.as_ref().is_some_and(|entity| !entity.ranked)
            })
        })
    })
}

/// The relations that the inputs of a run take under the rule of
/// `reference_type`: `16`, the line where two planes meet; `8`, a straight
/// edge; `6`, the axis of a face of revolution; `19`, the line through a point
/// perpendicular to a face, whose one input is the face. `None` for another
/// rule, or a run that does not hold that many distinct same-segment inputs
/// read in full, each without an inline class other than the recipe selection,
/// none of which names a record with a point-data frame.
fn rule_roles(
    reference_type: ReadField<u32>,
    run: &AxisReferenceRun,
    endpoints: &[crate::records::feature::work_axes::AxisEndpoint],
) -> Option<Vec<Relation>> {
    use crate::records::feature::path_features::pipe::RECIPE_GUID;

    let relations = match reference_type.value().copied()? {
        16 => vec![Relation::Coincident, Relation::Coincident],
        8 => vec![Relation::Coincident],
        6 => vec![Relation::AxisOf],
        PERPENDICULAR_AT_POINT => vec![Relation::Perpendicular],
        _ => return None,
    };
    let targets = run
        .references
        .iter()
        .map(|reference| {
            reference
                .local()
                .filter(|(_, inline)| {
                    inline.is_none_or(|guid| guid.eq_ignore_ascii_case(RECIPE_GUID))
                })
                .map(|(target, _)| target)
        })
        .collect::<Option<Vec<_>>>()?;
    let distinct = targets
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let point = targets.iter().any(|target| {
        endpoints.iter().any(|endpoint| {
            u64::from(endpoint.record_index) == *target && !endpoint.readings.is_empty()
        })
    });
    (run.complete() && targets.len() == relations.len() && distinct == targets.len() && !point)
        .then_some(relations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::feature::datum_input::{
        DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
    };
    use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
    use crate::records::feature::work_axes::{AxisEndpoint, DesignWorkAxisConstruction};

    fn reference(target: u64) -> AxisReference {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        crate::bytes::reference_fields::read_reference_fields(&bytes, 0)
            .fields
            .into_owned()
    }

    #[test]
    fn a_ranked_entity_leaves_the_input_of_an_axis_unchecked() {
        let run = AxisReferenceRun {
            declared: ReadField::Value(2),
            references: [42, 43].map(reference).into(),
        };
        let mut scope = DesignParameterScope::empty(
            "f3d:test/BulkStream.dat:scope#ranked",
            DesignFeatureKind::WorkAxis,
            1,
        );
        for (ranked, agree) in [(false, true), (true, false)] {
            scope.datum_inputs = [(42, false), (43, ranked)]
                .map(|(record_index, ranked)| DesignDatumInput {
                    record_index,
                    entity: Some(DesignDatumEntity {
                        state_id: 4,
                        kind: DesignDatumEntityKind::Face,
                        slot: 7,
                        brep_source: None,
                        ranked,
                    }),
                    point_native_id: None,
                })
                .into();
            assert_eq!(inputs_agree_with_line(&scope, &run), agree);
        }
        scope.datum_inputs.truncate(1);
        assert!(!inputs_agree_with_line(&scope, &run));
    }

    #[test]
    fn repeated_work_axis_inputs_are_native_picks_witnessed_by_their_agreed_points() {
        let first = [1.0, 2.0, 3.0];
        let other = [4.0, 5.0, 6.0];
        for readings in [
            [Some(first), Some(other), Some(first)],
            [Some(other), Some(first), Some(first)],
            [Some(first), None, Some(first)],
            [None, Some(first), Some(first)],
        ] {
            let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
            let endpoint = |record_index, position: Option<[f64; 3]>| AxisEndpoint {
                record_index,
                unique_frame: true,
                readings: vec![AxisEndpointReading {
                    position: position.map_or([ReadField::Unread; 3], |v| v.map(real)),
                    complete: position.is_some(),
                    ..Default::default()
                }],
            };
            let mut endpoints = vec![endpoint(42, Some(first))];
            endpoints.extend(readings.into_iter().map(|point| endpoint(43, point)));
            let candidate = DesignWorkAxisCandidate {
                origin: [real(0.0); 3],
                displacement: [real(0.0), real(0.0), real(1.0)],
                source: Some(DesignWorkAxisSource::TwoPoint {
                    value_count: ReadField::Value(8),
                    reserved: [real(0.0); 2],
                    inputs: AxisReferenceRun {
                        declared: ReadField::Value(4),
                        references: [42, 43, 42, 43].map(reference).into(),
                    },
                }),
                endpoints,
                complete: true,
                ..Default::default()
            };
            let mut scope = DesignParameterScope::empty(
                "f3d:test/BulkStream.dat:scope#repeated",
                DesignFeatureKind::WorkAxis,
                1,
            );
            let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
                panic!("axis payload")
            };
            *slot = Some(DesignWorkAxisConstruction {
                candidates: vec![candidate],
                ..Default::default()
            });
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let axis = read(&ctx, &scope, &mut Vec::new()).unwrap();
            assert_eq!(axis.inputs.len(), 4);
            for (index, input) in axis.inputs.iter().enumerate() {
                assert!(input.role.is_none() && input.value.is_none());
                let Some(InputReference::Picks(selection)) = &input.reference else {
                    panic!("a selection")
                };
                assert!(matches!(selection.at, Anchor::Input));
                let Picks::Named(picks) = &selection.picks else {
                    panic!("named picks")
                };
                let [pick] = picks.as_slice() else {
                    panic!("one pick")
                };
                assert!(matches!(pick.target, PickTarget::Native { within: None }));
                let target = if index % 2 == 0 { 42 } else { 43 };
                assert_eq!(
                    pick.native.as_ref().map(|name| &name.value),
                    Some(&NativeNameValue::Integers(vec![target]))
                );
                let witness = pick.witness.as_ref().and_then(|witness| witness.point);
                if index % 2 == 0 {
                    assert_eq!(witness.unwrap().get(), Point3::new(10.0, 20.0, 30.0));
                } else {
                    assert!(witness.is_none(), "conflicting readings state no witness");
                }
            }
        }
    }

    #[test]
    fn source_less_lines_project_whole_with_an_unread_input_or_as_the_unresolved_family() {
        let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
        for (origin, direction) in [(true, true), (true, false), (false, true), (false, false)] {
            let candidate = DesignWorkAxisCandidate {
                origin: if origin {
                    [real(1.0), real(2.0), real(3.0)]
                } else {
                    [ReadField::Unread; 3]
                },
                displacement: if direction {
                    [real(0.0), real(0.0), real(2.0)]
                } else {
                    [ReadField::Unread; 3]
                },
                ..Default::default()
            };
            let mut scope = DesignParameterScope::empty(
                "f3d:test/BulkStream.dat:scope#1",
                DesignFeatureKind::WorkAxis,
                1,
            );
            let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
                panic!("axis payload")
            };
            *slot = Some(DesignWorkAxisConstruction {
                candidates: vec![candidate],
                ..Default::default()
            });
            let mut losses = Vec::new();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let axis = read(&ctx, &scope, &mut losses).unwrap();
            assert!(
                losses
                    .iter()
                    .all(|loss| loss.code == F3dLossCode::FeatureWorkAxisPartialLineNative.kind()),
                "source-less values do not assert a damaged source carrier"
            );
            assert_eq!(losses.len(), usize::from(origin != direction));
            if origin && direction {
                assert!(axis.line.is_some());
                let [input] = axis.inputs.as_slice() else {
                    panic!("one input for the unread references")
                };
                assert!(is_unread(input) && input.role.is_none());
            } else {
                assert!(axis.line.is_none() && axis.inputs.is_empty());
            }
        }
    }

    #[test]
    fn an_axis_stated_by_its_rule_keeps_no_carrier_options() {
        let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
        let mut local = vec![1];
        local.extend_from_slice(&42u64.to_le_bytes());
        local.extend_from_slice(&[0, 0]);
        let reference = crate::bytes::reference_fields::read_reference_fields(&local, 0)
            .fields
            .into_owned();
        let absent = [ReadField::Absent; 3];
        let zero = [real(0.0); 3];
        let nonzero = [real(0.0), real(0.0), real(1.0)];
        let none = ReadField::Absent;
        for (bounding_box_index, reference_type, parameter, prefix, tangent, stated) in [
            (8, 6, 0.0, none, absent, true),
            (8, 6, 0.0, ReadField::Value(0), zero, true),
            (8, 6, 0.0, ReadField::Value(1), zero, false),
            (8, 6, 0.0, ReadField::Value(0), nonzero, false),
            (7, 6, 0.0, none, absent, false),
            (8, 19, 1.0, none, absent, false),
            (8, 7, 0.0, none, absent, false),
        ] {
            let candidate = DesignWorkAxisCandidate {
                origin: [real(0.0); 3],
                displacement: [real(0.0), real(0.0), real(1.0)],
                source: Some(DesignWorkAxisSource::PointDirection {
                    bounding_box_index: ReadField::Value(bounding_box_index),
                    point_parameters: [real(parameter); 2],
                    reference_type: ReadField::Value(reference_type),
                    tangent_prefix: prefix,
                    tangent,
                    inputs: AxisReferenceRun {
                        declared: ReadField::Value(1),
                        references: vec![reference.clone()],
                    },
                }),
                complete: true,
                ..Default::default()
            };
            let mut losses = Vec::new();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let axis = super::read(&ctx, &axis_scope(candidate), &mut losses).unwrap();
            assert_eq!(axis.native_options.is_empty(), stated);
        }
    }

    fn axis_scope(candidate: DesignWorkAxisCandidate) -> DesignParameterScope {
        let mut scope = DesignParameterScope::empty(
            "f3d:test/BulkStream.dat:scope#2",
            DesignFeatureKind::WorkAxis,
            1,
        );
        let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
            panic!("axis payload")
        };
        *slot = Some(DesignWorkAxisConstruction {
            candidates: vec![candidate],
            ..Default::default()
        });
        scope
    }

    fn native_value(input: &ConstructionInput) -> Option<&NativeNameValue> {
        let Some(InputReference::Picks(selection)) = &input.reference else {
            return None;
        };
        let Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        matches!(pick.target, PickTarget::Native { within: None })
            .then_some(())
            .and(pick.native.as_ref().map(|name| &name.value))
    }

    #[test]
    fn each_reference_read_in_full_is_named_and_an_unread_tail_is_one_unread_input() {
        let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
        let read = |bytes: &[u8]| {
            crate::bytes::reference_fields::read_reference_fields(bytes, 0)
                .fields
                .into_owned()
        };
        let mut local = vec![1];
        local.extend_from_slice(&42u64.to_le_bytes());
        local.extend_from_slice(&[0, 0]);
        let mut segment = vec![1];
        segment.extend_from_slice(&43u64.to_le_bytes());
        segment.extend_from_slice(&[0, 1]);
        segment.extend_from_slice(&7u32.to_le_bytes());
        let truncated = &segment[..12];
        for (declared, references, unread) in [
            (4, vec![read(&local), read(&[0]), read(&segment)], true),
            (3, vec![read(&local), read(&[0]), read(truncated)], true),
            (3, vec![read(&local), read(&[0]), read(&segment)], false),
        ] {
            let candidate = DesignWorkAxisCandidate {
                origin: [real(0.0); 3],
                displacement: [real(0.0), real(0.0), real(1.0)],
                source: Some(DesignWorkAxisSource::PointDirection {
                    bounding_box_index: ReadField::Value(8),
                    point_parameters: [real(0.0); 2],
                    reference_type: ReadField::Value(18),
                    tangent_prefix: ReadField::Absent,
                    tangent: [ReadField::Absent; 3],
                    inputs: AxisReferenceRun {
                        declared: ReadField::Value(declared),
                        references,
                    },
                }),
                complete: true,
                ..Default::default()
            };
            let mut losses = Vec::new();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let axis = super::read(&ctx, &axis_scope(candidate), &mut losses).unwrap();
            assert!(axis.line.is_some());
            assert!(losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::FeatureWorkAxisInputNull.kind()));
            let named = axis
                .inputs
                .iter()
                .filter_map(native_value)
                .collect::<Vec<_>>();
            let truncated_tail = declared == 3 && unread;
            let mut expected = vec![NativeNameValue::Integers(vec![42])];
            if !truncated_tail {
                expected.push(NativeNameValue::Bytes(Base64Bytes(segment.clone())));
            }
            assert_eq!(named, expected.iter().collect::<Vec<_>>());
            assert_eq!(
                axis.inputs.iter().filter(|input| is_unread(input)).count(),
                usize::from(unread)
            );
            assert_eq!(axis.inputs.len(), expected.len() + usize::from(unread));
            assert_eq!(axis.inputs.last().is_some_and(is_unread), unread);
        }
    }

    #[test]
    fn a_direct_carrier_axis_states_its_line_and_one_unread_input() {
        let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
        let candidate = DesignWorkAxisCandidate {
            origin: [real(1.0), real(2.0), real(3.0)],
            displacement: [real(0.0), real(0.0), real(2.0)],
            source: Some(DesignWorkAxisSource::DirectCarrier {
                value_count: ReadField::Value(8),
                reserved: [real(0.0); 2],
                reference_count: ReadField::Value(6),
                reference_preamble: ReadField::Value(1),
                support_record_index: 9,
            }),
            complete: true,
            ..Default::default()
        };
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let axis = read(&ctx, &axis_scope(candidate), &mut Vec::new()).unwrap();
        assert!(axis.line.is_some());
        let [input] = axis.inputs.as_slice() else {
            panic!("one input")
        };
        assert!(is_unread(input) && input.role.is_none() && input.value.is_none());
    }

    /// A candidate with the line of `source` along the Z axis.
    fn solved(source: DesignWorkAxisSource, version: ReadField<u32>) -> DesignWorkAxisCandidate {
        let real = |v| ReadField::Value(FiniteReal::new(v).unwrap());
        DesignWorkAxisCandidate {
            version,
            origin: [real(1.0), real(2.0), real(3.0)],
            displacement: [real(0.0), real(0.0), real(2.0)],
            source: Some(source),
            complete: true,
            ..Default::default()
        }
    }

    fn direct_carrier() -> DesignWorkAxisSource {
        DesignWorkAxisSource::DirectCarrier {
            value_count: ReadField::Value(8),
            reserved: [ReadField::Value(FiniteReal::new(0.0).unwrap()); 2],
            reference_count: ReadField::Value(6),
            reference_preamble: ReadField::Value(1),
            support_record_index: 9,
        }
    }

    #[test]
    fn a_solved_line_read_without_its_construction_is_one_loss() {
        let two_point = DesignWorkAxisSource::TwoPoint {
            value_count: ReadField::Value(8),
            reserved: [ReadField::Value(FiniteReal::new(0.0).unwrap()); 2],
            inputs: AxisReferenceRun {
                declared: ReadField::Value(2),
                references: [42, 43].map(reference).into(),
            },
        };
        for (candidate, inputs, code) in [
            (
                solved(direct_carrier(), ReadField::Absent),
                1,
                F3dLossCode::FeatureWorkAxisLegacyLayoutAssumed,
            ),
            (
                solved(direct_carrier(), ReadField::Value(99)),
                1,
                F3dLossCode::FeatureWorkAxisUnsupportedVersionLegacyLayoutAssumed,
            ),
            (
                solved(two_point, ReadField::Absent),
                2,
                F3dLossCode::FeatureWorkAxisTwoPointOperandsUnresolvedSolvedAssumed,
            ),
        ] {
            let scope = axis_scope(candidate);
            let mut losses = Vec::new();
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let axis = read(&ctx, &scope, &mut losses).unwrap();
            let [loss] = losses.as_slice() else {
                panic!("one loss: {losses:?}")
            };
            assert_eq!(loss.code, code.kind());
            assert!(loss.message.contains(&scope.id), "{}", loss.message);
            let line = axis.line.expect("the solved line");
            assert_eq!(line.origin.get(), Point3::new(10.0, 20.0, 30.0));
            assert_eq!(*line.direction.as_raw(), Vector3::new(0.0, 0.0, 1.0));
            assert_eq!(axis.inputs.len(), inputs);
            assert!(axis.inputs.iter().all(|input| input.role.is_none()));
        }
    }

    #[test]
    fn competing_readings_of_an_axis_are_a_loss_and_state_no_line() {
        let mut scope = axis_scope(solved(direct_carrier(), ReadField::Absent));
        let DesignScopePayloadMut::WorkAxis(Some(construction)) = scope.payload_mut() else {
            panic!("axis payload")
        };
        construction
            .candidates
            .push(solved(direct_carrier(), ReadField::Absent));
        let mut losses = Vec::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let axis = read(&ctx, &scope, &mut losses).unwrap();
        assert!(axis.line.is_none() && axis.inputs.is_empty());
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureWorkAxisCandidatesUnresolved.kind()
        );
        assert!(
            loss.message.contains(&scope.id) && loss.message.contains("retains 2 "),
            "{}",
            loss.message
        );
    }
}
