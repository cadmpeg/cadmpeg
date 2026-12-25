// SPDX-License-Identifier: Apache-2.0
//! Drop the plane faces that cannot end an extrusion, because their planes run
//! along its travel ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::{exact_plane, sole, Inputs, Target};
use crate::container::ContainerScan;
use crate::design::decode::scopes::component_context::scope_components;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::history::body_closures::stable_ref;
use crate::history::face_operand_history::OwnNameFace;
use crate::history::face_selections::scope_selection_state;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::records::feature::extrude::DesignExtrudePrologue;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::recipes::DesignComponentNamingSpace;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// The face-extend option of an end at the selected face and the faces that
/// adjoin it. One of those faces can end the travel in place of the selected
/// one.
const ADJOINING_FACES: u32 = 2;

/// The unit normals of the profiles of extrusions in the frames of the bodies
/// that they work on, by scope. A profile whose frame is not known has none.
pub(crate) type ProfileNormals = HashMap<String, Vector3>;

/// The records that place the sketches of profiles.
pub(crate) struct ProfileSources<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    /// The component that owns each scope.
    pub(crate) components: &'a HashMap<String, Option<u32>>,
}

/// The component that owns each of `scopes`, where one of `extrusions` ends at
/// a face.
pub(crate) fn owning_components(
    scan: &ContainerScan<'_>,
    extrusions: &[Extrusion<'_>],
    scopes: &[DesignParameterScope],
    types: &[SegmentType],
) -> Result<HashMap<String, Option<u32>>, CodecError> {
    if extrusions
        .iter()
        .all(|extrusion| face_ends(&extrusion.travel.sides).next().is_none())
    {
        return Ok(HashMap::new());
    }
    scope_components(scan, scopes, types)
}

impl ProfileSources<'_> {
    pub(crate) fn normals(
        &self,
        extrusions: &[Extrusion<'_>],
        scopes: &[DesignParameterScope],
    ) -> ProfileNormals {
        extrusions
            .iter()
            .filter(|extrusion| face_ends(&extrusion.travel.sides).next().is_some())
            .filter_map(|extrusion| {
                let normal = self.normal(extrusion, scopes)?;
                Some((extrusion.scope.id.clone(), normal))
            })
            .collect()
    }

    /// The normal of the profile sketch of `extrusion`, turned by the relative
    /// placement that the profile group states. Without a stated placement, the
    /// sketch and the extrusion must have one component.
    fn normal(
        &self,
        extrusion: &Extrusion<'_>,
        scopes: &[DesignParameterScope],
    ) -> Option<Vector3> {
        let id = extrusion.profile.planar()?.sketch()?;
        let sketch = self.sketches.iter().find(|sketch| sketch.id == *id)?;
        let normal = sketch.frame.normal.get().unit()?;
        let scope = extrusion.scope;
        let stream = native_stream(&scope.id);
        let group = sole(self.groups.iter().filter(|group| {
            group.role() == DesignOperandRole::PROFILE
                && group.scope_record_index == scope.record_index
                && native_stream(&group.id) == stream
        }));
        if let Some(group) = group {
            // The matrix relates the components that the two records name.
            if let ([_, _], [placed, ..]) = (
                group.frame.auxiliary_records.as_slice(),
                group.frame.trailing_transforms(),
            ) {
                let [x, y, z, _] = placed
                    .transform
                    .rows()
                    .map(|[x, y, z, _]| Vector3::new(x, y, z).dot(normal));
                return Vector3::new(x, y, z).unit();
            }
            let identity = group.frame.trailing_flags().first();
            if identity.is_some_and(|flag| flag.value) {
                return Some(normal);
            }
        }
        let placement = self
            .placements
            .iter()
            .find(|placement| crate::record_ids::neutral_sketch_id(placement) == *id)?;
        let holder =
            placement.scope_record_index.and_then(|record| {
                sole(scopes.iter().filter(|held| {
                    held.record_index == record && native_stream(&held.id) == stream
                }))
            });
        let owner =
            |scope: &DesignParameterScope| self.components.get(&scope.id).copied().flatten();
        let shared = match (owner(scope), holder.and_then(owner)) {
            (Some(own), Some(other)) => own == other,
            _ => self.has_one_component(stream),
        };
        shared.then_some(normal)
    }

    /// Whether the Design stream `stream` has one component.
    fn has_one_component(&self, stream: Option<&str>) -> bool {
        let mut components = self
            .naming_spaces
            .iter()
            .filter(|space| native_stream(&space.id) == stream)
            .map(|space| space.component_record_index);
        components
            .next()
            .is_some_and(|first| components.all(|component| component == first))
    }
}

/// The groups of faces that end `sides`.
fn face_ends(sides: &TravelSides) -> impl Iterator<Item = &str> {
    let ends = match sides {
        TravelSides::One(end) => [Some(end), None],
        TravelSides::Two(first, second) => [Some(first), Some(second)],
        TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
    };
    ends.into_iter().flatten().filter_map(|end| match end {
        TravelEnd::Faces { group, .. } => Some(group.as_str()),
        _ => None,
    })
}

/// What [`refuse`] states for an extrusion that loses a face.
#[derive(Default)]
pub(super) struct Refused {
    /// The target of a one-sided extrusion.
    pub(super) target: Option<Target>,
    pub(super) losses: Vec<LossNote>,
}

/// Clear each single face that ends a side of `extrusion` and whose plane is
/// parallel to its travel along `normal`.
pub(super) fn refuse(
    extrusion: &Extrusion<'_>,
    normal: Vector3,
    input: &mut Inputs<'_>,
) -> Refused {
    let mut refused = Refused::default();
    let scope = extrusion.scope;
    if ends_at_adjoining_faces(scope) {
        return refused;
    }
    let Some(state) =
        scope_selection_state(scope, input.scope_histories, input.histories, |_, _| true)
    else {
        return refused;
    };
    let history = &input.histories[state.history];
    let Some(before) = history.topology(&history.states()[state.previous]) else {
        return refused;
    };
    for id in face_ends(&extrusion.travel.sides) {
        let Some(group) = sole(input.groups.iter().filter(|group| group.id == id)) else {
            continue;
        };
        let [member] = group.members() else {
            continue;
        };
        let Some(operand) = sole(input.operands.iter_mut().filter(|operand| {
            operand.scope_record_index == group.scope_record_index
                && operand.group_record_index() == Some(group.record_index)
                && operand.record_index() == member.value
                && native_stream(&operand.id) == native_stream(&group.id)
        })) else {
            continue;
        };
        let active = operand.resolved_active_face.as_ref();
        let slot = match operand.resolved_face_slots[..] {
            [slot] => Some(slot),
            [] => active.and_then(|face| stable_ref(face.as_str())),
            _ => None,
        };
        let along = slot.filter(|slot| {
            exact_plane(&before, *slot)
                .and_then(|plane| plane.normal.unit())
                .is_some_and(|facing| facing.dot(normal).abs() <= input.angular_tolerance)
        });
        let Some(slot) = along else {
            continue;
        };
        operand.resolved_face_slots.clear();
        operand.resolved_active_face = None;
        OwnNameFace::settle(input.own_names, &operand.id);
        refused.losses.push(F3dLossCode::FeatureExtrudeTargetDisputed.note(format!(
            "Extrude termination {} retains its native recipe because the plane of its derived face {slot} is parallel to the travel and cannot end it.", operand.id
        )));
        if matches!(extrusion.travel.sides, TravelSides::One(_)) {
            refused.target = Some(Target {
                group: id.to_owned(),
                face: None,
            });
        }
    }
    refused
}

fn ends_at_adjoining_faces(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.extrude_prologue(),
        Some(
            DesignExtrudePrologue::ReferenceAware {
                direction_face_extend_values: [_, ADJOINING_FACES],
                ..
            } | DesignExtrudePrologue::ShiftedReferenceAware {
                direction_face_extend_values: [_, ADJOINING_FACES],
                ..
            } | DesignExtrudePrologue::LegacyShifted {
                direction_face_extend_values: [_, ADJOINING_FACES],
                ..
            }
        )
    )
}
