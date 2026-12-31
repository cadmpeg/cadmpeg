// SPDX-License-Identifier: Apache-2.0

use crate::test_support::cylinder_geometry;
use crate::test_support::model_surface;
use std::collections::BTreeMap;

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::pmi::PmiTarget;

use super::{dimension_targets_by_slot, DimensionTarget};

fn face(id: &str) -> PmiTarget {
    PmiTarget::Face {
        face: FaceId::try_from(format!("creo:visibgeom:face#{id}")).expect("face id"),
    }
}

fn target(faces: &[&str]) -> DimensionTarget {
    DimensionTarget {
        faces: faces.iter().map(|id| face(id)).collect(),
        from_edges: false,
        inferred_surface_faces: true,
    }
}

fn edge_target(id: &str) -> PmiTarget {
    PmiTarget::Edge {
        edge: cadmpeg_ir::ids::EdgeId::try_from(format!("creo:visibgeom:edge#{id}"))
            .expect("edge id"),
    }
}

#[test]
fn slot_targets_need_agreement_across_sections() {
    let targets = BTreeMap::from([
        (("BasFullData", 417), target(&["506"])),
        (("FullMData", 417), target(&["506"])),
        (("BasFullData", 418), target(&["1"])),
        (("FullMData", 418), target(&["2"])),
    ]);
    let by_slot = dimension_targets_by_slot(&targets);
    assert_eq!(by_slot.get(&417), Some(&vec![face("506")]));
    assert_eq!(by_slot.get(&418), None);
}

#[test]
fn stacked_frames_resolve_forward_chains_but_not_cycles_or_ambiguous_slots() {
    use super::ToleranceTarget;
    let owners = BTreeMap::from([
        (10, Some((1, 219))),
        (11, Some((2, 219))),
        (12, Some((3, 219))),
        (13, None),
        (14, Some((5, 219))),
        (15, Some((6, 219))),
    ]);
    let stacked = BTreeMap::from([
        ((1, 219), 11),
        ((2, 219), 12),
        ((4, 219), 13),
        ((5, 219), 15),
        ((6, 219), 14),
        ((7, 219), 99),
    ]);
    let mut targets = BTreeMap::from([((3, 219), ToleranceTarget::Surface(face("8")))]);
    super::resolve_stacked(&owners, &stacked, &mut targets);
    for owner in [(1, 219), (2, 219), (3, 219)] {
        assert_eq!(
            targets.get(&owner).map(ToleranceTarget::faces),
            Some(vec![face("8")])
        );
    }
    assert!(matches!(
        targets.get(&(1, 219)),
        Some(ToleranceTarget::Stacked { slot: 11, .. })
    ));
    assert!(matches!(
        targets.get(&(3, 219)),
        Some(ToleranceTarget::Surface(_))
    ));
    for owner in [(4, 219), (5, 219), (6, 219), (7, 219)] {
        assert!(!targets.contains_key(&owner));
    }
}

fn edge_ir(edges: &[(u32, &[u32])]) -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
    use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Loop, LoopBoundary, LoopRing, Sense};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut rings = BTreeMap::<u32, Vec<CoedgeId>>::new();
    for (edge, faces) in edges {
        let edge_id = EdgeId::try_from(format!("creo:visibgeom:edge#{edge}")).expect("edge id");
        ir.geometry
            .edges
            .push(Edge::new(edge_id.clone(), EdgeCarrier::Free));
        for face in *faces {
            let coedge = CoedgeId::try_from(format!("creo:visibgeom:coedge#{edge}:{face}"))
                .expect("coedge id");
            let owner_loop =
                LoopId::try_from(format!("creo:visibgeom:loop#{face}")).expect("loop id");
            ir.geometry.coedges.push(Coedge::new(
                coedge.clone(),
                owner_loop,
                edge_id.clone(),
                coedge.clone(),
                Sense::Forward,
            ));
            rings.entry(*face).or_default().push(coedge);
        }
    }
    for (face, coedges) in rings {
        ir.geometry.loops.push(Loop {
            id: LoopId::try_from(format!("creo:visibgeom:loop#{face}")).expect("loop id"),
            face: FaceId::try_from(format!("creo:visibgeom:face#{face}")).expect("face id"),
            boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("loop ring")),
        });
    }
    ir
}

#[test]
fn two_edge_links_select_each_edge_face_the_other_edge_does_not_bound() {
    let ir = edge_ir(&[(1, &[10, 11]), (2, &[10, 12])]);
    let target = super::resolve_dimension(
        &[(1, 1), (1, 2)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    )
    .0
    .expect("edge target");
    assert!(target.from_edges);
    assert_eq!(target.faces, vec![face("11"), face("12")]);
}

#[track_caller]
fn assert_no_dimension_target(edges: &[(u32, &[u32])], links: &[(u32, u32)]) {
    let ir = edge_ir(edges);
    let resolved = super::resolve_dimension(
        links,
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    );
    assert!(resolved.0.is_none());
}

#[test]
fn an_edge_with_two_unshared_faces_selects_no_target() {
    assert_no_dimension_target(&[(1, &[10, 11, 14]), (2, &[10, 12])], &[(1, 1), (1, 2)]);
}

#[test]
fn one_edge_linked_twice_selects_the_edge_directly() {
    let ir = edge_ir(&[(1, &[10, 11])]);
    let target = super::resolve_dimension(
        &[(1, 1), (1, 1)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    )
    .0
    .expect("direct edge target");
    assert!(!target.from_edges);
    assert!(!target.inferred_surface_faces);
    assert_eq!(target.faces, vec![edge_target("1")]);
    assert_no_dimension_target(&[], &[(1, 1), (1, 1)]);
}

#[test]
fn two_disjoint_edges_select_both_edges_directly() {
    let ir = edge_ir(&[(1, &[10, 11]), (2, &[12, 13])]);
    let target = super::resolve_dimension(
        &[(1, 1), (1, 2)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    )
    .0
    .expect("direct edge pair target");
    assert!(!target.from_edges);
    assert!(!target.inferred_surface_faces);
    assert_eq!(target.faces, vec![edge_target("1"), edge_target("2")]);
}

#[test]
fn a_single_surface_link_selects_its_visible_faces() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#7", 0.0));
    visible_face(&mut ir, "7", "creo:visibgeom:surface#7");
    let target = super::resolve_dimension(
        &[(0x25, 7)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    )
    .0
    .expect("single surface target");
    assert!(!target.from_edges);
    assert!(target.inferred_surface_faces);
    assert_eq!(target.faces, vec![face("7")]);
}

#[test]
fn mixed_surface_and_edge_links_preserve_order_and_require_both() {
    let mut ir = edge_ir(&[(2, &[10, 11])]);
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#7", 0.0));
    visible_face(&mut ir, "7", "creo:visibgeom:surface#7");
    let index = super::TargetIndex::new(&ir.geometry);
    let surf_first = super::resolve_dimension(&[(0x25, 7), (1, 2)], &index, "Dimension 219:1")
        .0
        .expect("surface then edge");
    assert!(surf_first.inferred_surface_faces);
    assert!(!surf_first.from_edges);
    assert_eq!(surf_first.faces, vec![face("7"), edge_target("2")]);

    let edge_first = super::resolve_dimension(&[(1, 2), (0x25, 7)], &index, "Dimension 219:1")
        .0
        .expect("edge then surface");
    assert_eq!(edge_first.faces, vec![edge_target("2"), face("7")]);

    // Missing edge or missing surface yields no partial target.
    assert!(
        super::resolve_dimension(&[(0x25, 7), (1, 99)], &index, "Dimension 219:1")
            .0
            .is_none()
    );
    assert!(
        super::resolve_dimension(&[(0x25, 99), (1, 2)], &index, "Dimension 219:1")
            .0
            .is_none()
    );
}

pub(in super::super) fn cylinder_surface(id: &str, center_x: f64) -> cadmpeg_ir::geometry::Surface {
    cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::try_from(id.to_owned()).expect("surface id"),
        ..model_surface(
            0,
            cylinder_geometry([center_x, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 17.5),
        )
    }
}

pub(in super::super) fn visible_face(
    ir: &mut cadmpeg_ir::document::CadIr,
    face_id: &str,
    surface: &str,
) {
    use cadmpeg_ir::ids::{ShellId, SurfaceId};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    ir.geometry.faces.push(Face::new(
        FaceId::try_from(format!("creo:visibgeom:face#{face_id}")).expect("face id"),
        ShellId::try_from("creo:visibgeom:shell#1".to_owned()).expect("shell id"),
        SurfaceId::try_from(surface.to_owned()).expect("surface id"),
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));
}

#[test]
fn a_datum_cylinder_link_selects_the_visible_faces_on_its_carrier() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:actdatums:surface#7", 0.0));
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#8", 0.0));
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#9", 50.0));
    visible_face(&mut ir, "8", "creo:visibgeom:surface#8");
    visible_face(&mut ir, "9", "creo:visibgeom:surface#9");
    let target = super::resolve_dimension(
        &[(0x25, 7), (0x25, 7)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    )
    .0
    .expect("target");
    assert_eq!(target.faces, vec![face("8")]);
}

#[test]
fn a_link_that_names_a_visible_and_a_datum_surface_selects_no_target() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:actdatums:surface#7", 0.0));
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#7", 50.0));
    visible_face(&mut ir, "7", "creo:visibgeom:surface#7");
    let (target, notes) = super::resolve_dimension(
        &[(0x25, 7), (0x25, 7)],
        &super::TargetIndex::new(&ir.geometry),
        "Dimension 219:1",
    );
    assert!(target.is_none());
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        crate::loss::CreoLossCode::PmiTargetNamespaceAmbiguous.kind()
    );
}

fn tolerance_surface_ir(datum: bool) -> cadmpeg_ir::document::CadIr {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    if datum {
        ir.geometry
            .surfaces
            .push(cylinder_surface("creo:actdatums:surface#7", 0.0));
    }
    ir.geometry
        .surfaces
        .push(cylinder_surface("creo:visibgeom:surface#7", 50.0));
    visible_face(&mut ir, "7", "creo:visibgeom:surface#7");
    ir
}

#[test]
fn a_tolerance_link_that_names_both_sections_keeps_the_visible_face_and_charges_the_loss() {
    let (target, note) = super::attached_face(
        &super::TargetIndex::new(&tolerance_surface_ir(true).geometry),
        7,
        || "Geometric tolerance 219:3900".to_owned(),
    );
    assert_eq!(target, Some(face("7")));
    assert_eq!(
        note.expect("ambiguity note").code,
        crate::loss::CreoLossCode::PmiTargetNamespaceAmbiguous.kind()
    );
}

#[test]
fn a_tolerance_link_that_names_both_sections_without_a_unique_face_is_withheld() {
    let mut ir = tolerance_surface_ir(true);
    visible_face(&mut ir, "8", "creo:visibgeom:surface#7");
    let (target, note) = super::attached_face(&super::TargetIndex::new(&ir.geometry), 7, || {
        "Geometric tolerance 219:3900".to_owned()
    });
    assert!(target.is_none());
    assert_eq!(
        note.expect("ambiguity note").code,
        crate::loss::CreoLossCode::PmiTargetNamespaceAmbiguous.kind()
    );
}
