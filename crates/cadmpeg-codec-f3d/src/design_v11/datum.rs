// SPDX-License-Identifier: Apache-2.0
//! Coordinate frames and the source construction data that defines them.

use crate::design::decode::placement_construction::work_planes::{
    ANGLE_REF_TYPE, TANGENT_REF_TYPE,
};
use cadmpeg_ir::design::construction::Construction;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    ConstructionInput, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;

use super::body::{self, Source};
use super::{read, selections};
use crate::design::datum::{axis, position, Frame};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignJointOriginTransform, DesignParameterScope};
use crate::records::feature::work_geometry::joint_origin::DirectJointOriginCarrier;
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
};

#[cfg(test)]
mod tests;

fn datum(element: DatumElement, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options,
        source_settings: BTreeMap::default(),
    }))
}

/// The frame of a work plane in model space.
pub(super) fn work_plane(scope: &DesignParameterScope) -> Option<PlaneValue> {
    Frame::from(scope.work_plane_transform()?).plane()
}

/// A joint origin: its solved frame and the record that constructs it, whose
/// part in the construction is unread.
pub(super) fn joint_origin(
    stored: Option<&DesignJointOriginTransform>,
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    let Source { feature, scope, .. } = source;
    let Some((stored, resolved)) = stored.and_then(|stored| {
        let frame = Frame::from(stored.joint_origin_transform).coordinate_system()?;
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
    let reference = stored.reference.as_ref().and_then(|reference| {
        let pick = source.read.pick(scope, reference.joint_origin_reference);
        selections::selection(vec![pick]).ok()
    });
    losses.push(F3dLossCode::CoordinateSystemConstructionNative.note(format!(
        "feature {feature} transfers its solved coordinate frame; construction references and parameter expressions retain their source meanings"
    )));
    if let Some(inputs) = assumed_coordinate_system_inputs(stored, scope) {
        losses.push(F3dLossCode::CoordinateSystemInputCountAssumed.note(format!(
            "feature {feature} reads the frame of a carrier with {inputs} inputs by the layout of the carriers with one and two inputs"
        )));
    }
    let input = body::input(reference.unwrap_or_else(selections::unread), None);
    Some(datum(
        DatumElement::Frame(Construction::new(vec![input], Some(resolved))),
        native_options,
    ))
}

/// The input count of the carrier of a `CoordinateSystem` scope, where its
/// layout is taken from the forms with one and two inputs.
fn assumed_coordinate_system_inputs(
    stored: &DesignJointOriginTransform,
    scope: &DesignParameterScope,
) -> Option<u32> {
    let length = usize::try_from(stored.carrier.as_ref()?.frame_length).ok()?;
    DirectJointOriginCarrier::for_scope(scope, length)
        .into_iter()
        .find_map(|carrier| carrier.assumed_inputs())
}

/// Placement `refType` of a plane offset from its parent plane.
const OFFSET_REF_TYPE: u32 = 2;

/// The offset of a work plane whose placement has `refType` 2 from its parent
/// plane: the evaluated `AlongDistance` parameter that the placement's one
/// value names, where the placement is in its checked solved form, every
/// `ExtraOffset` parameter of the plane is an evaluated zero, and the
/// placement's `extraOffset` is absent, null, or names one of them. `None` for
/// a plane with another `refType` or no unique placement; otherwise why the
/// offset is not stated, where it is not.
fn plane_offset(source: &Source<'_>) -> Option<Result<ScalarDimension, &'static str>> {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != OFFSET_REF_TYPE {
        return None;
    }
    let owned = |reference: &crate::records::placement_construction::PlacementReference,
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

fn offset_parent_witness(
    plane: &PlaneValue,
    distance: f64,
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    use cadmpeg_ir::math::Vector3;
    let normal = Vector3::from(plane.normal);
    let origin = plane.origin.get().translated(normal, -distance);
    let surface = PlaneSurface::try_new(origin, normal, Vector3::from(plane.x_axis)).ok()?;
    Some(cadmpeg_ir::design::selection::Witness {
        surface: Some(InlineSurface::Plane(surface)),
        ..Default::default()
    })
}

/// The `5662F619` recipe-selection record that an offset work plane's
/// reference table names as its parent, when the plane holds a unique
/// `refType` 2 placement in its checked solved form with a single
/// `AlongDistance` value and a reference table of `[owner, path, lead]` (or
/// `[owner, lead, path]`) without `ExtraOffset`, or `[owner, path, lead, extra]`
/// with an `ExtraOffset` owner.
fn offset_recipe_parent_record(source: &Source<'_>) -> Option<u32> {
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    if placement.fields.ref_type.value != OFFSET_REF_TYPE
        || crate::design::decode::placement_construction::checked_solved_frame(placement).is_none()
    {
        return None;
    }
    let [along] = placement.fields.values.members.as_slice() else {
        return None;
    };
    let members = source
        .scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<u32>>();
    let stream = design_stream(source).ok()?;
    let is_recipe = |record: u32| {
        sole_type(source, &stream, record)
            .is_some_and(crate::records::feature::path_features::pipe::is_recipe)
    };
    let (owner, path, lead) = match members.as_slice() {
        [owner, path, lead, extra] => {
            if !source
                .held("ExtraOffset")
                .iter()
                .any(|parameter| source.is_owned_by(parameter, *extra))
                || placement
                    .fields
                    .extra_offset
                    .as_ref()
                    .filter(|named| !named.is_null())
                    .is_some_and(|named| named.local_target() != Some(u64::from(*extra)))
            {
                return None;
            }
            (*owner, *path, *lead)
        }
        [owner, second, third] => {
            if !source.held("ExtraOffset").is_empty()
                || placement
                    .fields
                    .extra_offset
                    .as_ref()
                    .is_some_and(|named| !named.is_null())
            {
                return None;
            }
            if is_recipe(*second) && u64::from(*third) == placement.record_index {
                (*owner, *second, *third)
            } else if is_recipe(*third) && u64::from(*second) == placement.record_index {
                (*owner, *third, *second)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    (along.local_target() == Some(u64::from(owner))
        && u64::from(lead) == placement.record_index
        && is_recipe(path))
    .then_some(path)
}

fn offset_parent(source: &mut Source<'_>, distance: &ScalarDimension) -> Option<OrderedSelection> {
    use cadmpeg_ir::design::selection::PickTarget;
    let ScalarDimension::Length(Dimension::Parameter(id)) = distance else {
        return None;
    };
    let value = source
        .held("AlongDistance")
        .into_iter()
        .find(|parameter| parameter.id == *id)
        .and_then(evaluated)?;
    let witness = offset_parent_witness(&work_plane(source.scope)?, value)?;
    let mut pick = match offset_recipe_parent_record(source) {
        Some(record) => read::named(PickTarget::Native { within: None }, record),
        None => selections::picked(PickTarget::Native { within: None }),
    };
    pick.witness = Some(witness);
    source.mark(
        "value.element.value.inputs.0.reference.value.picks.value.0.witness",
        cadmpeg_ir::Exactness::Inferred,
    );
    Some(source.selection(vec![pick], "the parent plane"))
}

/// The evaluated value of the `AlongDistance` parameter that `distance` names.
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

/// The origin plane, earlier work plane, or planar sketch frame that the
/// placement path of an offset work plane names: the plane's ordered reference
/// table is its `AlongDistance` owner, the placement path, and the placement
/// (or, without an `ExtraOffset` owner, the owner, the placement, and the
/// path), optionally followed by an `ExtraOffset` owner that a non-null
/// placement `extraOffset` names (when absent, the plane holds no `ExtraOffset`
/// parameter and its placement `extraOffset` is absent or null); its one bound
/// input selection is that path, either a persistent entity selection whose
/// primary identity names an origin plane or an earlier work plane, or a
/// `4BD53E5A` v0 sketch-profile selection whose owning planar sketch precedes
/// the plane; and the solved frame of the work plane has that parent plane's
/// normal, in direction within the angular tolerance, and its origin at
/// `distance` along that normal from the parent's origin within the linear
/// tolerance (for a sketch-profile parent, within linear tolerance along the
/// normal). `None` otherwise.
fn offset_known_parent(
    source: &Source<'_>,
    distance: f64,
) -> Option<cadmpeg_ir::design::selection::Picked> {
    use crate::design::decode::meta::OriginEntity;
    use crate::records::feature::scope::DesignWorkPlaneInput;
    use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
    use cadmpeg_ir::math::portable::Portable;
    use cadmpeg_ir::math::{Point3, Vector3};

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
    let placement = crate::design::decode::placement_construction::work_planes::unique_placement(
        source.scope,
        source.read.index.placements,
    )?;
    let [along] = placement.fields.values.members.as_slice() else {
        return None;
    };
    let members = source
        .scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<u32>>();
    let (owner, path, lead) = match members.as_slice() {
        [owner, path, lead, extra] => {
            if !source
                .held("ExtraOffset")
                .iter()
                .any(|parameter| source.is_owned_by(parameter, *extra))
                || placement
                    .fields
                    .extra_offset
                    .as_ref()
                    .filter(|named| !named.is_null())
                    .is_some_and(|named| named.local_target() != Some(u64::from(*extra)))
            {
                return None;
            }
            (*owner, *path, *lead)
        }
        [owner, second, third] => {
            if !source.held("ExtraOffset").is_empty()
                || placement
                    .fields
                    .extra_offset
                    .as_ref()
                    .is_some_and(|named| !named.is_null())
            {
                return None;
            }
            if *second == record && u64::from(*third) == placement.record_index {
                (*owner, *second, *third)
            } else if *third == record && u64::from(*second) == placement.record_index {
                (*owner, *third, *second)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let stream = design_stream(source).ok()?;
    if path != record
        || along.local_target() != Some(u64::from(owner))
        || u64::from(lead) != placement.record_index
    {
        return None;
    }
    let frame = work_plane(source.scope)?;
    let origin = frame.origin.get();
    let tolerances = source.read.tolerances;
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let frame_normal = Vector3::from(frame.normal);
    match input_selection {
        DesignWorkPlaneInput::Entity(selection) => {
            if !sole_type(source, &stream, record)
                .is_some_and(crate::records::feature::path_features::pipe::is_persistent)
            {
                return None;
            }
            let (parent_origin, parent_normal, pick) =
                if let Some(entity @ OriginEntity::Plane(plane)) = source
                    .read
                    .origin_entity(source.scope, selection.primary_identity)
                    .or_else(|| {
                        source
                            .read
                            .root_origin_entity(source.scope, selection.primary_identity)
                    })
                {
                    // The XY, XZ, and YZ planes have the Z, Y, and X axes as normals.
                    let mut normal = [0.0; 3];
                    *normal.get_mut(2_usize.checked_sub(plane)?)? = 1.0;
                    (
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(normal[0], normal[1], normal[2]),
                        read::origin_pick(record, entity),
                    )
                } else {
                    let parent_scope = source
                        .read
                        .work_plane_for_identity(source.scope, selection.primary_identity)
                        .filter(|parent| parent.record_index != source.scope.record_index)?;
                    let parent_id = crate::record_ids::neutral_feature_id(parent_scope);
                    if source
                        .read
                        .order
                        .as_ref()
                        .is_some_and(|order| !order.precedes(&parent_id, source.feature))
                    {
                        return None;
                    }
                    let parent_frame = work_plane(parent_scope)?;
                    let pick = source.read.datum(parent_scope)?;
                    (
                        parent_frame.origin.get(),
                        Vector3::from(parent_frame.normal),
                        pick,
                    )
                };
            let delta = Vector3::new(
                origin.x - parent_origin.x,
                origin.y - parent_origin.y,
                origin.z - parent_origin.z,
            ) - parent_normal.scale(distance);
            (frame_normal.dot(parent_normal) > 0.0
                && frame_normal.cross(parent_normal).norm() <= angular.portable_sin()
                && delta.norm() <= linear)
                .then_some(pick)
        }
        DesignWorkPlaneInput::SketchProfile(profile) => {
            if !sole_type(source, &stream, record).is_some_and(|design_type| {
                design_type.version == 0
                    && design_type.type_guid.as_str().eq_ignore_ascii_case(
                        crate::design::decode::operands::work_constructions::SKETCH_PROFILE_TYPE_GUID,
                    )
            }) {
                return None;
            }
            let (sketch, sketch_feature, sketch_frame) = source
                .read
                .sketch_for_scope(source.scope, profile.sketch_record_index)?;
            if source
                .read
                .order
                .as_ref()
                .is_some_and(|order| !order.precedes(&sketch_feature, source.feature))
            {
                return None;
            }
            let parent_origin = sketch_frame.origin.get();
            let parent_normal = Vector3::from(sketch_frame.z_axis);
            let delta = Vector3::new(
                origin.x - parent_origin.x,
                origin.y - parent_origin.y,
                origin.z - parent_origin.z,
            ) - parent_normal.scale(distance);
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

/// The evaluated number of `parameter`.
fn evaluated(parameter: &cadmpeg_ir::design::parameter::DesignParameter) -> Option<f64> {
    match parameter.value {
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

/// Whether every `ExtraOffset` parameter of the plane, of any kind, is an
/// evaluated zero and the placement's `extraOffset` is absent, null, or names
/// the owner of the plane's `ExtraOffset` length parameter; otherwise why not.
fn extra_offset_zero(
    source: &Source<'_>,
    placement: &crate::records::placement_construction::DesignPlacementConstruction,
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

/// The Design stream of the work plane, as its type table names it.
fn design_stream(source: &Source<'_>) -> Result<String, &'static str> {
    crate::ids::native_stream(&source.scope.id)
        .and_then(|stream| stream.strip_prefix("f3d:"))
        .and_then(crate::ids::decode_identity_key_component)
        .ok_or("its stream is not a Design stream")
}

/// The one type registration of `record` in `stream`, where the stream's type
/// table lists it under exactly one type.
fn sole_type<'a>(
    source: &Source<'a>,
    stream: &str,
    record: u32,
) -> Option<&'a crate::records::entity_header::SegmentTypeData> {
    let mut types = source.read.index.design_types.iter().filter(|design_type| {
        crate::ids::native_stream(design_type.id()).is_some_and(|scope| {
            crate::design::decode::meta::meta_scope_matches_bulk(scope, stream)
        }) && design_type
            .entities
            .values()
            .any(|entity| *entity == u64::from(record))
    });
    let design_type = types.next()?;
    types.next().is_none().then_some(&**design_type)
}

/// Placement `refType` of a plane midway between two planar faces.
const MIDPLANE_REF_TYPE: u32 = 5;
/// Placement `refType` of a plane that holds two edges.
const TWO_EDGES_REF_TYPE: u32 = 8;

/// The two recipe-selection inputs of a work plane in a Design stream whose
/// placement has `refType` 5, 8, or 11: the placement in its checked solved
/// form with plane-reference count, edge-reference count, and value count
/// zero, a scope frame with no reference record, a reference table of the
/// placement and two distinct inputs that each have one registered type, the
/// recipe-selection type, followed for `refType` 8 and 11 by one
/// `ExtraOffset` owner, every `ExtraOffset` parameter an evaluated zero, and a
/// placement `extraOffset` that is absent or null, or for `refType` 8 and 11
/// names that owner. For `refType` 11 the frame records one face recipe input
/// and one vertex recipe input, and the face input comes first.
/// `None` for another `refType` or no unique placement; otherwise why the
/// inputs are not read.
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
                || fields
                    .edge_references
                    .as_ref()
                    .is_none_or(|edges| edges.count.value != 0)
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
                .map(crate::records::placement_construction::PlacementReference::local_target);
            let table_owner = members.get(3).map(|owner| u64::from(*owner));
            if named_extra.is_some_and(|named| named.is_none() || named != table_owner) {
                return Err("its extraOffset names no ExtraOffset owner of its reference table");
            }
            let stream = design_stream(source)?;
            let recipe = |input: u32| {
                sole_type(source, &stream, input)
                    .is_some_and(crate::records::feature::path_features::pipe::is_recipe)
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

/// The kind of the one recipe that the frame of `source` records for
/// `input`, when it records exactly one selection for it and that selection
/// is a recipe.
fn recorded_recipe_kind(
    source: &Source<'_>,
    input: u32,
) -> Option<crate::records::recipes::ConstructionRecipeKind> {
    use crate::records::feature::scope::DesignWorkPlaneInput;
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

/// The face input and the vertex input of a `refType` 11 plane, in that
/// order, where the frame records a face recipe for one of `inputs` and a
/// vertex recipe for the other.
fn tangent_order(source: &Source<'_>, inputs: [u32; 2]) -> Result<[u32; 2], &'static str> {
    use crate::records::recipes::ConstructionRecipeKind::{Face, Vertex};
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

/// The `refType` of a work plane's placement rule, its inputs with their
/// roles, and, where the solved frame does not prove the roles, why.
type RuleReading = (u32, Vec<ConstructionInput>, Option<String>);

/// The inputs of a work plane whose placement has `refType` 5, 8, or 11, with
/// the roles of that rule: the two inputs of `refType` 5 are one `Midway`
/// reference, both edges of `refType` 8 are `Coincident`, and the face of
/// `refType` 11 is `Tangent` and its point `Coincident`. `None` for
/// another `refType` or no unique placement; otherwise why the roles are not
/// stated.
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
            body::input(
                source.records([second], "the point of the plane"),
                Some((Subject::Whole, Relation::Coincident)),
            ),
        ]
    } else {
        [first, second]
            .into_iter()
            .map(|record| {
                body::input(
                    source.records([record], "an edge of the plane"),
                    Some((Subject::Whole, Relation::Coincident)),
                )
            })
            .collect()
    };
    let unchecked = if ref_type == MIDPLANE_REF_TYPE {
        "no check of the faces that its inputs select in its input state proves those roles against its solved frame"
    } else {
        "it does not resolve the inputs to check those roles against its solved frame"
    };
    Some(Ok((
        ref_type,
        inputs,
        Some(format!("the plane states the roles of its inputs from placement refType {ref_type}, by the rule of the documented generation for every generation; {unchecked}")),
    )))
}

/// The one sketch curve that the persistent selection `record` of the plane
/// names.
fn selected_sketch_curve(
    source: &Source<'_>,
    record: u32,
) -> Option<cadmpeg_ir::design::selection::PickTarget> {
    use crate::records::feature::scope::DesignWorkPlaneInput;
    let mut named = source
        .scope
        .work_plane_frame()?
        .input_selections
        .as_deref()?
        .iter()
        .filter(|entry| entry.record_index() == record);
    let (Some(DesignWorkPlaneInput::SketchCurve(curve)), None) = (named.next(), named.next())
    else {
        return None;
    };
    source.read.sketch_curve_target(
        source.scope,
        curve.sketch_placement_record,
        curve.curve_identity,
        source.feature,
    )
}

/// The normal from which a compact angle plane measures its turn about a line
/// of unit direction `line`: +z without its part along the line, or +y
/// without its part along the line where the line is parallel to z.
fn line_reference_normal(
    line: cadmpeg_ir::math::Vector3,
    sin_angular: f64,
) -> Option<cadmpeg_ir::math::Vector3> {
    use cadmpeg_ir::math::Vector3;
    let z = Vector3::new(0.0, 0.0, 1.0);
    let reference = if line.cross(z).norm() <= sin_angular {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        z
    };
    cadmpeg_ir::units::UnitVector3::normalized(reference - line.scale(reference.dot(line)))
        .map(Vector3::from)
}

/// Whether the unit vector `normal` is `reference` turned by the signed
/// `angle` about the unit vector `axis` normal to it, by the right-hand rule,
/// within the angle whose sine is `sin_angular`.
fn is_turned(
    normal: cadmpeg_ir::math::Vector3,
    reference: cadmpeg_ir::math::Vector3,
    axis: cadmpeg_ir::math::Vector3,
    angle: f64,
    sin_angular: f64,
) -> bool {
    use cadmpeg_ir::math::portable::Portable;
    let (sin, cos) = angle.portable_sin_cos();
    let turned = reference.scale(cos) + axis.cross(reference).scale(sin);
    normal.dot(turned) > 0.0 && normal.cross(turned).norm() <= sin_angular
}

/// The plane from which a compact angle plane measures `angle` about the line
/// through `point` with unit direction `line`: the plane of the line whose
/// normal is `line_reference_normal`. `None` where the solved frame does not
/// hold the line, or its normal is not that normal turned by the signed value
/// about the line, by the right-hand rule, within the document tolerances.
fn line_angle_parent(
    source: &Source<'_>,
    (point, line): (cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3),
    angle: f64,
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    use cadmpeg_ir::math::portable::Portable;
    use cadmpeg_ir::math::Vector3;
    let frame = work_plane(source.scope)?;
    let normal = Vector3::from(frame.normal);
    let origin = frame.origin.get();
    let tolerances = source.read.tolerances;
    let (linear, sin_angular) = (
        tolerances.linear.get(),
        tolerances.angular.get().portable_sin(),
    );
    let offset = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    if offset.dot(normal).abs() > linear {
        return None;
    }
    let reference = line_reference_normal(line, sin_angular)?;
    if !is_turned(normal, reference, line, angle, sin_angular) {
        return None;
    }
    let surface = PlaneSurface::try_new(point, reference, line).ok()?;
    Some(cadmpeg_ir::design::selection::Witness {
        surface: Some(InlineSurface::Plane(surface)),
        ..Default::default()
    })
}

/// Whether the turn of a compact angle plane about a line of unit direction
/// `line` by `angle` is specified: the line runs along +x or +z, or the angle
/// is zero and the line is parallel to x, y, or z.
fn line_turn_specified(line: cadmpeg_ir::math::Vector3, angle: f64, sin_angular: f64) -> bool {
    use cadmpeg_ir::math::Vector3;
    let zero = angle.abs() <= sin_angular;
    [
        (Vector3::new(1.0, 0.0, 0.0), true),
        (Vector3::new(0.0, 1.0, 0.0), false),
        (Vector3::new(0.0, 0.0, 1.0), true),
    ]
    .into_iter()
    .any(|(axis, turned)| {
        line.cross(axis).norm() <= sin_angular && (zero || turned && line.dot(axis) > 0.0)
    })
}

/// The inputs of a work plane whose placement has `refType` 3 and whose
/// reference table holds the `RotateAngle` owner, one persistent selection,
/// and the placement: the selection is the `Coincident` axis, and the plane
/// has an `Angle` relation with the `RotateAngle` parameter. Where the
/// selection names a sketch line and `line_angle_parent` proves the turn, the
/// `Angle` relation has the plane it is measured from as a witness, with an
/// unchecked note where `line_turn_specified` does not hold; otherwise that
/// parent is unread and an unchecked note says why. `None` for another
/// `refType`, reference table, or no unique placement; otherwise why the
/// inputs are not read.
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
            || fields
                .edge_references
                .as_ref()
                .is_none_or(|edges| edges.count.value != 0)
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
        if !sole_type(source, &stream, *axis)
            .is_some_and(crate::records::feature::path_features::pipe::is_persistent)
        {
            return Err("its compact angle input is not one persistent entity selection");
        }
        let (angle, value) = source
            .owner(*owner, &ValueKind::Quantity(Quantity::ANGLE))
            .filter(|parameter| super::pattern::has_role(parameter, "RotateAngle"))
            .and_then(|parameter| Some((parameter.id.clone(), evaluated(parameter)?)))
            .ok_or("its placement value names no evaluated RotateAngle parameter of the plane")?;
        let curve = selected_sketch_curve(source, *axis);
        let line = curve
            .as_ref()
            .and_then(|target| source.read.sketch_line(target));
        let parent = line.and_then(|line| line_angle_parent(source, line, value));
        let sin_angular = {
            use cadmpeg_ir::math::portable::Portable;
            source.read.tolerances.angular.get().portable_sin()
        };
        let unchecked = match (&line, &parent) {
            (Some((_, direction)), Some(_))
                if !line_turn_specified(*direction, value, sin_angular) =>
            {
                Some("the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, the sketch line taken as the axis, and no parent-plane selection; its solved frame agrees with the turn that f3d.md §3.1 states, which is assumed for a line of this direction at this angle (open item DR-12)".to_owned())
            }
            (_, Some(_)) => None,
            (Some(_), None) => Some("the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, the sketch line taken as the axis, and no parent-plane selection, and its solved frame is not the plane of that line at the RotateAngle value to the reference normal that f3d.md §3.1 states, so the parent remains unread".to_owned()),
            (None, None) => Some("the plane takes its angle relation from placement refType 3 and its RotateAngle owner; its compact table stores one entity selection, taken as the axis, and no parent-plane selection, and the decoder reads no planar sketch line with a solved sketch plane from that selection, so the parent remains unread and the relation is not checked against the solved frame".to_owned()),
        };
        let axis = match curve {
            Some(target) => {
                source.selection(vec![read::named(target, *axis)], "the axis of the plane")
            }
            None => source.records([*axis], "the axis of the plane"),
        };
        let parent = match parent {
            Some(witness) => {
                let mut pick =
                    selections::picked(cadmpeg_ir::design::selection::PickTarget::Native {
                        within: None,
                    });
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
                body::input(axis, Some((Subject::Whole, Relation::Coincident))),
                ConstructionInput {
                    value: Some(ScalarDimension::Angle(Dimension::Parameter(angle))),
                    ..body::input(parent, Some((Subject::Whole, Relation::Angle)))
                },
            ],
            unchecked,
        ))
    })())
}

/// The read inputs of an angle rule.
struct AngleInputs {
    /// The two inputs, each with the origin entity it selects, or `None` for
    /// a recipe selection.
    inputs: [(u32, Option<crate::design::decode::meta::OriginEntity>); 2],
    /// The `RotateAngle` parameter and its evaluated value.
    angle: (cadmpeg_ir::design::ids::ParameterId, f64),
    /// The ordinals of the origin axis, of the origin plane, and of the axis
    /// that is the origin plane's normal, when both inputs select origin
    /// entities.
    ordinals: Option<(usize, usize, usize)>,
}

/// The two inputs, each with the origin entity it selects, and the
/// `RotateAngle` parameter of a work plane whose placement has `refType` 3:
/// the placement in its checked solved form with plane-reference and
/// edge-reference count zero and one value that names the `RotateAngle`
/// owner, a scope frame with no reference record, a reference table of that
/// owner, the placement, two distinct inputs, and one `ExtraOffset` owner, each
/// input with one registered type, the entity-selection type, one input
/// selecting an origin axis and the other an origin plane that holds that
/// axis; or at least one input of the recipe-selection type and any other
/// input an entity selection of an origin axis or an origin plane; every
/// `ExtraOffset` parameter an evaluated zero, and a placement `extraOffset`
/// that is absent, null, or names that owner. `None` for another `refType`
/// or no unique placement; otherwise why the inputs are not read.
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
        if fields.plane_references.count.value != 0
            || fields
                .edge_references
                .as_ref()
                .is_none_or(|edges| edges.count.value != 0)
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
            let design_type = sole_type(source, &stream, input)?;
            if crate::records::feature::path_features::pipe::is_recipe(design_type) {
                return Some(None);
            }
            let selection_type =
                crate::records::feature::path_features::pipe::is_persistent(design_type);
            let mut named = selections
                .iter()
                .filter(|selection| selection.record_index() == input);
            let selection = named
                .next()
                .filter(|_| named.next().is_none() && selection_type)?;
            let crate::records::feature::scope::DesignWorkPlaneInput::Entity(selection) = selection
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
        // The XY, XZ, and YZ planes have the Z, Y, and X axes as normals.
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

/// How the solved frame of an angle plane meets its origin axis, its origin
/// plane, and its `RotateAngle` value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// The frame holds the design origin, and its normal is the origin
    /// plane's normal turned by the signed value about the axis, by the
    /// right-hand rule.
    Signed,
    /// The frame holds the axis and meets the origin plane at the value or
    /// its supplement, with another normal.
    Unsigned,
    /// The frame does not hold the axis, or does not meet the origin plane at
    /// the value or its supplement.
    Contradicted,
}

/// How the solved frame of the plane meets the origin axis `axis`, the origin
/// plane whose normal is the origin axis `normal`, and `angle`, within the
/// document tolerances.
fn frame_turn(source: &Source<'_>, axis: usize, normal: usize, angle: f64) -> Turn {
    use cadmpeg_ir::math::portable::Portable;
    use cadmpeg_ir::math::Vector3;
    use std::f64::consts::PI;
    let unit = |ordinal: usize| {
        let mut components = [0.0; 3];
        components[ordinal] = 1.0;
        Vector3::new(components[0], components[1], components[2])
    };
    let Some(frame) = work_plane(source.scope) else {
        return Turn::Contradicted;
    };
    let (turn, canonical) = (unit(axis), unit(normal));
    let normal = Vector3::from(frame.normal);
    let origin = frame.origin.get();
    let tolerances = source.read.tolerances;
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let holds_axis = normal.dot(turn).abs() <= angular.portable_sin()
        && Vector3::new(origin.x, origin.y, origin.z).dot(normal).abs() <= linear;
    let expected = angle.abs().rem_euclid(PI);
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
    if is_turned(normal, canonical, turn, angle, angular.portable_sin()) {
        Turn::Signed
    } else {
        Turn::Unsigned
    }
}

/// The inputs of a work plane whose placement has `refType` 3, with their
/// roles: the origin axis is `Coincident`, and the origin plane is `Angle`
/// with the `RotateAngle` parameter. A recipe-selection input takes the role
/// that the origin entity of the other input leaves; of two recipe-selection
/// inputs, the first is `Coincident` and the second `Angle`. Both carry an
/// unchecked note. For a pair of `TURNED_PAIRS` they are
/// proven when `frame_turn` finds the signed turn; otherwise they are stated
/// with an unchecked note that names how the solved frame meets them. `None` for another `refType` or no
/// unique placement; otherwise why the roles are not stated.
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
            let linear = match (entity, entities[1 - position]) {
                (Some(entity), _) => matches!(entity, OriginEntity::Axis(_)),
                (None, Some(other)) => matches!(other, OriginEntity::Plane(_)),
                (None, None) => position == 0,
            };
            if linear {
                body::input(reference, Some((Subject::Whole, Relation::Coincident)))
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

/// Placement `refType` of a plane normal to a path at a fraction of its
/// length.
const PATH_REF_TYPE: u32 = 13;

/// One resolved path input of a `refType` 13 plane.
enum PathInput {
    Recipe(u32),
    SketchCurve {
        record: u32,
        target: cadmpeg_ir::design::selection::PickTarget,
    },
}

/// The path inputs and the `PathDistance` parameter of a work plane whose
/// placement has `refType` 13: the placement in its checked solved form with
/// null origin, X-axis, and Z-axis references, plane-reference and
/// edge-reference count zero, and one value that names the `PathDistance`
/// owner, a scope frame with no reference record, a reference table of either:
/// - `[owner, lead, path, extra]` where `extra` owns an evaluated-zero
///   `ExtraOffset` parameter, or
/// - `[owner, lead, path]` with no `ExtraOffset` parameter and absent/null
///   placement `extraOffset`,
///
/// a dimensionless `PathDistance` parameter with an evaluated value from 0 to
/// 1, and its input either a recipe selection with one registered type or a
/// persistent sketch-curve selection resolving uniquely to an earlier sketch
/// curve. `None` for another `refType` or no unique placement; otherwise why
/// the input is not read.
fn path_rule_inputs(
    source: &Source<'_>,
) -> Option<Result<(Vec<PathInput>, cadmpeg_ir::design::ids::ParameterId), &'static str>> {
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
            || fields
                .edge_references
                .as_ref()
                .is_none_or(|edges| edges.count.value != 0)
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
                        crate::records::placement_construction::PlacementReference::is_null,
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
        let mut seen = std::collections::BTreeSet::new();
        let mut resolved_paths = Vec::with_capacity(path_records.len());
        for &path in path_records {
            if !seen.insert(path) {
                return Err(TABLE);
            }
            let Some(design_type) = sole_type(source, &stream, path) else {
                return Err("its input is not a recipe selection with one registered type");
            };
            if crate::records::feature::path_features::pipe::is_recipe(design_type) {
                if !has_extra && path_records.len() != 1 {
                    return Err(TABLE);
                }
                resolved_paths.push(PathInput::Recipe(path));
                continue;
            }
            if !has_extra
                && crate::records::feature::path_features::pipe::is_persistent(design_type)
            {
                let Some(target) = selected_sketch_curve(source, path) else {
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

/// The inputs of a work plane whose placement has `refType` 13, with the
/// roles of that rule: the plane is `AtParameter` on its path at the
/// `PathDistance` ratio and `Perpendicular` to the path. `None` for another
/// `refType` or no unique placement; otherwise why the roles are not stated.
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

/// A work plane: the three vertices that construct it, else the inputs of its
/// placement rule with their roles, else its offset from its parent plane:
/// an origin plane or earlier work plane that `offset_known_parent` proves, else the plane that
/// `offset_parent` infers, else an unread parent. Else the record that its
/// frame refers to, whose part in the construction
/// is unread.
pub(super) fn plane(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let scope = source.scope;
    let resolved = work_plane(scope);
    if resolved.is_none() && scope.work_plane_construction().is_none() {
        return None;
    }
    let inputs = match scope.work_plane_construction() {
        Some(construction) => construction
            .inputs()
            .iter()
            .map(|vertex| {
                body::input(
                    read::record(vertex.record_index()),
                    Some((Subject::Whole, Relation::Coincident)),
                )
            })
            .collect(),
        None => {
            let rule = match plane_rule(source) {
                Some(rule) => Some(rule),
                None => angle_with_one_selection(source)
                    .or_else(|| angle_rule(source))
                    .or_else(|| path_rule(source)),
            };
            let reading = match rule {
                Some(Ok((_, inputs, unchecked))) => Ok((
                    unchecked.map(|note| (F3dLossCode::WorkPlaneInputRolesUnchecked, note)),
                    inputs,
                )),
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
                    None => Err(String::new()),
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

/// A work axis with the references of its one stored reading.
pub(super) fn axis(
    ctx: &DecodeContext<'_>,
    source: &mut Source<'_>,
) -> Result<Option<FeatureOperation>, CodecError> {
    let axis = axis::read(ctx, source.scope, &mut source.assumed)?;
    if axis.line.is_none() && axis.inputs.is_empty() {
        return Ok(None);
    }
    Ok(Some(datum(
        DatumElement::Axis(Construction::new(axis.inputs, axis.line)),
        axis.native_options,
    )))
}

/// A work point: its stored position and the references of its rule.
pub(super) fn point(
    stored: &DesignWorkPointConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    use crate::records::feature::work_geometry::DesignWorkPointRuleForm as Form;
    let position = position(stored)?;
    let relation = match stored.rule.form() {
        Form::CircleCenter { .. } => Some(Relation::Center),
        Form::DistanceOnEdge { .. } => Some(Relation::AtParameter),
        Form::TwoEdgeIntersection { .. }
        | Form::ThreePlaneIntersection { .. }
        | Form::Vertex { .. }
        | Form::EdgePlaneIntersection { .. } => Some(Relation::Coincident),
        Form::Native { .. } => None,
    };
    let distance = matches!(relation, Some(Relation::AtParameter))
        .then(|| source.role("PathDistance", &ValueKind::Quantity(Quantity::REAL)))
        .flatten()
        .map(|parameter| ScalarDimension::Ratio(Dimension::Parameter(parameter.id.clone())));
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

fn point_reference(
    reference: &DesignWorkPointInput,
    position: cadmpeg_ir::units::FinitePoint3,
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
