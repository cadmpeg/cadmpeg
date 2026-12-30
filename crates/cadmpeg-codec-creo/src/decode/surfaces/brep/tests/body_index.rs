// SPDX-License-Identifier: Apache-2.0

use crate::test_support::positional_cylinder_frame;
use std::collections::{BTreeMap, BTreeSet};

use super::super::NeutralShellSpec;
use crate::surface::owners::{SurfaceOwner, SurfaceRowOwner};
use crate::topology::FaceComponent;

fn feature_four_plane_row(id: u32, offset: usize) -> crate::surface::SurfaceRow {
    crate::test_support::surface_row(id, crate::surface::SurfaceKind::Plane, 4, offset)
}

fn push_owned_planes(
    scan: &mut crate::container::ContainerScan<'_>,
    owners: &[(u32, SurfaceOwner)],
) {
    for (index, &(surface_id, owner)) in owners.iter().enumerate() {
        scan.surfaces
            .rows
            .push(feature_four_plane_row(surface_id, index));
        scan.surfaces.row_owners.push(SurfaceRowOwner {
            surface_id,
            owner,
            offset: index,
        });
    }
}

fn datum_cylinder(id: u32) -> crate::datum::DatumCylinder {
    crate::datum::DatumCylinder {
        id,
        feature_id: 4,
        reversed: false,
        frame: positional_cylinder_frame(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            1.0,
            Some(1.0),
        ),
        offset_in_payload: 0,
    }
}

fn shell(faces: &[u32]) -> NeutralShellSpec {
    super::wire_shell(faces, &[])
}

fn body_plane_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    push_owned_planes(&mut scan, &[(1, SurfaceOwner::Body(368))]);
    scan
}

fn nonvisible_plane_row(id: u32) -> crate::surface::SurfaceRow {
    crate::surface::SurfaceRow {
        boundary_type: crate::surface::BoundaryType::CodeF6,
        ..feature_four_plane_row(id, 1)
    }
}

fn push_single_edge_loop(
    scan: &mut crate::container::ContainerScan<'_>,
    face_id: u32,
    curve_id: u32,
    side: crate::topology::Side,
) {
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(face_id),
        vec![crate::topology::HalfEdgeId { curve_id, side }],
    ));
}

#[test]
fn compact_frame_component_retains_proved_faces_and_reports_missing_faces() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.topology.face_components.push(
        crate::topology::FaceComponent::new_for_test(vec![5, 6], vec![10])
            .expect("connected source component"),
    );
    let faces = BTreeMap::from([(5, Vec::new())]);
    let mut losses = Vec::new();
    super::super::report_incomplete_compact_frame_components(&scan, &faces, &mut losses);
    assert!(faces.contains_key(&5));
    scan.planes
        .local_systems
        .push(crate::surface::PlaneLocalSystem {
            surface_id: 5,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 4.0, 8.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::CompactRotation),
            classification: crate::surface::LocalSystemClassification::Simple,
            row_offset: 0,
            offset: 0,
        });
    let complete = BTreeMap::from([(5, Vec::new()), (6, Vec::new())]);
    super::super::report_incomplete_compact_frame_components(&scan, &complete, &mut losses);
    assert_eq!(complete.len(), 2);
    assert!(losses.is_empty());
    super::super::report_incomplete_compact_frame_components(&scan, &faces, &mut losses);
    assert!(faces.contains_key(&5));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::BrepCompactFrameComponentUnresolved.kind()
    );
}

#[test]
fn surface_owners_group_components_and_leave_unowned_ones_native() {
    let grouping = |owners: &[(u32, SurfaceOwner)], selected: usize| {
        let mut scan = crate::test_support::empty_container_scan();
        scan.framing.layout = crate::container::Layout::Nd;
        push_owned_planes(&mut scan, owners);
        let components = [
            crate::topology::FaceComponent::new_for_test(vec![1, 2], vec![10, 11])
                .expect("owned component"),
            crate::topology::FaceComponent::new_for_test(vec![5, 6], vec![20])
                .expect("unowned component"),
            crate::topology::FaceComponent::new_for_test(vec![7], vec![30])
                .expect("unowned empty component"),
        ];
        let admitted: Vec<_> = components.iter().collect();
        let specs = [
            shell(&[1, 2]),
            NeutralShellSpec {
                faces: vec![5.into()],
                wire_curves: BTreeSet::from([20]),
            },
            NeutralShellSpec {
                faces: Vec::new(),
                wire_curves: BTreeSet::new(),
            },
        ];
        super::super::surface_owned_body_components(
            &scan,
            &admitted,
            &specs,
            Some(selected),
            &BTreeSet::new(),
        )
    };
    let body = SurfaceOwner::Body(368);
    let grouped = grouping(&[(1, body), (2, body)], 4).expect("one owning body");
    assert_eq!(grouped.bodies, vec![shell(&[1, 2])]);
    assert_eq!(grouped.unowned_faces, vec![5]);
    assert!(grouped.non_body_faces.is_empty());
    let losses: Vec<_> = grouped.native_face_losses().collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::TopologyUnownedComponent.kind()
    );
    assert!(losses[0].message.contains("source face 5 "));
    assert_eq!(grouped.owned_curves, BTreeSet::from([10, 11]));
    assert!(grouping(&[(1, body), (2, body)], 0).is_none());
    assert!(grouping(&[(1, body)], 4).is_none());
    assert!(grouping(&[(1, body), (2, SurfaceOwner::Body(425))], 4).is_none());
    assert!(grouping(&[(1, body), (2, SurfaceOwner::Quilt(808))], 4).is_none());
    assert!(grouping(&[(1, body), (2, SurfaceOwner::Unowned)], 4).is_none());
    let grouped =
        grouping(&[(1, body), (2, body), (5, body)], 4).expect("admitted faces group by body");
    assert_eq!(
        grouped.bodies,
        vec![NeutralShellSpec {
            faces: vec![1.into(), 2.into(), 5.into()],
            wire_curves: BTreeSet::from([20]),
        }]
    );
    assert_eq!(grouped.owned_curves, BTreeSet::from([10, 11, 20]));
}

#[test]
fn owner_grouping_uses_admitted_faces_and_skips_datum_and_nonvisible_faces() {
    let mut scan = body_plane_scan();
    scan.surfaces.nonvisible_rows.push(nonvisible_plane_row(4));
    scan.planes.datum_cylinders.push(datum_cylinder(2));
    for (face_id, curve_id) in [(1, 10), (2, 12), (4, 13)] {
        push_single_edge_loop(&mut scan, face_id, curve_id, crate::topology::Side::One);
    }
    let component = FaceComponent::new_for_test(vec![1, 2, 3, 4], vec![10, 11, 12, 13])
        .expect("partial component");
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &[&component],
        &[super::wire_shell(&[1, 2, 4], &[10, 11, 12, 13])],
        Some(1),
        &BTreeSet::new(),
    )
    .expect("body component with datum and non-visible carrier faces and a rejected face");
    assert_eq!(grouped.bodies, [super::wire_shell(&[1], &[10, 11])]);
    assert_eq!(grouped.non_body_faces, vec![2, 4]);
    assert_eq!(grouped.owned_curves, BTreeSet::from([10, 11]));
    assert_eq!(grouped.native_face_losses().count(), 2);
}

#[test]
fn owner_grouping_keeps_carrier_faces_connected_to_the_body() {
    let mut scan = body_plane_scan();
    scan.surfaces.nonvisible_rows.push(nonvisible_plane_row(2));
    for (face_id, curve_id, side) in [
        (1, 10, crate::topology::Side::Zero),
        (2, 10, crate::topology::Side::One),
    ] {
        push_single_edge_loop(&mut scan, face_id, curve_id, side);
    }
    let component = FaceComponent::new_for_test(vec![1, 2], vec![10, 11]).expect("mixed component");
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &[&component],
        &[super::wire_shell(&[1, 2], &[10, 11])],
        Some(1),
        &BTreeSet::new(),
    )
    .expect("carrier face connected to the body shell");
    assert_eq!(grouped.bodies, [super::wire_shell(&[1, 2], &[10, 11])]);
    assert!(grouped.non_body_faces.is_empty());
    assert!(grouped.native_face_losses().next().is_none());
}

#[test]
fn owner_grouping_leaves_a_separate_quilt_component_native() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    push_owned_planes(
        &mut scan,
        &[(1, SurfaceOwner::Body(368)), (2, SurfaceOwner::Quilt(808))],
    );
    let components = [
        FaceComponent::new_for_test(vec![1], vec![10]).expect("body component"),
        FaceComponent::new_for_test(vec![2], vec![20]).expect("quilt component"),
    ];
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &[&components[0], &components[1]],
        &[shell(&[1]), shell(&[2])],
        Some(1),
        &BTreeSet::new(),
    )
    .expect("body component grouped independently of the quilt component");
    assert_eq!(grouped.bodies, [shell(&[1])]);
    assert!(grouped.unowned_faces.is_empty());
    assert_eq!(grouped.non_body_faces, vec![2]);
    let losses: Vec<_> = grouped.native_face_losses().collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::TopologyNonBodyComponent.kind()
    );
    assert!(losses[0].message.contains("source face 2 "));
}

#[test]
fn owner_grouping_skips_previously_excluded_null_owned_faces() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    push_owned_planes(
        &mut scan,
        &[(1, SurfaceOwner::Body(368)), (2, SurfaceOwner::Unowned)],
    );
    let component =
        FaceComponent::new_for_test(vec![1, 2], vec![10, 11]).expect("mixed-owner component");
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &[&component],
        &[NeutralShellSpec {
            faces: vec![super::super::FaceRegionKey {
                source: 1,
                outer: None,
            }],
            wire_curves: BTreeSet::from([10]),
        }],
        Some(1),
        &[2].into(),
    )
    .expect("body-owned component after null-owned face removal");
    assert_eq!(
        grouped.bodies,
        [NeutralShellSpec {
            faces: vec![super::super::FaceRegionKey {
                source: 1,
                outer: None,
            }],
            wire_curves: BTreeSet::from([10]),
        }]
    );
}

#[test]
fn explicit_null_owners_join_visible_rows_by_identifier_and_offset() {
    let mut scan = crate::test_support::empty_container_scan();
    for (id, offset) in [(1, 10), (2, 20), (3, 30), (3, 31), (4, 40), (5, 50)] {
        scan.surfaces.rows.push(feature_four_plane_row(id, offset));
    }
    for (id, offset, owner) in [
        (1, 10, SurfaceOwner::Unowned),
        (2, 21, SurfaceOwner::Unowned),
        (3, 30, SurfaceOwner::Unowned),
        (3, 31, SurfaceOwner::Unowned),
        (4, 40, SurfaceOwner::Body(368)),
    ] {
        scan.surfaces.row_owners.push(SurfaceRowOwner {
            surface_id: id,
            owner,
            offset,
        });
    }
    assert_eq!(
        super::super::explicit_unowned_faces(&scan, &[1, 2, 3, 4, 5].into()),
        [1].into()
    );
}

#[test]
fn null_owned_faces_and_their_exclusive_curves_leave_body_topology() {
    let mut scan = crate::test_support::empty_container_scan();
    let loops = (1..=4)
        .map(|face| {
            crate::test_support::closed_loop(
                std::num::NonZeroU32::new(face),
                vec![crate::topology::HalfEdgeId {
                    curve_id: face + 9,
                    side: crate::topology::Side::Zero,
                }],
            )
        })
        .collect::<Vec<_>>();
    push_owned_planes(
        &mut scan,
        &[
            (1, SurfaceOwner::Body(368)),
            (2, SurfaceOwner::Unowned),
            (3, SurfaceOwner::Quilt(808)),
            (4, SurfaceOwner::Unowned),
        ],
    );
    let components = [
        FaceComponent::new_for_test(vec![1, 2, 3], vec![10, 11, 12])
            .expect("mixed native component"),
        FaceComponent::new_for_test(vec![4], vec![13]).expect("unowned-only component"),
    ];
    let mut admitted: Vec<_> = components.iter().collect();
    let mut eligible_faces = loops
        .iter()
        .zip(1_u32..)
        .map(|(lp, face_id)| (face_id, vec![lp]))
        .collect();
    let mut face_regions = BTreeMap::from([(2, vec![vec![&loops[1]]]), (4, vec![vec![&loops[3]]])]);
    let mut losses = Vec::new();
    let super::super::ExcludedFaces {
        faces: unowned_faces,
        loop_curves: unowned_loop_curves,
        body_loop_curves,
        ..
    } = super::super::exclude_explicit_unowned_faces(
        &scan,
        &mut eligible_faces,
        &mut face_regions,
        &mut losses,
    );
    assert_eq!(unowned_faces, BTreeSet::from([2, 4]));
    assert_eq!(eligible_faces.keys().copied().collect::<Vec<_>>(), [1, 3]);
    assert!(face_regions.is_empty());
    assert_eq!(unowned_loop_curves, BTreeSet::from([11, 13]));
    assert_eq!(body_loop_curves, BTreeSet::from([10, 12]));
    assert_eq!(losses.len(), 2);
    assert!(losses.iter().all(|loss| {
        loss.code == crate::loss::CreoLossCode::TopologyExplicitUnownedSurface.kind()
    }));
    let face = |source| super::super::FaceRegionKey {
        source,
        outer: None,
    };
    let mut specs = vec![
        NeutralShellSpec {
            faces: vec![face(1), face(3)],
            wire_curves: BTreeSet::from([10, 11, 12, 13]),
        },
        NeutralShellSpec {
            faces: Vec::new(),
            wire_curves: BTreeSet::from([13]),
        },
    ];
    let mut curves = BTreeSet::from([10, 11, 12, 13]);
    let curve_faces = BTreeMap::from([(10, [2, 2]), (11, [1, 2]), (12, [1, 0]), (13, [4, 4])]);
    super::super::retain_body_topology(
        &mut admitted,
        &mut specs,
        &mut curves,
        &curve_faces,
        &unowned_loop_curves,
        &body_loop_curves,
        &unowned_faces,
    );
    assert_eq!(specs.len(), 1);
    assert_eq!(
        specs,
        [NeutralShellSpec {
            faces: vec![face(1), face(3)],
            wire_curves: BTreeSet::from([10, 12])
        }]
    );
    assert_eq!(curves, BTreeSet::from([10, 12]));
}

#[test]
fn explicit_unowned_component_keeps_distinct_wires_and_unresolved_components() {
    let components = [
        FaceComponent::new_for_test(vec![1], vec![10]).expect("owned component"),
        FaceComponent::new_for_test(vec![2], vec![20]).expect("unowned wire component"),
        FaceComponent::new_for_test(vec![3], vec![30]).expect("unresolved component"),
    ];
    let mut admitted: Vec<_> = components.iter().collect();
    let mut specs = vec![
        NeutralShellSpec {
            faces: vec![super::super::FaceRegionKey {
                source: 1,
                outer: None,
            }],
            wire_curves: BTreeSet::new(),
        },
        NeutralShellSpec {
            faces: Vec::new(),
            wire_curves: BTreeSet::from([20]),
        },
        NeutralShellSpec {
            faces: Vec::new(),
            wire_curves: BTreeSet::new(),
        },
    ];
    let mut curves = BTreeSet::from([20]);
    super::super::retain_body_topology(
        &mut admitted,
        &mut specs,
        &mut curves,
        &BTreeMap::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[2].into(),
    );
    assert_eq!(admitted.len(), 3);
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[1].wire_curves, BTreeSet::from([20]));
    assert!(specs[2].faces.is_empty());
    assert!(specs[2].wire_curves.is_empty());
    assert_eq!(curves, BTreeSet::from([20]));
}

#[test]
fn a_retained_body_loop_keeps_its_curve_when_owner_sides_are_null() {
    let mut specs = vec![NeutralShellSpec {
        faces: vec![super::super::FaceRegionKey {
            source: 1,
            outer: None,
        }],
        wire_curves: BTreeSet::new(),
    }];
    let mut curves = BTreeSet::from([10]);
    let component =
        crate::topology::FaceComponent::new_for_test(vec![1, 2], vec![10]).expect("face component");
    let mut admitted = vec![&component];
    super::super::retain_body_topology(
        &mut admitted,
        &mut specs,
        &mut curves,
        &BTreeMap::from([(10, [2, 2])]),
        &[10].into(),
        &[10].into(),
        &[2].into(),
    );
    assert_eq!(curves, BTreeSet::from([10]));
    assert_eq!(specs[0].faces.len(), 1);
}

#[test]
fn an_unowned_loop_removes_its_curve_when_side_incidence_is_missing() {
    let mut specs = vec![NeutralShellSpec {
        faces: vec![super::super::FaceRegionKey {
            source: 1,
            outer: None,
        }],
        wire_curves: BTreeSet::from([10]),
    }];
    let mut curves = BTreeSet::from([10]);
    let component =
        crate::topology::FaceComponent::new_for_test(vec![1, 2], vec![10]).expect("face component");
    let mut admitted = vec![&component];
    super::super::retain_body_topology(
        &mut admitted,
        &mut specs,
        &mut curves,
        &BTreeMap::new(),
        &[10].into(),
        &BTreeSet::new(),
        &[2].into(),
    );
    assert!(specs[0].wire_curves.is_empty());
    assert!(curves.is_empty());
}

#[test]
fn owner_grouping_keeps_visible_body_face_sharing_active_datum_id() {
    let mut scan = body_plane_scan();
    scan.planes
        .datum_cylinders
        .extend([1, 2].map(datum_cylinder));
    let component =
        FaceComponent::new_for_test(vec![1, 2, 3], vec![10, 11, 12]).expect("component");
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &[&component],
        &[shell(&[1, 2])],
        Some(1),
        &BTreeSet::new(),
    )
    .expect("visible body face owns the component");
    assert_eq!(grouped.bodies, [shell(&[1])]);
    assert_eq!(grouped.non_body_faces, vec![2]);
}

#[test]
fn construction_planes_are_ineligible_face_references_even_in_nd_layout() {
    use super::super::is_neutral_face_reference;
    use crate::decode::surfaces::NativeSurfaceNamespaces;
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.surfaces
        .nonvisible_rows
        .push(feature_four_plane_row(41, 0));
    let plane = crate::datum::DatumPlane::new(crate::axis::Axis::Z, 5.0).expect("plane");
    scan.planes.datums.push(
        crate::datum::DatumPlaneRecord::new(42, 4, plane, 5.0, [[None; 2]; 2], 0)
            .expect("datum outline"),
    );
    let namespaces = NativeSurfaceNamespaces::new(&scan);
    for id in [41, 42] {
        assert!(!is_neutral_face_reference(&scan, &namespaces, id));
    }
    scan.surfaces
        .rows
        .extend([feature_four_plane_row(41, 1), feature_four_plane_row(42, 2)]);
    let namespaces = NativeSurfaceNamespaces::new(&scan);
    for id in [41, 42] {
        assert!(is_neutral_face_reference(&scan, &namespaces, id));
    }
}

/// An `ActDatums` boundary plane of feature 4 with a complete frame, followed by
/// the visible surface `next_surface`.
fn boundary_plane(id: u32, next_surface: u32) -> crate::datum::boundary_planes::BoundaryPlane {
    let row = crate::surface::SurfaceRow {
        next_surface,
        ..feature_four_plane_row(id, 0)
    };
    crate::datum::boundary_planes::BoundaryPlane {
        parameter: crate::surface::SurfaceParameterRecord {
            surface_id: id,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Plane,
            ),
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            offset: row.offset,
            body_offset: row.offset,
        },
        local_system: Some(crate::surface::PlaneLocalSystem {
            surface_id: id,
            body: Vec::new(),
            slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0].map(Some),
            layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
            classification: crate::surface::LocalSystemClassification::Unclassified,
            row_offset: row.offset,
            offset: row.offset,
        }),
        row,
        admitted: false,
    }
}

#[test]
fn a_boundary_plane_of_the_material_chain_is_a_face_reference() {
    use super::super::is_neutral_face_reference;
    use crate::decode::surfaces::NativeSurfaceNamespaces;
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.surfaces.rows.push(feature_four_plane_row(50, 1));
    // Surface 99 has no visible row, so plane 42 continues no material chain.
    scan.planes
        .datum_boundary_planes
        .extend([boundary_plane(41, 50), boundary_plane(42, 99)]);
    crate::datum::boundary_planes::BoundaryPlane::mark_admitted(
        &mut scan.planes.datum_boundary_planes,
        &scan.surfaces.rows,
        &scan.surfaces.nonvisible_rows,
        &scan.planes.datum_cylinders,
    );
    let namespaces = NativeSurfaceNamespaces::new(&scan);
    assert!(is_neutral_face_reference(&scan, &namespaces, 41));
    assert!(!is_neutral_face_reference(&scan, &namespaces, 42));
}

#[test]
fn wire_only_components_use_body_rows_and_refuse_conflicting_bodies() {
    let component = FaceComponent::new_for_test(vec![1, 2, 3], vec![10]).expect("wire component");
    let admitted = vec![&component];
    let specs = [NeutralShellSpec {
        faces: Vec::new(),
        wire_curves: BTreeSet::from([10]),
    }];
    let geomlists = b"\xe0\x01frst_geom_ptr\0\x01\xe0\x01first_quilt_ptr\0\x46".to_vec();
    let geometry = b"\xe0\x00srf_array\0\xf8\x02\
\xe3\x01\x22\x04\x01\x00\x00\xe3\x02\xe1\
\xe3\x02\x22\x05\x01\x00\x00\xe3\x02\xe1\
\xe0\x00qlt_array\0\xf3\xf8\x01\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0\x02\
\xe0\x01used_by_feat_id\0\xf6\xe0\x01next_quilt_ptr\0\x00"
        .to_vec();
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "test",
        &[("Geomlists", geomlists), ("ND:0:VisibGeom:0", geometry)],
    ));
    assert_eq!(scan.framing.solid_geometry_root, Some(1));
    let grouped = super::super::surface_owned_body_components(
        &scan,
        &admitted,
        &specs,
        Some(1),
        &BTreeSet::new(),
    )
    .expect("one body owns wires");
    assert_eq!(grouped.bodies, specs);
    assert_eq!(grouped.owned_curves, BTreeSet::from([10]));
    push_owned_planes(&mut scan, &[(3, SurfaceOwner::Body(425))]);
    assert!(super::super::surface_owned_body_components(
        &scan,
        &admitted,
        &specs,
        Some(1),
        &BTreeSet::new()
    )
    .is_none());
    let faces = [shell(&[1, 2])];
    assert!(super::super::surface_owned_body_components(
        &scan,
        &admitted,
        &faces,
        Some(1),
        &BTreeSet::new()
    )
    .is_none());
}

#[test]
fn inferred_exclusions_charge_once_and_stated_owners_charge_no_assumption() {
    for inferred in [false, true] {
        let mut scan = body_plane_scan();
        scan.framing.solid_geometry_root = inferred.then_some(1);
        push_owned_planes(
            &mut scan,
            &[(2, SurfaceOwner::Unowned), (3, SurfaceOwner::Quilt(808))],
        );
        scan.surfaces.quilt_geometry_ids.insert(3);
        let mut faces = BTreeMap::from([(1, Vec::new()), (2, Vec::new()), (3, Vec::new())]);
        let mut losses = Vec::new();
        let excluded = super::super::exclude_explicit_unowned_faces(
            &scan,
            &mut faces,
            &mut BTreeMap::new(),
            &mut losses,
        );
        assert_eq!(excluded.faces, BTreeSet::from([2, 3]));
        assert_eq!(faces.keys().copied().collect::<Vec<_>>(), [1]);
        let count = |code: crate::loss::CreoLossCode| {
            losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count()
        };
        assert_eq!(
            count(crate::loss::CreoLossCode::TopologyRowOwnersInferred),
            if inferred { 2 } else { 0 }
        );
        assert_eq!(
            count(crate::loss::CreoLossCode::TopologyExplicitUnownedSurface),
            usize::from(!inferred)
        );
        assert_eq!(
            super::super::inferred_owner_loss(&scan, 1).map(|loss| loss.code),
            inferred.then(|| crate::loss::CreoLossCode::TopologyRowOwnersInferred.kind())
        );
        assert!(super::super::inferred_owner_loss(&scan, 99).is_none());
    }
}
