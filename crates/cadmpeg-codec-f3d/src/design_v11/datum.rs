// SPDX-License-Identifier: Apache-2.0
//! Coordinate frames and the source construction data that defines them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::placement_construction::work_planes::{
    ANGLE_REF_TYPE, TANGENT_REF_TYPE,
};
use cadmpeg_ir::design::construction::Construction;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, ConstructionInput, InputReference, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Members, OrderedSelection, PickTarget, Picked, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;

use super::body::{self, Source};
use super::{read, selections};
use crate::design::datum::{axis, position, Frame};
use crate::design::decode::operands::datum_inputs::CENTER_OF_FACE;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::datum_input::DesignDatumInput;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignJointOriginTransform, DesignParameterScope,
};
use cadmpeg_f3d_native::records::feature::work_geometry::joint_origin::DirectJointOriginCarrier;
use cadmpeg_f3d_native::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
};

mod line_angle;
mod one_selection;

#[cfg(test)]
mod tests;

fn datum(element: DatumElement, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        native_options,
        ..Datum::new(element)
    }))
}

/// The solved plane of `scope` in the component of its inputs.
pub(super) fn work_plane(
    scope: &DesignParameterScope,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    Frame::from(scope.work_plane_transform()?).plane(tolerances)
}

/// The solved plane of `scope` in the component that owns it.
pub(super) fn component_plane(
    scope: &DesignParameterScope,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    Frame::from(scope.work_plane_component_transform()?).plane(tolerances)
}

pub(super) fn joint_origin(
    stored: Option<&DesignJointOriginTransform>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let Source { feature, scope, .. } = source;
    let Some((stored, resolved)) = stored.and_then(|stored| {
        let frame = Frame::from(stored.joint_origin_transform)
            .coordinate_system(&source.read.tolerances)?;
        Some((stored, frame))
    }) else {
        losses.push(F3dLossCode::CoordinateSystemFrameUnresolved.note(format!(
            "feature {feature} retains its coordinate frame and construction in the native scope"
        )));
        return None;
    };
    let members = scope.reference_members();
    let native_options = members
        .values()
        .enumerate()
        .filter_map(|(ordinal, record)| {
            Some((
                CodecName::new(
                    &cadmpeg_ir::codec_id!("f3d"),
                    &format!("reference:{ordinal}"),
                )?,
                NativeOption::Integer(Dimension::Literal(i64::from(*record))),
            ))
        })
        .collect::<NativeOptions>();
    let picks = if scope.datum_inputs.is_empty() {
        vec![None]
    } else {
        scope
            .datum_inputs
            .iter()
            .map(|input| Some(frame_input(input, source)))
            .collect()
    };
    losses.push(F3dLossCode::CoordinateSystemConstructionNative.note(format!(
        "feature {feature} transfers its solved coordinate frame; construction references and parameter expressions retain their source meanings"
    )));
    if let Some(inputs) = assumed_coordinate_system_inputs(stored, scope) {
        losses.push(F3dLossCode::CoordinateSystemInputCountAssumed.note(format!(
            "feature {feature} reads the frame of a carrier with {inputs} inputs by the layout of the carriers with one and two inputs"
        )).with_entity(feature.as_str()));
    }
    let inputs = picks
        .into_iter()
        .map(|pick| {
            let reference = pick
                .and_then(|pick| selections::selection(vec![pick]).ok())
                .unwrap_or_else(selections::unread);
            body::input(reference, None)
        })
        .collect();
    Some(datum(
        DatumElement::Frame(Construction::new(inputs, Some(resolved))),
        native_options,
    ))
}

fn frame_input(input: &DesignDatumInput, source: &Source<'_>) -> Picked {
    sketch_point(input, source).map_or_else(
        || source.read.pick(source.scope, input.record_index),
        |target| read::named(target, input.record_index),
    )
}

fn sketch_point(input: &DesignDatumInput, source: &Source<'_>) -> Option<PickTarget> {
    source.read.sketch_entity(input.point_native_id.as_deref()?)
}

fn assumed_coordinate_system_inputs(
    stored: &DesignJointOriginTransform,
    scope: &DesignParameterScope,
) -> Option<u32> {
    let length = usize::try_from(stored.carrier.as_ref()?.frame_length).ok()?;
    DirectJointOriginCarrier::for_scope(scope, length)
        .into_iter()
        .find_map(|carrier| carrier.assumed_inputs())
}

const OFFSET_REF_TYPE: u32 = 2;

fn plane_offset(source: &Source<'_>) -> Option<Result<ScalarDimension, &'static str>> {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != OFFSET_REF_TYPE {
        return None;
    }
    let owned =
        |reference: &cadmpeg_f3d_native::records::placement_construction::PlacementReference,
         role: &str| {
            let record = u32::try_from(reference.local_target()?).ok()?;
            source
                .owner(record, &length)
                .filter(|parameter| super::pattern::has_role(parameter, role))
        };
    Some((|| {
        if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
        {
            return Err("its placement has no checked solved frame");
        }
        let [along] = placement.fields.values.members.as_slice() else {
            return Err("its placement names no single AlongDistance owner");
        };
        let distance = owned(along, "AlongDistance")
            .filter(|parameter| evaluated(parameter).is_some())
            .ok_or("its placement value names no evaluated AlongDistance parameter of the plane")?;
        extra_offset_zero(source, placement)?;
        Ok(ScalarDimension::Length(Dimension::Parameter(
            distance.id.clone(),
        )))
    })())
}

pub(super) fn offset_parent_witness(
    plane: &PlaneValue,
    distance: f64,
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    let normal = Vector3::from(plane.normal);
    let origin = plane.origin.get().translated(normal, -distance);
    let surface = PlaneSurface::try_new(origin, normal, Vector3::from(plane.x_axis)).ok()?;
    Some(cadmpeg_ir::design::selection::Witness {
        surface: Some(InlineSurface::Plane(surface)),
        ..Default::default()
    })
}

fn offset_table_path(source: &Source<'_>) -> Option<u32> {
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    let [along] = placement.fields.values.members.as_slice() else {
        return None;
    };
    let extra_offset = placement
        .fields
        .extra_offset
        .as_ref()
        .filter(|named| !named.is_null());
    let is_placement = |record: u32| u64::from(record) == placement.record_index;
    let mut members = source.scope.reference_members().values().copied();
    let table = (
        members.next()?,
        members.next()?,
        members.next()?,
        members.next(),
        members.next(),
    );
    let (owner, path) = match table {
        (owner, path, lead, Some(extra), None) => {
            let owns = source
                .held("ExtraOffset")
                .iter()
                .any(|parameter| source.is_owned_by(parameter, extra));
            let named = extra_offset
                .is_none_or(|reference| reference.local_target() == Some(u64::from(extra)));
            if !owns || !named || !is_placement(lead) {
                return None;
            }
            (owner, path)
        }
        (owner, second, third, None, None) => {
            if !source.held("ExtraOffset").is_empty() || extra_offset.is_some() {
                return None;
            }
            if is_placement(third) {
                (owner, second)
            } else if is_placement(second) {
                (owner, third)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    (along.local_target() == Some(u64::from(owner))).then_some(path)
}

/// The `5662F619` recipe-selection record that the reference table of an offset
/// work plane names as its placement path.
fn offset_recipe_parent_record(source: &Source<'_>) -> Option<u32> {
    let path = offset_table_path(source)?;
    let stream = design_stream(source).ok()?;
    source
        .read
        .sole_type(&stream, path)
        .is_some_and(
            cadmpeg_f3d_native::records::feature::path_features::pipe::is_recipe_of_any_version,
        )
        .then_some(path)
}

fn offset_parent(source: &mut Source<'_>, distance: &ScalarDimension) -> Option<OrderedSelection> {
    use cadmpeg_ir::design::selection::PickTarget;
    let value = offset_value(source, distance)?;
    let tolerances = &source.read.tolerances;
    let (plane, mut pick) = match offset_recipe_parent_record(source) {
        Some(record) => (
            work_plane(source.scope, tolerances)?,
            read::named(PickTarget::Native { within: None }, record),
        ),
        None => (
            component_plane(source.scope, tolerances)?,
            Picked::new(PickTarget::Native { within: None }),
        ),
    };
    let witness = offset_parent_witness(&plane, value)?;
    pick.witness = Some(witness);
    source.mark(
        "value.element.value.inputs.0.reference.value.picks.value.0.witness",
        cadmpeg_ir::Exactness::Inferred,
    );
    Some(source.selection(vec![pick], "the parent plane"))
}

fn offset_value(source: &Source<'_>, distance: &ScalarDimension) -> Option<f64> {
    let ScalarDimension::Length(Dimension::Parameter(id)) = distance else {
        return None;
    };
    source
        .held("AlongDistance")
        .into_iter()
        .find(|parameter| parameter.id == *id)
        .and_then(evaluated)
}

fn parent_origin_entity(
    source: &Source<'_>,
    identity: u64,
) -> Option<(
    crate::design::decode::meta::OriginEntity,
    Option<cadmpeg_ir::design::selection::PickContext>,
)> {
    let (read, scope) = (source.read, source.scope);
    if let Some(entity) = read.origin_entity(scope, identity) {
        return Some((entity, None));
    }
    let entity = read.root_origin_entity(scope, identity)?;
    let elsewhere = read.origin_elsewhere(scope, identity, source.component);
    Some((entity, elsewhere.map(|(_, context)| context)))
}

/// The origin plane or earlier work plane whose persistent identity the entity
/// selection at `record` stores: its origin, its normal, and its pick.
pub(super) fn selected_plane(
    source: &Source<'_>,
    record: u32,
    identity: u64,
) -> Option<(Point3, Vector3, Picked)> {
    use crate::design::decode::meta::OriginEntity;

    if let Some((entity @ OriginEntity::Plane(plane), context)) =
        parent_origin_entity(source, identity)
    {
        let mut normal = [0.0; 3];
        *normal.get_mut(2_usize.checked_sub(plane)?)? = 1.0;
        return Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(normal[0], normal[1], normal[2]),
            Picked {
                context,
                ..read::origin_pick(record, entity)
            },
        ));
    }
    let plane = source
        .read
        .work_plane_for_identity(source.scope, identity)
        .filter(|plane| plane.record_index != source.scope.record_index)?;
    let id = crate::record_ids::neutral_feature_id(plane);
    if !source.read.precedes_if_ordered(&id, source.feature) {
        return None;
    }
    let frame = component_plane(plane, &source.read.tolerances)?;
    let mut pick = source.read.datum(plane)?;
    if plane.product_owner != source.scope.product_owner {
        pick.context = source.read.datum_context(plane, source.component);
    }
    Some((frame.origin.get(), Vector3::from(frame.normal), pick))
}

/// The origin plane, earlier work plane, or planar sketch frame that the
/// placement path of an offset work plane names. The one bound input selection
/// of the plane is that path (see [`offset_table_path`]): a persistent entity
/// selection whose primary identity names an origin plane or an earlier work
/// plane, or a `4BD53E5A` v0 sketch-profile selection whose owning planar sketch
/// precedes the plane. The solved frame of the work plane has the normal of that
/// parent plane, in direction within the angular tolerance, and its origin at
/// `distance` along that normal from the parent's origin within the linear
/// tolerance (for a sketch-profile parent, within linear tolerance along the
/// normal). `None` otherwise.
fn offset_known_parent(source: &Source<'_>, distance: f64) -> Option<Picked> {
    use cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput;
    use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
    use cadmpeg_ir::math::portable::Portable;

    let mut selections = source
        .scope
        .work_plane_frame()?
        .input_selections
        .as_deref()?
        .iter();
    let (Some(input_selection), None) = (selections.next(), selections.next()) else {
        return None;
    };
    let record = input_selection.record_index();
    if offset_table_path(source)? != record {
        return None;
    }
    let stream = design_stream(source).ok()?;
    let tolerances = source.read.tolerances;
    let frame = work_plane(source.scope, &tolerances)?;
    let origin = frame.origin.get();
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let frame_normal = Vector3::from(frame.normal);
    match input_selection {
        DesignWorkPlaneInput::Entity(selection) => {
            if source
                .read
                .sole_type(&stream, record)
                .is_none_or(|design_type| {
                    !cadmpeg_f3d_native::records::feature::path_features::pipe::is_persistent(
                        design_type,
                    )
                })
            {
                return None;
            }
            let (parent_origin, parent_normal, pick) =
                selected_plane(source, record, selection.primary_identity)?;
            let offset = parent_normal.scale(distance);
            let delta = Vector3::new(
                origin.x - parent_origin.x - offset.x,
                origin.y - parent_origin.y - offset.y,
                origin.z - parent_origin.z - offset.z,
            );
            (frame_normal.dot(parent_normal) > 0.0
                && frame_normal.cross(parent_normal).norm() <= angular.portable_sin()
                && delta.norm() <= linear)
                .then_some(pick)
        }
        DesignWorkPlaneInput::SketchProfile(profile) => {
            if source.read.sole_type(&stream, record).is_none_or(|design_type| {
                design_type.version != 0
                    || !design_type.is_type(
                        crate::design::decode::operands::work_constructions::SKETCH_PROFILE_TYPE_GUID,
                    )
            }) {
                return None;
            }
            let (sketch, sketch_feature, sketch_frame) = source
                .read
                .sketch_for_scope(source.scope, profile.sketch_record_index)?;
            if !source
                .read
                .precedes_if_ordered(&sketch_feature, source.feature)
            {
                return None;
            }
            let parent_origin = sketch_frame.origin.get();
            let parent_normal = Vector3::from(sketch_frame.z_axis);
            let offset = parent_normal.scale(distance);
            let delta = Vector3::new(
                origin.x - parent_origin.x - offset.x,
                origin.y - parent_origin.y - offset.y,
                origin.z - parent_origin.z - offset.z,
            );
            (frame_normal.dot(parent_normal) > 0.0
                && frame_normal.cross(parent_normal).norm() <= angular.portable_sin()
                && delta.dot(parent_normal).abs() <= linear)
                .then(|| {
                    read::named(
                        PickTarget::SketchFrame {
                            sketch,
                            entity: PrincipalEntity::XyPlane,
                        },
                        record,
                    )
                })
        }
        DesignWorkPlaneInput::Recipe(_) | DesignWorkPlaneInput::SketchCurve(_) => None,
    }
}

fn evaluated(parameter: &cadmpeg_ir::design::parameter::DesignParameter) -> Option<f64> {
    match parameter.value {
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

fn extra_offset_zero(
    source: &Source<'_>,
    placement: &cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction,
) -> Result<(), &'static str> {
    if source
        .held("ExtraOffset")
        .into_iter()
        .any(|extra| evaluated(extra) != Some(0.0))
    {
        return Err("an ExtraOffset parameter of the plane is not an evaluated zero");
    }
    if let Some(extra) = placement
        .fields
        .extra_offset
        .as_ref()
        .filter(|extra| !extra.is_null())
    {
        let named = extra
            .local_target()
            .and_then(|record| u32::try_from(record).ok())
            .and_then(|record| source.owner(record, &ValueKind::Quantity(Quantity::LENGTH)))
            .is_some_and(|parameter| super::pattern::has_role(parameter, "ExtraOffset"));
        if !named {
            return Err("its extraOffset names no ExtraOffset parameter of the plane");
        }
    }
    Ok(())
}

fn design_stream(source: &Source<'_>) -> Result<String, &'static str> {
    cadmpeg_f3d_native::ids::native_stream(&source.scope.id)
        .and_then(cadmpeg_f3d_native::ids::stream_entry_name)
        .ok_or("its stream is not a Design stream")
}

const MIDPLANE_REF_TYPE: u32 = 5;
const TWO_EDGES_REF_TYPE: u32 = 8;

fn plane_rule_inputs(source: &Source<'_>) -> Option<(u32, Result<[u32; 2], &'static str>)> {
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    let ref_type = placement.fields.ref_type.value;
    if ![MIDPLANE_REF_TYPE, TWO_EDGES_REF_TYPE, TANGENT_REF_TYPE].contains(&ref_type) {
        return None;
    }
    Some((
        ref_type,
        (|| {
            if crate::design::decode::placement_construction::checked_solved_frame(placement)
                .is_none()
            {
                return Err("its placement has no checked solved frame");
            }
            let fields = &placement.fields;
            if fields.plane_references.count.value != 0
                || fields.names_edges()
                || fields.values.count.value != 0
            {
                return Err("its placement names references or values that the rule does not read");
            }
            if source.scope.work_plane_reference().is_some() {
                return Err("its frame names a reference record");
            }
            extra_offset_zero(source, placement)?;
            let members = source
                .scope
                .reference_members()
                .values()
                .copied()
                .collect::<Vec<u32>>();
            let extras = source.held("ExtraOffset");
            let owned_extra = |record: &u32| {
                extras
                    .iter()
                    .any(|parameter| source.is_owned_by(parameter, *record))
            };
            let [first, second] = match (ref_type, members.as_slice()) {
                (MIDPLANE_REF_TYPE, [lead, first, second])
                    if u64::from(*lead) == placement.record_index =>
                {
                    [*first, *second]
                }
                (TWO_EDGES_REF_TYPE | TANGENT_REF_TYPE, [lead, first, second, owner])
                    if u64::from(*lead) == placement.record_index && owned_extra(owner) =>
                {
                    [*first, *second]
                }
                _ => {
                    return Err(
                        "its reference table is not the placement and two inputs, followed for refType 8 and 11 by the ExtraOffset owner",
                    )
                }
            };
            if first == second {
                return Err("its two inputs are one record");
            }
            let named_extra = fields
                .extra_offset
                .as_ref()
                .filter(|extra| !extra.is_null())
                .map(cadmpeg_f3d_native::records::placement_construction::PlacementReference::local_target);
            let table_owner = members.get(3).map(|owner| u64::from(*owner));
            if named_extra.is_some_and(|named| named.is_none() || named != table_owner) {
                return Err("its extraOffset names no ExtraOffset owner of its reference table");
            }
            let stream = design_stream(source)?;
            let recipe = |input: u32| {
                source.read.sole_type(&stream, input).is_some_and(
                    cadmpeg_f3d_native::records::feature::path_features::pipe::is_recipe,
                )
            };
            if !(recipe(first) && recipe(second)) {
                return Err("an input is not a recipe selection with one registered type");
            }
            if ref_type == TANGENT_REF_TYPE {
                return tangent_order(source, [first, second]);
            }
            Ok([first, second])
        })(),
    ))
}

fn recorded_recipe_kind(
    source: &Source<'_>,
    input: u32,
) -> Option<cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind> {
    use cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput;
    let recorded = source
        .scope
        .work_plane_frame()
        .and_then(|frame| frame.input_selections.as_deref())
        .unwrap_or_default();
    let mut named = recorded
        .iter()
        .filter(|recorded| recorded.record_index() == input);
    match (named.next(), named.next()) {
        (Some(DesignWorkPlaneInput::Recipe(recipe)), None) => Some(recipe.recipe_kind),
        _ => None,
    }
}

fn tangent_order(source: &Source<'_>, inputs: [u32; 2]) -> Result<[u32; 2], &'static str> {
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::{Face, Vertex};
    match (
        recorded_recipe_kind(source, inputs[0]),
        recorded_recipe_kind(source, inputs[1]),
    ) {
        (Some(Face), Some(Vertex)) => Ok(inputs),
        (Some(Vertex), Some(Face)) => Ok([inputs[1], inputs[0]]),
        (Some(Face), Some(Face)) => Err("both of its inputs hold a face recipe"),
        (Some(Face), _) | (_, Some(Face)) => {
            Err("its input other than the face holds no vertex recipe that the reader reads")
        }
        _ => Err("neither of its inputs holds a face recipe that the reader reads"),
    }
}

type RuleReading = (u32, Vec<ConstructionInput>, Option<String>);

fn plane_rule(source: &mut Source<'_>) -> Option<Result<RuleReading, &'static str>> {
    let (ref_type, inputs) = plane_rule_inputs(source)?;
    let [first, second] = match inputs {
        Ok(inputs) => inputs,
        Err(reason) => return Some(Err(reason)),
    };
    let inputs = if ref_type == MIDPLANE_REF_TYPE {
        vec![body::input(
            source.records([first, second], "the planes of the plane"),
            Some((Subject::Whole, Relation::Midway)),
        )]
    } else if ref_type == TANGENT_REF_TYPE {
        vec![
            body::input(
                source.records([first], "the face of the plane"),
                Some((Subject::Whole, Relation::Tangent)),
            ),
            ConstructionInput::coincident(source.records([second], "the point of the plane")),
        ]
    } else {
        [first, second]
            .into_iter()
            .map(|record| {
                ConstructionInput::coincident(source.records([record], "an edge of the plane"))
            })
            .collect()
    };
    let unchecked = if ref_type == MIDPLANE_REF_TYPE {
        "the faces that its inputs select in its input state do not prove those roles against its solved frame"
    } else {
        "it does not resolve the inputs to check those roles against its solved frame"
    };
    Some(Ok((
        ref_type,
        inputs,
        Some(format!("the plane states the roles of its inputs from placement refType {ref_type}, by the rule of the documented generation for every generation; {unchecked}")),
    )))
}

fn compact_angle_axis(
    source: &Source<'_>,
    record: u32,
) -> Option<cadmpeg_ir::design::selection::Picked> {
    use crate::design::decode::meta::OriginEntity;
    use cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput;
    let mut named = source
        .scope
        .work_plane_frame()?
        .input_selections
        .as_deref()?
        .iter()
        .filter(|selection| selection.record_index() == record);
    let selection = named.next().filter(|_| named.next().is_none())?;
    let target = match selection {
        DesignWorkPlaneInput::Entity(selection) => {
            if let Some(entity @ OriginEntity::Axis(_)) = source
                .read
                .origin_entity(source.scope, selection.primary_identity)
            {
                return Some(read::origin_pick(record, entity));
            }
            source.read.sketch_curve_record_target(
                source.scope,
                selection.primary_identity,
                source.feature,
            )?
        }
        DesignWorkPlaneInput::SketchCurve(curve) => source.read.sketch_curve_target(
            source.scope,
            curve.sketch_placement_record,
            curve.curve_identity,
            source.feature,
        )?,
        DesignWorkPlaneInput::Recipe(_) | DesignWorkPlaneInput::SketchProfile(_) => return None,
    };
    Some(read::named(target, record))
}

fn angle_with_one_selection(source: &mut Source<'_>) -> Option<Result<RuleReading, &'static str>> {
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    let members = source
        .scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let [owner, axis, lead] = members.as_slice() else {
        return None;
    };
    if placement.fields.ref_type.value != ANGLE_REF_TYPE
        || u64::from(*lead) != placement.record_index
    {
        return None;
    }
    Some((|| {
        let fields = &placement.fields;
        if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
        {
            return Err("its placement has no checked solved frame");
        }
        if fields.plane_references.count.value != 0
            || fields.names_edges()
            || source.scope.work_plane_reference().is_some()
        {
            return Err("its compact angle placement names unread references");
        }
        extra_offset_zero(source, placement)?;
        let [rotate] = fields.values.members.as_slice() else {
            return Err("its placement names no single RotateAngle owner");
        };
        if rotate.local_target() != Some(u64::from(*owner))
            || fields
                .extra_offset
                .as_ref()
                .is_some_and(|named| !named.is_null())
        {
            return Err(
                "its compact angle table does not name its angle owner or has an offset owner",
            );
        }
        let stream = design_stream(source)?;
        if !source
            .read
            .sole_type(&stream, *axis)
            .is_some_and(cadmpeg_f3d_native::records::feature::path_features::pipe::is_persistent)
        {
            return Err("its compact angle input is not one persistent entity selection");
        }
        let (angle, value) = source
            .owner(*owner, &ValueKind::Quantity(Quantity::ANGLE))
            .filter(|parameter| super::pattern::has_role(parameter, "RotateAngle"))
            .and_then(|parameter| Some((parameter.id.clone(), evaluated(parameter)?)))
            .ok_or("its placement value names no evaluated RotateAngle parameter of the plane")?;
        let named = compact_angle_axis(source, *axis);
        let line = named
            .as_ref()
            .and_then(|pick| source.read.sketch_line(&pick.target));
        let parent = line.and_then(|line| line_angle::parent(source, line, value));
        let unchecked = match (line.is_some(), parent.is_some()) {
            (_, true) => "the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, the sketch line taken as the axis, and no parent-plane selection; its solved frame agrees with the turn about that line, right-handed from its start to its end, from the normal +z without its part along the line, or +y for a line parallel to z; that normal and that sense of the turn are assumed (open item DR-12)",
            (true, false) => "the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, the sketch line taken as the axis, and no parent-plane selection; its solved frame is not the plane of that line at the RotateAngle value to the reference normal of the line, so the parent remains unread",
            (false, false) => "the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, taken as the axis, and no parent-plane selection, so the parent remains unread and the relation is not checked against the solved frame",
        };
        let axis = match named {
            Some(pick) => source.selection(vec![pick], "the axis of the plane"),
            None => source.records([*axis], "the axis of the plane"),
        };
        let parent = match parent {
            Some(witness) => {
                let mut pick = Picked::new(PickTarget::Native { within: None });
                pick.witness = Some(witness);
                source.mark(
                    "value.element.value.inputs.1.reference.value.picks.value.0.witness",
                    cadmpeg_ir::Exactness::Inferred,
                );
                source.selection(vec![pick], "the parent plane")
            }
            None => selections::unread(),
        };
        Ok((
            ANGLE_REF_TYPE,
            vec![
                ConstructionInput::coincident(axis),
                ConstructionInput {
                    value: Some(ScalarDimension::Angle(Dimension::Parameter(angle))),
                    ..body::input(parent, Some((Subject::Whole, Relation::Angle)))
                },
            ],
            Some(unchecked.to_owned()),
        ))
    })())
}

struct AngleInputs {
    inputs: [(u32, Option<crate::design::decode::meta::OriginEntity>); 2],
    angle: (cadmpeg_ir::design::ids::ParameterId, f64),
    ordinals: Option<(usize, usize, usize)>,
}

fn angle_rule_inputs(source: &Source<'_>) -> Option<Result<AngleInputs, &'static str>> {
    use crate::design::decode::meta::OriginEntity;

    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != ANGLE_REF_TYPE {
        return None;
    }
    Some((|| {
        if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
        {
            return Err("its placement has no checked solved frame");
        }
        let fields = &placement.fields;
        let [rotate] = fields.values.members.as_slice() else {
            return Err("its placement names no single RotateAngle owner");
        };
        if fields.plane_references.count.value != 0 || fields.names_edges() {
            return Err("its placement names references that the rule does not read");
        }
        if source.scope.work_plane_reference().is_some() {
            return Err("its frame names a reference record");
        }
        extra_offset_zero(source, placement)?;
        let members = source
            .scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<u32>>();
        let extras = source.held("ExtraOffset");
        let [owner, lead, first, second, extra] = members.as_slice() else {
            return Err("its reference table is not the RotateAngle owner, the placement, two inputs, and the ExtraOffset owner");
        };
        if u64::from(*lead) != placement.record_index
            || rotate.local_target() != Some(u64::from(*owner))
            || !extras
                .iter()
                .any(|parameter| source.is_owned_by(parameter, *extra))
        {
            return Err("its reference table is not the RotateAngle owner, the placement, two inputs, and the ExtraOffset owner");
        }
        if fields
            .extra_offset
            .as_ref()
            .filter(|named| !named.is_null())
            .is_some_and(|named| named.local_target() != Some(u64::from(*extra)))
        {
            return Err("its extraOffset names no ExtraOffset owner of its reference table");
        }
        let angle = source
            .owner(*owner, &ValueKind::Quantity(Quantity::ANGLE))
            .filter(|parameter| super::pattern::has_role(parameter, "RotateAngle"))
            .and_then(|parameter| Some((parameter.id.clone(), evaluated(parameter)?)))
            .ok_or("its placement value names no evaluated RotateAngle parameter of the plane")?;
        if first == second {
            return Err("its two inputs are one record");
        }
        let stream = design_stream(source)?;
        let selections = source
            .scope
            .work_plane_frame()
            .and_then(|frame| frame.input_selections.as_deref())
            .unwrap_or_default();
        let kind = |input: u32| {
            let design_type = source.read.sole_type(&stream, input)?;
            if cadmpeg_f3d_native::records::feature::path_features::pipe::is_recipe(design_type) {
                return Some(None);
            }
            let selection_type =
                cadmpeg_f3d_native::records::feature::path_features::pipe::is_persistent(
                    design_type,
                );
            let mut named = selections
                .iter()
                .filter(|selection| selection.record_index() == input);
            let selection = named
                .next()
                .filter(|_| named.next().is_none() && selection_type)?;
            let cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput::Entity(
                selection,
            ) = selection
            else {
                return None;
            };
            source
                .read
                .origin_entity(source.scope, selection.primary_identity)
                .map(Some)
        };
        let (Some(first_entity), Some(second_entity)) = (kind(*first), kind(*second)) else {
            return Err(
                "an input is neither a recipe selection nor an entity selection of one origin axis or plane",
            );
        };
        let (Some(first_entity), Some(second_entity)) = (first_entity, second_entity) else {
            return Ok(AngleInputs {
                inputs: [(*first, first_entity), (*second, second_entity)],
                angle,
                ordinals: None,
            });
        };
        let ((OriginEntity::Axis(axis), OriginEntity::Plane(plane))
        | (OriginEntity::Plane(plane), OriginEntity::Axis(axis))) = (first_entity, second_entity)
        else {
            return Err("its inputs are not one origin axis and one origin plane");
        };
        let Some(normal) = 2_usize.checked_sub(plane) else {
            return Err("its origin plane is not the XY, XZ, or YZ plane");
        };
        if normal == axis {
            return Err("its origin axis does not lie in its origin plane");
        }
        Ok(AngleInputs {
            inputs: [(*first, Some(first_entity)), (*second, Some(second_entity))],
            angle,
            ordinals: Some((axis, plane, normal)),
        })
    })())
}

/// Origin axis and origin plane pairs, as ordinals of the X, Y, and Z axes
/// and of the XY, XZ, and YZ planes, whose turn `f3d.md` §3.1 states: X with
/// XY, Y with XY, Y with YZ, and Z with XZ.
const TURNED_PAIRS: [(usize, usize); 4] = [(0, 0), (1, 0), (1, 2), (2, 1)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// The frame holds the design origin, and its normal is the origin
    /// plane's normal turned by the signed value about the axis, by the
    /// right-hand rule.
    Signed,
    Unsigned,
    Contradicted,
}

fn frame_turn(source: &Source<'_>, axis: usize, normal: usize, angle: f64) -> Turn {
    use cadmpeg_ir::math::portable::Portable;
    use std::f64::consts::PI;
    let unit = |ordinal: usize| {
        let mut components = [0.0; 3];
        components[ordinal] = 1.0;
        Vector3::new(components[0], components[1], components[2])
    };
    let tolerances = source.read.tolerances;
    let Some(frame) = work_plane(source.scope, &tolerances) else {
        return Turn::Contradicted;
    };
    let (turn, canonical) = (unit(axis), unit(normal));
    let normal = Vector3::from(frame.normal);
    let origin = frame.origin.get();
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let holds_axis = normal.dot(turn).abs() <= angular.portable_sin()
        && Vector3::new(origin.x, origin.y, origin.z).dot(normal).abs() <= linear;
    let expected = f64::rem_euclid(angle.abs(), PI);
    let between = normal
        .cross(canonical)
        .norm()
        .portable_atan2(normal.dot(canonical));
    if !holds_axis
        || (expected - between)
            .abs()
            .min((PI - expected - between).abs())
            > angular
    {
        return Turn::Contradicted;
    }
    if line_angle::is_turned(normal, canonical, turn, angle, angular.portable_sin()) {
        Turn::Signed
    } else {
        Turn::Unsigned
    }
}

fn angle_rule(source: &mut Source<'_>) -> Option<Result<RuleReading, &'static str>> {
    use crate::design::decode::meta::OriginEntity;
    let AngleInputs {
        inputs,
        angle: (angle, value),
        ordinals,
    } = match angle_rule_inputs(source)? {
        Ok(read) => read,
        Err(reason) => return Some(Err(reason)),
    };
    let unchecked = match ordinals.map(|(axis, plane, normal)| {
        (
            TURNED_PAIRS.contains(&(axis, plane)),
            frame_turn(source, axis, normal, value),
        )
    }) {
        None => Some("the plane states the roles of its inputs from placement refType 3, by the rule of the documented generation for every generation, taking the role of a recipe-selection input from the origin entity of its other input, or, with two recipe-selection inputs, its first input as the linear input; it does not resolve its recipe-selection inputs to check those roles against its solved frame".to_owned()),
        Some((_, Turn::Contradicted)) => Some("the plane states the roles of its inputs from placement refType 3, by the rule of the documented generation for every generation, but its solved frame does not hold its origin axis at the RotateAngle value or its supplement to its origin plane".to_owned()),
        Some((true, Turn::Signed)) => None,
        Some((true, Turn::Unsigned)) => Some("the plane states the roles of its inputs from placement refType 3, by the rule of the documented generation for every generation; its solved frame holds its origin axis and meets its origin plane at the RotateAngle value or its supplement, but its normal is not the turn of the origin plane's normal by the signed value that f3d.md §3.1 states".to_owned()),
        Some((false, _)) => Some("the plane states the roles of its inputs from placement refType 3, by the rule of the documented generation for every generation; its solved frame holds its origin axis and meets its origin plane at the RotateAngle value or its supplement, and the sign of the turn for its origin axis and plane is open (DR-12)".to_owned()),
    };
    let entities = [inputs[0].1, inputs[1].1];
    let inputs = inputs
        .into_iter()
        .enumerate()
        .map(|(position, (record, entity))| {
            let reference = match entity {
                Some(entity) => {
                    let pick = read::origin_pick(record, entity);
                    source.selection(vec![pick], "an input of the plane")
                }
                None => source.records([record], "an input of the plane"),
            };
            let other = if position == 0 {
                entities[1]
            } else {
                entities[0]
            };
            let linear = match (entity, other) {
                (Some(entity), _) => matches!(entity, OriginEntity::Axis(_)),
                (None, Some(other)) => matches!(other, OriginEntity::Plane(_)),
                (None, None) => position == 0,
            };
            if linear {
                ConstructionInput::coincident(reference)
            } else {
                ConstructionInput {
                    value: Some(ScalarDimension::Angle(Dimension::Parameter(angle.clone()))),
                    ..body::input(reference, Some((Subject::Whole, Relation::Angle)))
                }
            }
        })
        .collect();
    Some(Ok((ANGLE_REF_TYPE, inputs, unchecked)))
}

const PATH_REF_TYPE: u32 = 13;

enum PathInput {
    Recipe(u32),
    SketchCurve {
        record: u32,
        target: cadmpeg_ir::design::selection::PickTarget,
    },
}

fn path_rule_inputs(
    source: &Source<'_>,
) -> Option<Result<(Vec<PathInput>, cadmpeg_ir::design::ids::ParameterId), &'static str>> {
    use cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneInput;
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != PATH_REF_TYPE {
        return None;
    }
    Some((|| {
        const TABLE: &str = "its reference table is not the PathDistance owner, the placement, one input, and the ExtraOffset owner";
        if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
        {
            return Err("its placement has no checked solved frame");
        }
        let fields = &placement.fields;
        let [distance] = fields.values.members.as_slice() else {
            return Err("its placement names no single PathDistance owner");
        };
        if fields.plane_references.count.value != 0
            || fields.names_edges()
            || [&fields.origin, &fields.x_axis, &fields.z_axis]
                .into_iter()
                .any(|reference| !reference.is_null())
        {
            return Err("its placement names references that the rule does not read");
        }
        if source.scope.work_plane_reference().is_some() {
            return Err("its frame names a reference record");
        }
        extra_offset_zero(source, placement)?;
        let members = source
            .scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<u32>>();
        let (owner, path_records, has_extra) = match members.as_slice() {
            [owner, lead, path, extra]
                if u64::from(*lead) == placement.record_index
                    && distance.local_target() == Some(u64::from(*owner))
                    && source
                        .held("ExtraOffset")
                        .iter()
                        .any(|parameter| source.is_owned_by(parameter, *extra)) =>
            {
                if fields
                    .extra_offset
                    .as_ref()
                    .filter(|named| !named.is_null())
                    .is_some_and(|named| named.local_target() != Some(u64::from(*extra)))
                {
                    return Err(
                        "its extraOffset names no ExtraOffset owner of its reference table",
                    );
                }
                (*owner, std::slice::from_ref(path), true)
            }
            [owner, lead, path]
                if u64::from(*lead) == placement.record_index
                    && distance.local_target() == Some(u64::from(*owner))
                    && source.held("ExtraOffset").is_empty()
                    && fields.extra_offset.as_ref().is_none_or(
                        cadmpeg_f3d_native::records::placement_construction::PlacementReference::is_null,
                    ) =>
            {
                (*owner, std::slice::from_ref(path), false)
            }
            _ => return Err(TABLE),
        };
        let distance = source
            .owner(owner, &ValueKind::Quantity(Quantity::REAL))
            .filter(|parameter| {
                super::pattern::has_role(parameter, "PathDistance")
                    && evaluated(parameter).is_some_and(|value| (0.0..=1.0).contains(&value))
            })
            .map(|parameter| parameter.id.clone())
            .ok_or("its placement value names no dimensionless PathDistance parameter of the plane with an evaluated value from 0 to 1")?;
        let stream = design_stream(source)?;
        let recorded = source
            .scope
            .work_plane_frame()
            .and_then(|frame| frame.input_selections.as_deref())
            .unwrap_or_default();
        let mut seen = std::collections::BTreeSet::new();
        let mut resolved_paths = Vec::with_capacity(path_records.len());
        for &path in path_records {
            if !seen.insert(path) {
                return Err(TABLE);
            }
            let Some(design_type) = source.read.sole_type(&stream, path) else {
                return Err("its input is not a recipe selection with one registered type");
            };
            if cadmpeg_f3d_native::records::feature::path_features::pipe::is_recipe(design_type) {
                resolved_paths.push(PathInput::Recipe(path));
                continue;
            }
            if !has_extra
                && cadmpeg_f3d_native::records::feature::path_features::pipe::is_persistent(
                    design_type,
                )
            {
                let mut named = recorded.iter().filter(|entry| entry.record_index() == path);
                let Some(DesignWorkPlaneInput::SketchCurve(curve)) = named.next() else {
                    return Err("its input is not a recipe selection with one registered type");
                };
                if named.next().is_some() {
                    return Err("its input is not a recipe selection with one registered type");
                }
                let Some(target) = source.read.sketch_curve_target(
                    source.scope,
                    curve.sketch_placement_record,
                    curve.curve_identity,
                    source.feature,
                ) else {
                    return Err("its input is not a recipe selection with one registered type");
                };
                resolved_paths.push(PathInput::SketchCurve {
                    record: path,
                    target,
                });
                continue;
            }
            return Err("its input is not a recipe selection with one registered type");
        }
        Ok((resolved_paths, distance))
    })())
}

fn path_rule(source: &mut Source<'_>) -> Option<Result<RuleReading, &'static str>> {
    let (paths, distance) = match path_rule_inputs(source)? {
        Ok(inputs) => inputs,
        Err(reason) => return Some(Err(reason)),
    };
    let path_selection = |source: &mut Source<'_>| {
        let picks: Vec<_> = paths
            .iter()
            .map(|input| match input {
                PathInput::Recipe(record) => read::named(
                    cadmpeg_ir::design::selection::PickTarget::Native { within: None },
                    *record,
                ),
                PathInput::SketchCurve { record, target } => read::named(target.clone(), *record),
            })
            .collect();
        source.selection(picks, "the path of the plane")
    };
    let inputs = vec![
        ConstructionInput {
            value: Some(ScalarDimension::Ratio(Dimension::Parameter(distance))),
            ..body::input(
                path_selection(source),
                Some((Subject::Whole, Relation::AtParameter)),
            )
        },
        body::input(
            path_selection(source),
            Some((Subject::Whole, Relation::Perpendicular)),
        ),
    ];
    Some(Ok((
        PATH_REF_TYPE,
        inputs,
        Some("the plane states the roles of its input from placement refType 13 for every path: it takes the PathDistance value as a fraction of the arc length of the path from its start and the plane as normal to the path at that point, along the path direction, which DR-1259 keeps open for a path other than one line edge or one sketch arc and which the stored frame on a closed circle edge contradicts; it does not resolve the path to check those roles against its solved frame".to_owned()),
    )))
}

fn unread_rule(source: &Source<'_>) -> String {
    crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )
    .map(|placement| {
        format!(
            "; no rule reads its placement refType {}",
            placement.fields.ref_type.value
        )
    })
    .unwrap_or_default()
}

fn lacks_edge_list(source: &Source<'_>) -> bool {
    crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )
    .is_some_and(|placement| placement.fields.edge_references.is_none())
}

pub(super) fn plane(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let scope = source.scope;
    let resolved = component_plane(scope, &source.read.tolerances);
    if resolved.is_none() {
        scope.work_plane_construction()?;
        source.unstated("the stored frame of the plane");
    }
    let inputs = match scope.work_plane_construction() {
        Some(construction) => construction
            .inputs()
            .iter()
            .map(|vertex| ConstructionInput::coincident(read::record(vertex.record_index())))
            .collect(),
        None => {
            let rule = match plane_rule(source) {
                Some(rule) => Some(rule),
                None => angle_with_one_selection(source)
                    .or_else(|| one_selection::rule(source))
                    .or_else(|| angle_rule(source))
                    .or_else(|| path_rule(source)),
            };
            let reading = match rule {
                Some(Ok((_, inputs, unchecked))) => {
                    if lacks_edge_list(source) {
                        source.assume(
                            F3dLossCode::WorkPlaneEdgeListAssumed,
                            "the placement of the plane stores no edge-reference list, which is taken as naming no edge (DR-12)",
                        );
                    }
                    Ok((
                        unchecked.map(|note| (F3dLossCode::WorkPlaneInputRolesUnchecked, note)),
                        inputs,
                    ))
                }
                Some(Err(reason)) => Err(format!("; its inputs are not stated because {reason}")),
                None => match plane_offset(source) {
                    Some(Ok(distance)) => {
                        let known = offset_value(source, &distance)
                            .and_then(|value| offset_known_parent(source, value));
                        if let Some(pick) = known {
                            let parent = source.selection(vec![pick], "the parent plane");
                            Ok((
                                None,
                                vec![ConstructionInput {
                                    value: Some(distance),
                                    ..body::input(parent, Some((Subject::Whole, Relation::Offset)))
                                }],
                            ))
                        } else {
                            let parent = offset_parent(source, &distance);
                            let note = if parent.is_some() {
                                (F3dLossCode::WorkPlaneOffsetParentInferred,
                             "the plane states its offset from its parent plane and leaves that parent unread; the parent is taken as the plane parallel to the solved plane at the evaluated AlongDistance against its normal, which assumes the documented offset relation, the parent origin plus the distance along the parent normal: for a planar-face parent a positive offset points along the face's outward normal, and for a sketch-profile parent along the normal of the profile's sketch plane, which DR-1004 keeps open".to_owned())
                            } else {
                                (F3dLossCode::WorkPlaneOffsetParentUnread,
                        "the plane states its offset from its parent plane and leaves that parent unread; it takes the documented offset relation, the parent origin plus the distance along the parent normal, for every generation and parent: for a planar-face parent it assumes that a positive offset points along the face's outward normal, and for a sketch-profile parent along the normal of the profile's sketch plane, which DR-1004 keeps open".to_owned())
                            };
                            Ok((
                                Some(note),
                                vec![ConstructionInput {
                                    value: Some(distance),
                                    ..body::input(
                                        parent.unwrap_or_else(selections::unread),
                                        Some((Subject::Whole, Relation::Offset)),
                                    )
                                }],
                            ))
                        }
                    }
                    Some(Err(reason)) => {
                        Err(format!("; its offset is not stated because {reason}"))
                    }
                    None => Err(unread_rule(source)),
                },
            };
            match reading {
                Ok((note, inputs)) => {
                    if let Some((code, note)) = note {
                        source.assume(code, note);
                    }
                    inputs
                }
                Err(reason) => {
                    let reference = match scope.work_plane_reference() {
                        Some(record) => source.records([record], "the reference of the plane"),
                        None => selections::unread(),
                    };
                    source.assume(
                        F3dLossCode::WorkPlaneConstructionUnread,
                        format_args!(
                            "the plane states its solved frame and no relation of its construction{reason}"
                        ),
                    );
                    vec![body::input(reference, None)]
                }
            }
        }
    };
    Some(datum(
        DatumElement::Plane(Construction::new(inputs, resolved)),
        NativeOptions::new(),
    ))
}

pub(super) fn axis(
    ctx: &DecodeContext<'_>,
    source: &mut Source<'_>,
) -> Result<Option<FeatureOperation>, CodecError> {
    let mut axis = axis::read(ctx, source.scope, &mut source.assumed)?;
    if axis.line.is_none() && axis.inputs.is_empty() {
        return Ok(None);
    }
    source.assume_frames(
        axis::frames(source.scope),
        "the line of the axis or a point of its inputs",
    );
    for input in &mut axis.inputs {
        name_input(input, source, |held| sketch_point(held, source));
    }
    if name_sketch_normal(&mut axis, source) {
        let assumed = F3dLossCode::FeatureWorkAxisNormalAtPointRolesAssumed.kind();
        source.assumed.retain(|loss| loss.code != assumed);
    }
    Ok(Some(datum(
        DatumElement::Axis(Construction::new(axis.inputs, axis.line)),
        axis.native_options,
    )))
}

/// Name the Sketch whose plane the first input of an axis selects, where the
/// stored line runs along the normal of the Sketch and through the point that
/// the second input selects. Whether it names one.
fn name_sketch_normal(axis: &mut axis::Axis, source: &Source<'_>) -> bool {
    let (Some(line), [plane, point]) = (axis.line.as_ref(), axis.inputs.as_mut_slice()) else {
        return false;
    };
    let point = &*point;
    plane.role.is_some()
        && name_input(plane, source, |held| {
            sketch_normal(held.sketch_scope_record_index?, line, point, source)
        })
}

fn sketch_normal(
    record: u32,
    line: &AxisValue,
    point: &ConstructionInput,
    source: &Source<'_>,
) -> Option<PickTarget> {
    use cadmpeg_ir::design::selection::PrincipalEntity;
    use cadmpeg_ir::math::portable::Portable;

    let Some(InputReference::Picks(selection)) = &point.reference else {
        return None;
    };
    let point = source.read.point_position(selection)?.get();
    let owner = &source.read.scope(source.scope, record)?.product_owner;
    let (sketch, feature, frame) = source.read.sketch_for_scope(source.scope, record)?;
    if *owner != source.scope.product_owner
        || !source.read.precedes_if_ordered(&feature, source.feature)
    {
        return None;
    }
    let tolerances = source.read.tolerances;
    let (normal, direction) = (Vector3::from(frame.z_axis), Vector3::from(line.direction));
    let origin = line.origin.get();
    let beside = cadmpeg_ir::design::sketch_measure::Straight::new(
        Vector3::new(origin.x, origin.y, origin.z),
        direction,
    )
    .distance(Vector3::new(point.x, point.y, point.z));
    (direction.dot(normal) > 0.0
        && direction.cross(normal).norm() <= tolerances.angular.get().portable_sin()
        && beside <= tolerances.linear.get())
    .then_some(PickTarget::SketchFrame {
        sketch,
        entity: PrincipalEntity::XyPlane,
    })
}

/// Give the one pick of `input` the target that `target` reads from the
/// selection of its record. Whether it reads one.
fn name_input(
    input: &mut ConstructionInput,
    source: &Source<'_>,
    target: impl FnOnce(&DesignDatumInput) -> Option<PickTarget>,
) -> bool {
    let Some(InputReference::Picks(selection)) = &mut input.reference else {
        return false;
    };
    let Picks::Named(members) = &mut selection.picks else {
        return false;
    };
    let [pick] = members.as_slice() else {
        return false;
    };
    let Some(NativeNameValue::Integers(record)) = pick.native.as_ref().map(|name| &name.value)
    else {
        return false;
    };
    let target = source
        .scope
        .datum_inputs
        .iter()
        .find(|held| record.as_slice() == [i64::from(held.record_index)])
        .and_then(target);
    let Some(target) = target else {
        return false;
    };
    let named = Picked {
        target,
        ..pick.clone()
    };
    let Ok(named) = Members::new(vec![named]) else {
        return false;
    };
    *members = named;
    true
}

pub(super) fn point(
    stored: &DesignWorkPointConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointRuleForm as Form;
    let position = position(stored)?;
    let relation = match stored.rule.form() {
        Form::CircleCenter { .. } => Some(Relation::Center),
        Form::DistanceOnEdge { .. } => Some(Relation::AtParameter),
        Form::TwoEdgeIntersection { .. }
        | Form::ThreePlaneIntersection { .. }
        | Form::Vertex { .. }
        | Form::EdgePlaneIntersection { .. } => Some(Relation::Coincident),
        Form::Native {
            reference_type: 1,
            inputs,
        } if matches!(
            inputs.as_slice(),
            [input] if matches!(
                input.carrier(),
                Some(DesignWorkPointInputCarrier::VertexRecipe { .. })
            )
        ) =>
        {
            Some(Relation::Coincident)
        }
        Form::Native {
            reference_type: CENTER_OF_FACE,
            inputs,
        } if matches!(inputs.as_slice(), [input] if selects_entity(input, source)) => {
            Some(Relation::Center)
        }
        Form::Native { reference_type, .. } => {
            source.unstated(format!(
                "the rule {reference_type} that constructs the point"
            ));
            None
        }
    };
    let distance = matches!(relation, Some(Relation::AtParameter))
        .then(|| source.role("PathDistance", &ValueKind::Quantity(Quantity::REAL)))
        .flatten()
        .map(|parameter| ScalarDimension::Ratio(Dimension::Parameter(parameter.id.clone())));
    if matches!(relation, Some(Relation::AtParameter)) && distance.is_none() {
        source.unstated("the place of the point on its edge");
    }
    let inputs = stored
        .rule
        .inputs()
        .iter()
        .map(|reference| ConstructionInput {
            value: distance.clone(),
            ..body::input(
                point_reference(reference, position, source),
                relation.clone().map(|relation| (Subject::Whole, relation)),
            )
        })
        .collect::<Vec<_>>();
    let inputs = if inputs.is_empty() {
        vec![body::input(selections::unread(), None)]
    } else {
        inputs
    };
    Some(datum(
        DatumElement::Points(vec![Construction::new(inputs, Some(position))]),
        NativeOptions::new(),
    ))
}

/// Whether the recipe of `input` names one B-rep entity that agrees with the
/// stored geometry of the datum.
fn selects_entity(input: &DesignWorkPointInput, source: &Source<'_>) -> bool {
    source
        .scope
        .datum_inputs
        .iter()
        .any(|held| held.record_index == input.record_index() && held.entity.is_some())
}

fn point_reference(
    reference: &DesignWorkPointInput,
    position: cadmpeg_ir::scalar::FinitePoint3,
    source: &mut Source<'_>,
) -> OrderedSelection {
    let record = reference.record_index();
    let pick = match reference.carrier() {
        Some(DesignWorkPointInputCarrier::WorkPlane { selection }) => source
            .read
            .scope(source.scope, selection.work_plane_scope_record_index)
            .and_then(|plane| source.read.datum(plane)),
        Some(DesignWorkPointInputCarrier::OriginPlane { selection }) => source
            .read
            .origin_entity(source.scope, selection.primary_identity)
            .and_then(|entity| match entity {
                crate::design::decode::meta::OriginEntity::Plane(plane)
                    if u8::try_from(plane).ok() == Some(selection.plane) =>
                {
                    let normal_axis = 2_usize.checked_sub(plane)?;
                    let point = position.get();
                    let coords = [point.x, point.y, point.z];
                    (coords[normal_axis].abs() <= source.read.tolerances.linear.get())
                        .then(|| read::origin_pick(record, entity))
                }
                _ => None,
            }),
        Some(DesignWorkPointInputCarrier::SketchPoint { selection }) => source
            .read
            .sketch_entity(&selection.point_native_id)
            .map(|target| read::named(target, record)),
        Some(
            DesignWorkPointInputCarrier::EdgeRecipe { .. }
            | DesignWorkPointInputCarrier::VertexRecipe { .. },
        )
        | None => None,
    };
    let pick = pick.unwrap_or_else(|| source.read.pick(source.scope, record));
    source.selection(vec![pick], "a reference of the point")
}
