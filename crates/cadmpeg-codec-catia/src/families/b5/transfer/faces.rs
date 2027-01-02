// SPDX-License-Identifier: Apache-2.0
//! Face-layer transfer: face ownership components, loop orientation solving,
//! and the body/shell/face/loop/coedge emit pass.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::OrthonormalFrame3;
use cadmpeg_ir::topology::{
    radial_rings, Body, Coedge, Face, FaceLoops, Loop, PcurveUse, Region, Sense, Shell,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{controls::B5FramingControl, B5Face, B5Graph, B5Surface, B5Topology};
use super::pcurves::PcurveUses;
use super::{BodyPlan, OrientedLoop, OrientedLoopMember, OwnershipPlan, TransferPlan};
use crate::analytic::azimuth_sense;
use crate::face_groups::face_groups;

/// Return whether the neutral normal of the carrier of `face` opposes the
/// normal `∂P/∂U × ∂P/∂V` of its native chart. `None` means that the parity of
/// the chart is not known.
fn carrier_chart_reversed(graph: &B5Graph, face: &B5Face) -> Option<bool> {
    let reversed =
        |frame: &OrthonormalFrame3, direction_y: Vector3| azimuth_sense(frame, direction_y) < 0.0;
    match graph.surfaces.get(&face.surface)? {
        B5Surface::Plane {
            frame, direction_v, ..
        } => (!reversed(frame, direction_v.get().into())).then_some(false),
        B5Surface::Cylinder { angular_scale, .. } => (angular_scale.get() > 0.0).then_some(false),
        B5Surface::Cone { surface: None, .. } => None,
        B5Surface::Cone {
            frame, direction_y, ..
        }
        | B5Surface::Sphere {
            frame, direction_y, ..
        } => Some(reversed(frame, *direction_y.as_raw())),
        B5Surface::Torus {
            frame, direction_y, ..
        } => Some(reversed(frame, direction_y.get().into())),
        B5Surface::Nurbs(surface) => (!surface.normal_reversed()).then_some(false),
        _ => Some(false),
    }
}

pub(super) fn native_carrier_face_sense(
    graph: &B5Graph,
    body: &B5Topology,
    face: &B5Face,
    loop_orientation: &BTreeMap<u32, OrientedLoop>,
) -> Option<Sense> {
    let reverse_chart = carrier_chart_reversed(graph, face)?;
    if face.loops.is_empty() {
        return Some(if reverse_chart {
            Sense::Reversed
        } else {
            Sense::Forward
        });
    }
    let mut outer = None;
    for loop_id in &face.loops {
        let loop_ = body.loops.get(loop_id)?;
        if loop_.surface != face.surface {
            return None;
        }
        if loop_.metadata.framing_controls[1] == B5FramingControl::Control05
            && outer.replace(loop_).is_some()
        {
            return None;
        }
    }
    let outer = outer?;
    let clockwise = outer.metadata.framing_controls[0] == B5FramingControl::Control03;
    let flipped = loop_orientation.get(&outer.object_id)?.flipped;
    Some(if clockwise ^ flipped ^ reverse_chart {
        Sense::Reversed
    } else {
        Sense::Forward
    })
}

pub(super) fn ownership_plan(
    ctx: &DecodeContext<'_>,
    graph: &B5Graph,
    body: &B5Topology,
) -> Result<Option<OwnershipPlan>, CodecError> {
    if (!body.complete && !graph.closes(body)) || body.faces.is_empty() {
        return Ok(None);
    }
    let mut face_ids = HashSet::new();

    let mut loop_owners = HashMap::<u32, usize>::new();
    let mut whole = Vec::with_capacity(body.faces.len());
    for (face_index, face) in body.faces.iter().enumerate() {
        let is_whole = matches!(
            graph.surfaces.get(&face.surface),
            Some(B5Surface::Sphere { .. } | B5Surface::Torus { .. })
        );
        if !face_ids.insert(face.object_id) || (face.loops.is_empty() && !is_whole) {
            return Ok(None);
        }
        whole.push(is_whole);
        for loop_id in &face.loops {
            if loop_owners.insert(*loop_id, face_index).is_some() {
                return Ok(None);
            }
        }
    }
    if loop_owners.len() != body.loops.len()
        || body.loops.iter().any(|(loop_id, loop_)| {
            loop_id != &loop_.object_id || !loop_owners.contains_key(loop_id)
        })
    {
        return Ok(None);
    }

    let mut edge_uses = Vec::new();
    for (loop_id, loop_) in &body.loops {
        let face = loop_owners[loop_id];
        for member in &loop_.members {
            if !graph.vertices.edges().contains_key(&member.edge) {
                return Ok(None);
            }
            edge_uses.push((face, member.edge));
        }
    }
    let groups = face_groups(ctx, body.faces.len(), &edge_uses, &whole)?;
    Ok(Some(OwnershipPlan {
        bodies: vec![BodyPlan {
            group: None,
            kind: groups.kind,
            hidden: false,
            components: 0..groups.count,
        }],
        face_components: groups.labels,
        loop_owners,
    }))
}

pub(super) enum LoopOrientation {
    Oriented(BTreeMap<u32, OrientedLoop>),
    Withheld(HashSet<u32>),
    Refused,
}

pub(super) fn orient_loop_members(
    ctx: &DecodeContext<'_>,
    body: &B5Topology,
    mut reversed: BTreeMap<u32, Vec<bool>>,
) -> Result<LoopOrientation, CodecError> {
    let mut loop_ids = Vec::new();

    loop_ids.extend(body.loops.keys().copied());
    let mut node_by_loop = HashMap::new();

    for (node, loop_id) in loop_ids.iter().enumerate() {
        node_by_loop.insert(*loop_id, node);
    }
    if reversed.len() != loop_ids.len()
        || loop_ids.iter().any(|loop_id| {
            reversed
                .get(loop_id)
                .is_none_or(|senses| senses.len() != body.loops[loop_id].members.len())
        })
    {
        return Ok(LoopOrientation::Refused);
    }

    let mut uses = HashMap::<u32, Vec<(usize, bool)>>::new();
    for loop_id in &loop_ids {
        let node = node_by_loop[loop_id];
        for (member, &sense) in body.loops[loop_id].members.iter().zip(&reversed[loop_id]) {
            uses.entry(member.edge).or_default().push((node, sense));
        }
    }
    let mut pairs = Vec::new();
    pairs.extend(
        uses.values()
            .filter_map(|occurrences| disjoint_set::opposed_pair(occurrences.iter().copied())),
    );
    let clockwise = |node: usize| {
        body.loops[&loop_ids[node]].metadata.framing_controls[0] == B5FramingControl::Control03
    };
    let mut roster_flips =
        ctx.alloc_filled(loop_ids.len(), None, "catia b5 roster loop orientations")?;
    let mut conflicted_nodes = Vec::new();
    for face in &body.faces {
        let nodes = || face.loops.iter().filter_map(|id| node_by_loop.get(id));
        if let Some(sense) = body.chart_senses.get(&face.object_id) {
            for &node in nodes() {
                let expected = clockwise(node) != (*sense == Sense::Reversed);
                if roster_flips[node]
                    .replace(expected)
                    .is_some_and(|previous| previous != expected)
                {
                    conflicted_nodes.push(node);
                }
            }
        }
        for (&left, &right) in nodes().zip(nodes().skip(1)) {
            pairs.push((left, right, clockwise(left) != clockwise(right)));
        }
    }

    let flips = disjoint_set::flips(&roster_flips, pairs.iter().copied());
    let mut unsettled = vec![false; loop_ids.len()];
    for node in conflicted_nodes {
        unsettled[flips.groups[node]] = true;
    }
    for &position in &flips.conflicts {
        unsettled[flips.groups[pairs[position].0]] = true;
    }
    for (node, (roster, flipped)) in roster_flips.iter().zip(&flips.flipped).enumerate() {
        if roster.is_some_and(|roster| roster != *flipped) {
            unsettled[flips.groups[node]] = true;
        }
    }
    if unsettled.iter().any(|&flag| flag) {
        let withheld = loop_ids
            .iter()
            .enumerate()
            .filter(|(node, _)| unsettled[flips.groups[*node]])
            .map(|(_, &loop_id)| loop_id)
            .collect();
        return Ok(LoopOrientation::Withheld(withheld));
    }

    let mut oriented = BTreeMap::new();
    for (loop_id, flipped) in loop_ids.into_iter().zip(flips.flipped) {
        let Some(senses) = reversed.remove(&loop_id) else {
            return Ok(LoopOrientation::Refused);
        };
        let pcurve_senses = body.loops[&loop_id].pcurve_senses();
        let members = senses
            .into_iter()
            .zip(pcurve_senses)
            .map(|(reversed, pcurve_reversed)| OrientedLoopMember {
                reversed: reversed ^ flipped,
                pcurve_reversed: pcurve_reversed ^ flipped,
            })
            .collect::<Vec<_>>();
        oriented.insert(loop_id, OrientedLoop { flipped, members });
    }
    Ok(LoopOrientation::Oriented(oriented))
}

fn b5_face_loops(
    _ctx: &DecodeContext<'_>,
    body: &B5Topology,
    face: &super::super::graph::B5Face,
) -> Result<FaceLoops, CodecError> {
    let mut ids = Vec::new();
    let mut outer = None;
    let mut inner = Vec::new();
    let mut unique_outer = true;
    for &loop_id in &face.loops {
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "loop"),
            usize::try_from(loop_id).map_err(|_| {
                CodecError::malformed(format_args!(
                    "{} exceeds its local bound",
                    "catia_b5_face_loop_id"
                ))
            })?,
            LoopId::mint,
        )?;
        let role_id = id.clone();
        ids.push(id);
        let Some(loop_) = body.loops.get(&loop_id) else {
            unique_outer = false;
            continue;
        };
        match loop_.metadata.framing_controls[1] {
            super::super::graph::controls::B5FramingControl::Control05 => {
                if outer.replace(role_id).is_some() {
                    unique_outer = false;
                }
            }
            super::super::graph::controls::B5FramingControl::Control03 => {
                inner.push(role_id);
            }
        }
    }
    Ok(match outer {
        Some(outer) if unique_outer => FaceLoops::classified(outer, inner),
        _ => FaceLoops::unspecified(ids),
    })
}

pub(super) struct EmittedFaceInputs<'a> {
    pub(super) surface_ids: &'a HashMap<u32, SurfaceId>,
    pub(super) pcurve_uses: &'a PcurveUses,
    pub(super) edge_ids: &'a HashMap<u32, EdgeId>,
}

pub(super) fn emit_faces(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    body: &B5Topology,
    plan: &TransferPlan,
    emitted: &EmittedFaceInputs<'_>,
    _refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut crate::admission::FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let surface_ids = emitted.surface_ids;
    let pcurve_uses = emitted.pcurve_uses;
    let edge_id_map = emitted.edge_ids;
    let ownership = &plan.ownership;
    let components = ownership.components();
    let loop_orientation = &plan.loop_orientation;

    let mut body_of_component = Vec::new();
    for body in &ownership.bodies {
        let body_id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "body"),
            body.group.unwrap_or(0),
            BodyId::mint,
        )?;
        annotations.exactness(&body_id, Exactness::Inferred);
        annotations.derived(&body_id, "kind")?;
        if body.hidden {
            annotations.derived(&body_id, "visible")?;
        }
        admission.charge()?;
        ir.geometry.bodies.push(Body {
            visible: body.hidden.then_some(false),
            ..Body::new(body_id.clone(), body.kind)
        });
        body_of_component.extend(body.components.clone().map(|_| body_id.clone()));
    }
    for (component_index, component_faces) in &components {
        let body_id = &body_of_component[*component_index];
        let region_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "region"),
            *component_index,
            RegionId::mint,
        )?;
        let shell_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "shell"),
            *component_index,
            ShellId::mint,
        )?;
        annotations.exactness(&region_id, Exactness::Inferred);
        for field in ["body", "shells"] {
            annotations.derived(&region_id, field)?;
        }
        let region_record_id = region_id.clone();
        let region_body_id = body_id.clone();
        let region_shell_id = shell_id.clone();
        let region_shells = vec![region_shell_id];
        admission.charge()?;
        ir.geometry
            .regions
            .push(Region::new(region_record_id, region_body_id, region_shells));
        annotations.exactness(&shell_id, Exactness::Inferred);
        annotations.derived(&shell_id, "region")?;
        let mut shell_faces = Vec::new();
        for face in component_faces {
            let face_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "b5", "face"),
                body.faces[*face].object_id,
                FaceId::mint,
            )?;
            shell_faces.push(face_id);
        }
        admission.charge()?;
        if shell_faces.is_empty() {
            return Ok(false);
        }
        ir.geometry.shells.push(Shell::new(shell_id, region_id));
    }

    let first_coedge = ir.geometry.coedges.len();
    for (face_index, face) in body.faces.iter().enumerate() {
        let face_id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "face"),
            face.object_id,
            FaceId::mint,
        )?;
        let shell_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "shell"),
            ownership.face_components[face_index],
            ShellId::mint,
        )?;
        let face_loops = b5_face_loops(admission.context(), body, face)?;
        annotations.exactness(&face_id, Exactness::Inferred);
        for field in ["shell", "surface", "loops"] {
            annotations.derived(&face_id, field)?;
        }
        let face_record_id = face_id.clone();
        let face_shell_id = shell_id.clone();
        let face_surface_id = surface_ids[&face.surface].clone();
        admission.charge()?;
        ir.geometry.faces.push(Face::new(
            face_record_id,
            face_shell_id,
            face_surface_id,
            plan.face_senses[face_index],
            face_loops,
        ));
        for loop_id_value in &face.loops {
            let loop_ = &body.loops[loop_id_value];
            let orientation = &loop_orientation[loop_id_value];
            let loop_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "b5", "loop"),
                *loop_id_value,
                LoopId::mint,
            )?;
            let mut coedge_ids_by_member = Vec::new();
            for index in 0..loop_.members.len() {
                let text = format!("catia:b5:coedge#{loop_id_value}-{index}");
                let id = CoedgeId::mint(text).map_err(CodecError::malformed)?;
                coedge_ids_by_member.push(id);
            }
            let mut coedge_ids = Vec::new();
            for member in orientation.member_order() {
                let id = coedge_ids_by_member[member].clone();
                coedge_ids.push(id);
            }
            annotations.exactness(&loop_id, Exactness::ByteExact);
            for field in ["face", "boundary.coedges"] {
                annotations.derived(&loop_id, field)?;
            }
            let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new()) else {
                return Ok(false);
            };
            let loop_record_id = loop_id.clone();
            let loop_face_id = face_id.clone();
            admission.charge()?;
            ir.geometry.loops.push(Loop {
                id: loop_record_id,
                face: loop_face_id,
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
            });
            for member in orientation.member_order() {
                let edge = loop_.members[member].edge;
                let reversed = orientation.members[member].reversed;
                let id = coedge_ids_by_member[member].clone();
                annotations.exactness(&id, Exactness::ByteExact);
                for field in ["owner_loop", "edge", "radial_next", "sense", "pcurves"] {
                    annotations.derived(&id, field)?;
                }
                let coedge_record_id = id.clone();
                let owner_loop_id = loop_id.clone();
                let edge_ref_id = edge_id_map[&edge].clone();
                let mut coedge_pcurves = Vec::new();
                if let Some((pcurve, parameter_range)) = pcurve_uses.get(&(loop_.object_id, member))
                {
                    coedge_pcurves.push(
                        PcurveUse::over(
                            pcurve.clone(),
                            parameter_range.map(FiniteReal::get),
                            orientation.members[member].pcurve_reversed,
                        )
                        .map_err(CodecError::malformed)?,
                    );
                }
                admission.charge()?;
                ir.geometry.coedges.push(Coedge {
                    pcurves: coedge_pcurves,
                    ..Coedge::new(
                        coedge_record_id,
                        owner_loop_id,
                        edge_ref_id,
                        id,
                        if reversed {
                            Sense::Reversed
                        } else {
                            Sense::Forward
                        },
                    )
                });
            }
        }
    }
    radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::super::graph::{B5Face, B5Graph, B5Surface, B5Topology};
    use cadmpeg_ir::topology::BodyKind;

    fn closed_carrier(surface: B5Surface) -> B5Graph {
        let mut surfaces = std::collections::BTreeMap::new();
        surfaces.insert(2, surface);
        B5Graph {
            topology: B5Topology {
                complete: true,
                faces: vec![B5Face {
                    object_id: 1,
                    surface: 2,
                    loops: Vec::new(),
                    terminal_control: None,
                }],
                loops: std::collections::BTreeMap::new(),
                chart_senses: std::collections::BTreeMap::new(),
            },
            face_records: std::collections::BTreeMap::new(),
            pcurves: std::collections::BTreeMap::new(),
            opaque_pcurves: std::collections::BTreeMap::new(),
            implicit_pcurves: std::collections::BTreeMap::new(),
            surfaces,
            surface_aliases: std::collections::BTreeMap::new(),
            surface_copies: std::collections::BTreeMap::new(),
            offset_surfaces: std::collections::BTreeMap::new(),
            extrusion_surfaces: std::collections::BTreeMap::new(),
            revolution_profiles: std::collections::BTreeMap::new(),
            supported_surfaces: std::collections::BTreeMap::new(),
            parameter_incidences: std::collections::BTreeMap::new(),
            edges: std::collections::BTreeMap::new(),
            vertex_incidence_links: std::collections::BTreeMap::new(),
            vertices: crate::families::b5::graph::vertex_refs::B5Vertices::default(),
            edge_parameter_incidences: std::collections::BTreeMap::new(),
            vertex_residuals: std::collections::BTreeMap::new(),
            vertex_gaps: std::collections::BTreeMap::new(),
            profiles: std::collections::BTreeMap::new(),
        }
    }

    fn sphere() -> B5Surface {
        use crate::test_support::test_b5 as b5;
        B5Surface::Sphere {
            center: b5::point([0.0, 0.0, 0.0]),
            frame: b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            direction_y: b5::unit([0.0, 1.0, 0.0]),
            radius: b5::positive_length(5.0),
            azimuth_range: b5::increasing([0.0, std::f64::consts::TAU]),
            latitude_range: b5::increasing([
                -std::f64::consts::FRAC_PI_2,
                std::f64::consts::FRAC_PI_2,
            ]),
            construction_radius: b5::positive_length(8.0),
            chart_origin: b5::finite(0.0),
        }
    }

    fn torus() -> B5Surface {
        use crate::test_support::test_b5 as b5;
        B5Surface::Torus {
            center: b5::point([0.0, 0.0, 0.0]),
            frame: b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            direction_y: b5::exact_unit([0.0, 1.0, 0.0]),
            major_radius: b5::positive_length(4.0),
            minor_radius: b5::positive_length(1.0),
            major_angular_range: b5::increasing([0.0, std::f64::consts::TAU]),
            major_angular_domain: b5::increasing([0.0, std::f64::consts::TAU]),
            minor_angular_range: b5::increasing([0.0, std::f64::consts::TAU]),
            minor_angular_domain: b5::increasing([0.0, std::f64::consts::TAU]),
            major_scale: b5::positive(1.0),
            minor_scale: b5::positive(1.0),
        }
    }

    #[test]
    fn a_complete_sphere_or_torus_without_loops_is_a_solid() {
        let kind = |surface| {
            crate::test_support::with_service_context(|ctx| {
                let graph = closed_carrier(surface);
                super::ownership_plan(ctx, &graph, &graph.topology)
            })
            .expect("ownership plan")
        };
        let sphere = kind(sphere()).expect("a complete sphere is owned");
        assert_eq!(sphere.bodies[0].kind, BodyKind::Solid);
        let torus = kind(torus()).expect("a complete torus is owned");
        assert_eq!(torus.bodies[0].kind, BodyKind::Solid);
        assert!(kind(B5Surface::Unknown {
            family: 0,
            class: 0,
            payload: Vec::new(),
        })
        .is_none());
    }

    #[test]
    fn two_faces_that_traverse_an_edge_in_one_direction_get_opposite_senses() {
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/float_packed_native_plane_negative.catpart"
        ));
        let mut graph = crate::test_support::test_b5::parsed_graph(bytes);
        let mut second = graph.topology.faces[0].clone();
        second.object_id += 1;
        let mut loop_ = graph.topology.loops[&second.loops[0]].clone();
        loop_.object_id += 1;
        second.loops = vec![loop_.object_id];
        let mut record = graph.face_records[&graph.topology.faces[0].object_id].clone();
        record.object_id = second.object_id;
        record.references[1] = loop_.object_id;
        graph.face_records.insert(record.object_id, record);
        graph.topology.loops.insert(loop_.object_id, loop_);
        graph.topology.faces.push(second);
        let payload = cadmpeg_ir::ids::UnknownId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "payload", "unknown"),
            cadmpeg_ir::identity_key!("plane-orientation-test"),
        );
        let plan = crate::test_support::with_service_context(|ctx| {
            super::super::build_plan(
                ctx,
                &graph,
                &graph.topology,
                &payload,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("bounded native transfer planning");
        let super::super::PlanOutcome::Planned(plan) = plan else {
            panic!("closed shell of two opposite faces");
        };
        let &[first, second] = plan.face_senses.as_slice() else {
            panic!("two planned faces");
        };
        assert_ne!(first, second);
        let flips = graph
            .topology
            .faces
            .iter()
            .map(|face| plan.loop_orientation[&face.loops[0]].flipped)
            .collect::<Vec<_>>();
        assert_ne!(flips[0], flips[1]);
    }
}
