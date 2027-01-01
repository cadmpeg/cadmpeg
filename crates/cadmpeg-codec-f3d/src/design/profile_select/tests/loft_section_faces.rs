// SPDX-License-Identifier: Apache-2.0
//! Loft sections whose selection names a curve that is construction geometry
//! now, and the end face that the Loft adds in the plane of the section.

use super::super::{
    bind_loft_and_revolve_sketch_selections, BoundSketchSelections, EntitySelectionPathResolution,
    ProfileGeometryWork, SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, STREAM};
use super::loop_selection;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    history, history_scope, linked_state, plane_faces, plane_faces_from, PlaneFace,
};
use crate::test_support::multiple_profiles::fixture_with_member_ring;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalPlane, AsmHistoricalRelation,
    AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignLoftConstruction, DesignStoredFlag,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::BTreeSet;

/// The left side of the picked rectangle, construction geometry now.
const LEFT: usize = 3;

/// The rectangle with its left side moved out: the Sketch curves 1 to 3 and 5
/// to 7.
const WIDER: [(f64, f64); 4] = [(-1.0, 0.0), (4.0, 0.0), (4.0, 3.0), (-1.0, 3.0)];
const PICKED: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
/// The square of the Sketch curves 8 to 11.
const BESIDE: [(f64, f64); 4] = [(6.0, 0.0), (7.0, 0.0), (7.0, 1.0), (6.0, 1.0)];

struct Case {
    named: Vec<u64>,
    operation: DesignExtrudeOperation,
    before: Vec<PlaneFace>,
    after: Vec<PlaneFace>,
    solid_flag: Option<u8>,
    /// Whether side faces close the added body.
    closed: bool,
}

impl Default for Case {
    fn default() -> Self {
        Self {
            named: vec![1, 2, 3, 4],
            operation: DesignExtrudeOperation::NewBody,
            before: Vec::new(),
            after: vec![end(1, 0.0, &WIDER), end(2, 5.0, &BESIDE)],
            solid_flag: Some(1),
            closed: true,
        }
    }
}

/// Put all faces into one body. A closed body has one more face, upright on the
/// Sketch plane, that uses each edge a second time.
fn add_body(topology: &mut AsmHistoricalTopology, closed: bool) {
    const BODY: i64 = 90_000;
    const REGION: i64 = 90_001;
    const SHELL: i64 = 90_002;
    const SIDE: i64 = 90_003;
    const SURFACE: i64 = 90_004;
    const RING: i64 = 90_005;
    const FIRST_COEDGE: i64 = 91_000;
    let relation = |owner_ref: i64, member_refs: Vec<i64>| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    if closed {
        let edges = topology.edges.iter().copied().collect::<Vec<_>>();
        let uses = (FIRST_COEDGE..).zip(edges).collect::<Vec<_>>();
        topology.faces.push(SIDE);
        topology.surfaces.push(SURFACE);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: SIDE,
            carrier: SURFACE,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface: SURFACE,
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vector3::new(1.0, 0.0, 0.0),
        });
        topology.loops.push(RING);
        topology.face_loops.push(relation(SIDE, vec![RING]));
        topology.loop_coedges.push(relation(
            RING,
            uses.iter().map(|(coedge, _)| *coedge).collect(),
        ));
        for (coedge, edge) in uses {
            topology.coedges.push(coedge);
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: RING,
                edge,
                next: 0,
                previous: 0,
                radial_next: 0,
            });
        }
    }
    let faces = topology.faces.iter().copied().collect();
    topology.bodies.push(BODY);
    topology.regions.push(REGION);
    topology.shells.push(SHELL);
    topology.body_regions.push(relation(BODY, vec![REGION]));
    topology.region_shells.push(relation(REGION, vec![SHELL]));
    topology.shell_faces.push(relation(SHELL, faces));
}

fn end(face: i64, height: f64, ring: &[(f64, f64)]) -> PlaneFace {
    (face, height, vec![ring.to_vec()])
}

/// Bind the section from its member rings, or from a selection of curves.
fn bind(case: &Case, counted: bool) -> (BoundSketchSelections, Vec<SketchEntityId>) {
    let sides = |ring: [(f64, f64); 4]| (0..4).map(move |k| line(ring[k], ring[(k + 1) % 4]));
    let shapes = sides(PICKED)
        .chain([
            line((0.0, 3.0), (-1.0, 3.0)),
            line((-1.0, 3.0), (-1.0, 0.0)),
            line((-1.0, 0.0), (0.0, 0.0)),
        ])
        .chain(sides(BESIDE))
        .collect();
    let (placements, sketches, mut entities, curves) = sketch_of(shapes);
    entities[LEFT].construction = true;
    let (archive, _, headers, operands) = fixture_with_member_ring(&case.named, [0, 1, 1]);
    let mut groups = [profile_group(7, 9, 100)];
    let mut selection = loop_selection(100, 0, &case.named, true);
    selection.id = format!("{STREAM}:profile-100");
    selection.owner_text = super::coincident_losses::OWNER.to_string();
    let mut scope = history_scope(
        &format!("{STREAM}:scope#7"),
        DesignFeatureKind::Loft,
        7,
        Some(2),
        Some(1),
    );
    if let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() {
        *slot = Some(DesignLoftConstruction {
            operation: case.operation,
            operation_offset: 29,
            reference_target: None,
            // The group of record 9, and one unclosed entry.
            section_records: vec![8, 999],
            rail_groups: Vec::new(),
            closed_flag: None,
            solid_flag: case
                .solid_flag
                .map(|value| DesignStoredFlag { value, offset: 60 }),
            merge_flag: None,
            first_condition: None,
            last_condition: None,
        });
    }
    scope.unclosed_construction_operand_groups = vec![1000];
    let mut state = linked_state(2, Some(1));
    let mut added = plane_faces(&case.after);
    add_body(&mut added, case.closed);
    state.1 = Some(added);
    let mut previous = linked_state(1, None);
    previous.1 = Some(plane_faces_from(&case.before, 50_000));
    let histories = [history(
        "stream:history".into(),
        0,
        None,
        false,
        vec![state, previous],
    )];
    let selections = [selection];
    let resolution = SketchProfileResolution {
        entities: &operands,
        histories: &histories,
        paths: EntitySelectionPathResolution {
            profile_curves: if counted { &[] } else { &selections },
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let bound = with_scan(&archive, |scan| {
        let header_slice: &[cadmpeg_f3d_native::records::decal::DesignRecordHeader] =
            if counted { &headers } else { &[] };
        let header_index =
            crate::design::decode::operands::face_sources::indexed_operand_headers(header_slice);
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &header_index,
            &resolution,
            (std::slice::from_ref(&scope), &mut []),
        )
        .unwrap()
    });
    let ids = entities.iter().map(|entity| entity.id().clone()).collect();
    (bound, ids)
}

fn section(bound: &BoundSketchSelections) -> &PlanarProfileRef {
    let sections = bound.loft_sections.values().collect::<Vec<_>>();
    let [ProfileRef::Planar(section)] = sections.as_slice() else {
        panic!("one planar section: {sections:?} {:?}", bound.losses);
    };
    section
}

fn holds(bound: &BoundSketchSelections, code: F3dLossCode) -> bool {
    bound.losses.iter().any(|loss| loss.code == code.kind())
}

fn assert_native(case: &Case, forms: &[bool], reason: &str) {
    for counted in forms {
        let (bound, _) = bind(case, *counted);
        assert!(
            matches!(section(&bound), PlanarProfileRef::SketchSelection { .. }),
            "{reason}"
        );
        assert!(
            holds(&bound, F3dLossCode::FeatureProfileRegionUnresolved),
            "{reason}"
        );
        assert!(
            !holds(&bound, F3dLossCode::FeatureProfileAfterStateCapAssumed),
            "{reason}"
        );
    }
}

#[test]
fn the_end_face_of_a_loft_states_the_section_beside_a_construction_curve() {
    for (operation, named) in [
        (DesignExtrudeOperation::NewBody, vec![1, 2, 3, 4]),
        (DesignExtrudeOperation::Join, vec![1, 2, 3, 4, 5, 6, 7]),
    ] {
        for counted in [false, true] {
            let (bound, ids) = bind(
                &Case {
                    operation,
                    named: named.clone(),
                    ..Case::default()
                },
                counted,
            );
            let PlanarProfileRef::SketchRegions { regions, .. } = section(&bound) else {
                panic!("regions: {:?}", bound.losses);
            };
            let [region] = regions.as_slice() else {
                panic!("one region: {regions:?}");
            };
            let bounds = region
                .trimmed_uses()
                .map(|use_| &use_.entity)
                .collect::<BTreeSet<_>>();
            let expected = [0, 1, 2, 4, 5, 6].map(|index| &ids[index]);
            assert_eq!(bounds, BTreeSet::from(expected));
            assert!(holds(
                &bound,
                F3dLossCode::FeatureProfileAfterStateCapAssumed
            ));
            assert!(!holds(&bound, F3dLossCode::FeatureProfileRegionUnresolved));
        }
    }
}

#[test]
fn a_loft_that_makes_a_sheet_keeps_the_native_section() {
    for (solid_flag, closed, reason) in [
        (Some(0), true, "the flag names a surface body"),
        (None, false, "the added body is a sheet"),
        (
            Some(2),
            false,
            "the flag is not read and the body is a sheet",
        ),
    ] {
        let case = Case {
            solid_flag,
            closed,
            ..Case::default()
        };
        assert_native(&case, &[false, true], reason);
    }
}

#[test]
fn a_loft_without_a_solid_flag_is_read_when_its_body_is_closed() {
    let case = Case {
        solid_flag: None,
        ..Case::default()
    };
    for counted in [false, true] {
        let (bound, _) = bind(&case, counted);
        assert!(
            matches!(section(&bound), PlanarProfileRef::SketchRegions { .. }),
            "{:?}",
            bound.losses
        );
    }
}

/// Selected curves with a free end state an open section before the end face is
/// read, so two cases have member rings only.
#[test]
fn a_section_that_its_loft_does_not_show_stays_native() {
    let after = |faces: Vec<PlaneFace>| Case {
        after: faces,
        ..Case::default()
    };
    assert_native(
        &after(vec![end(1, 0.0, &PICKED)]),
        &[false, true],
        "the face has the side that no profile curve runs along",
    );
    assert_native(
        &after(vec![end(1, 1.0, &WIDER)]),
        &[false, true],
        "the face lies beside the Sketch plane",
    );
    assert_native(
        &after(vec![end(1, 0.0, &WIDER), end(2, 0.0, &BESIDE)]),
        &[false, true],
        "no named curve bounds the second face",
    );
    assert_native(
        &Case {
            named: vec![1, 2, 3, 4, 8],
            ..Case::default()
        },
        &[true],
        "a named curve bounds no part of the face",
    );
    assert_native(
        &Case {
            named: vec![4],
            ..Case::default()
        },
        &[true],
        "the selection names no profile curve",
    );
    assert_native(
        &Case {
            operation: DesignExtrudeOperation::Join,
            ..Case::default()
        },
        &[false, true],
        "the joined body can hide a part beyond a curve that is not named",
    );
    assert_native(
        &Case {
            operation: DesignExtrudeOperation::Cut,
            ..Case::default()
        },
        &[false, true],
        "a Cut adds no material",
    );
}
