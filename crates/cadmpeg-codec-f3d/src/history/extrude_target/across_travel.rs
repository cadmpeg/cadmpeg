// SPDX-License-Identifier: Apache-2.0
//! Drop the plane faces that cannot end an extrusion, because their planes run
//! along its travel ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use crate::design::scope_members::ScopeGroups;
use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::{exact_plane, Inputs, Target};
use crate::container::ContainerScan;
use crate::design::decode::scopes::component_context::scope_components;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::sketches::Sketch;
use crate::history::body_closures::stable_ref;
use crate::history::face_operand_history::OwnNameFace;
use crate::history::face_selections::scope_selection_state;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudePrologue;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const ADJOINING_FACES: u32 = 2;

pub(crate) type ProfileNormals = HashMap<String, Vector3>;

pub(crate) struct ProfileSources<'a> {
    pub(crate) sketches: &'a [Sketch],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) types: &'a [SegmentType],
    pub(crate) components: &'a HashMap<String, Option<u32>>,
}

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
        let groups = ScopeGroups::of(self.groups);
        extrusions
            .iter()
            .filter(|extrusion| face_ends(&extrusion.travel.sides).next().is_some())
            .filter_map(|extrusion| {
                let normal = self.normal(extrusion, scopes, &groups)?;
                Some((extrusion.scope.id.clone(), normal))
            })
            .collect()
    }

    fn normal(
        &self,
        extrusion: &Extrusion<'_>,
        scopes: &[DesignParameterScope],
        groups: &ScopeGroups<'_>,
    ) -> Option<Vector3> {
        let id = extrusion.profile.planar()?.sketch()?;
        let sketch = self.sketches.iter().find(|sketch| sketch.id == *id)?;
        let normal = sketch.frame.normal.get().unit()?;
        let scope = extrusion.scope;
        let stream = native_stream(&scope.id);
        let group = exactly_one(
            groups
                .of_scope(scope)
                .iter()
                .filter(|group| group.role() == DesignOperandRole::PROFILE),
        );
        if let Some(group) = group {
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
                exactly_one(scopes.iter().filter(|held| {
                    held.record_index == record && native_stream(&held.id) == stream
                }))
            });
        let owner =
            |scope: &DesignParameterScope| self.components.get(&scope.id).copied().flatten();
        let shared = match (owner(scope), holder.and_then(owner)) {
            (Some(own), Some(other)) => own == other,
            _ => crate::history::scope_graph::sole_component(
                self.naming_spaces,
                self.types,
                &scope.id,
            )
            .is_some(),
        };
        shared.then_some(normal)
    }
}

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

#[derive(Default)]
pub(super) struct Refused {
    pub(super) target: Option<Target>,
    pub(super) losses: Vec<LossNote>,
}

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
    let Some(state) = scope_selection_state(
        scope,
        input.scope_histories.of(&scope.id),
        input.histories,
        |_, _| true,
    ) else {
        return refused;
    };
    let history = &input.histories[state.history];
    let Some(before) = history.topology(&history.states()[state.previous]) else {
        return refused;
    };
    for id in face_ends(&extrusion.travel.sides) {
        let Some(group) = exactly_one(input.groups.iter().filter(|group| group.id == id)) else {
            continue;
        };
        let Some(operand) = super::sole_face_operand(group, input.operands) else {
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
        )).about(&operand.id));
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
    scope
        .extrude_prologue()
        .and_then(DesignExtrudePrologue::direction_face_extend_values)
        .is_some_and(|[_, extend]| extend == ADJOINING_FACES)
}
