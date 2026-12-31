// SPDX-License-Identifier: Apache-2.0
use super::transfer_resolved_revolution_breps;
use crate::decode::section::test_support::{carriers, entity, forward, section};
use crate::decode::section::SectionGeometry;
use crate::decode::source_carriers::SourceUnitCarriers;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::AnnotationBuilder;

type OutlineLine = ([f64; 2], [f64; 2]);

fn revolved_outline(
    lines: &[OutlineLine],
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    SourceUnitCarriers,
) {
    revolved_outlines(&[lines])
}

fn revolved_outlines(
    profiles: &[&[OutlineLine]],
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    SourceUnitCarriers,
) {
    revolved_section(profiles, None)
}

/// Feature 40 revolving a section of `profiles`, then of one closed circle with
/// this centre and radius, about the section axis.
fn revolved_section(
    profiles: &[&[OutlineLine]],
    circle: Option<([f64; 2], f64)>,
) -> (
    crate::container::ContainerScan<'static>,
    CadIr,
    SourceUnitCarriers,
) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(crate::test_support::axis_line_section_definition());
    crate::test_support::push_revolve_of_section_40(&mut scan);
    let sketch_id = SketchId::mint("creo:model:sketch#40".to_string()).expect("sketch id");
    let mut entities = Vec::new();
    let mut rings = Vec::new();
    for lines in profiles {
        let mut uses = Vec::new();
        for &(start, end) in *lines {
            let index = entities.len();
            let id = SketchEntityId::mint(format!("creo:featdefs:sketch_entity#40:{index}"))
                .expect("entity id");
            entities.push(entity(
                &id,
                SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                    .expect("line"),
            ));
            uses.push(forward(&id));
        }
        rings.push(uses);
    }
    if let Some(([u, v], radius)) = circle {
        let id = SketchEntityId::mint(format!("creo:featdefs:sketch_entity#40:{}", entities.len()))
            .expect("entity id");
        entities.push(entity(
            &id,
            SectionGeometry::circle(
                Point2::new(u, v),
                cadmpeg_ir::scalar::Length::new(radius).expect("radius"),
            )
            .expect("circle"),
        ));
        rings.push(vec![forward(&id)]);
    }
    let carriers = carriers(section(&sketch_id, entities, rings));
    (scan, CadIr::empty(), carriers)
}

fn transfer_breps(
    scan: &crate::container::ContainerScan<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    crate::decode::with_service_context(|ctx| {
        transfer_resolved_revolution_breps(
            ctx,
            scan,
            ir,
            &mut AnnotationBuilder::new(),
            losses,
            carriers,
        )
    })
}

#[test]
fn axis_endpoint_with_offset_neighbor_reports_boundary_rejection() {
    const JOIN_OFFSET: f64 = 5.0e-10;
    let (scan, mut ir, mut carriers) = revolved_outline(&[
        ([1.0, 0.0], [0.0, 0.0]),
        ([JOIN_OFFSET, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [1.0, 0.0]),
    ]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert!(ir.geometry.faces.is_empty());
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
    );
    assert!(losses[0].message.contains("boundary pcurve"));
}

#[test]
fn a_section_that_does_not_close_reports_the_body_that_is_not_made() {
    let (scan, mut ir, mut carriers) = revolved_outline(&[
        ([1.0, 0.0], [2.0, 0.0]),
        ([2.0, 0.0], [2.0, 1.0]),
        ([2.0, 1.0], [1.0, 0.5]),
    ]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("closed chain"));
}

fn square(low: f64, high: f64) -> [OutlineLine; 4] {
    let corners = [[low, low], [high, low], [high, high], [low, high]];
    [0, 1, 2, 3].map(|index| (corners[index], corners[(index + 1) % 4]))
}

#[test]
fn a_hole_of_the_section_revolves_into_a_void_shell() {
    let profiles = [square(1.0, 4.0), square(2.0, 3.0)];
    let (scan, mut ir, mut carriers) = revolved_outlines(&[&profiles[0], &profiles[1]]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 1, "losses: {losses:?}");
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 8);
    ir.finalize();
    // Both squares have their centre at radius 2.5.
    let volume = crate::test_support::face_sense_volume(&ir);
    let expected = 40.0 * std::f64::consts::PI;
    assert!((volume - expected).abs() < 1.0e-9, "volume {volume}");
}

#[test]
fn two_separate_profiles_report_the_body_that_is_not_made() {
    let profiles = [square(1.0, 2.0), square(3.0, 4.0)];
    let (scan, mut ir, mut carriers) = revolved_outlines(&[&profiles[0], &profiles[1]]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
    );
}

#[test]
fn a_ring_encloses_its_volume_for_each_winding_and_side_of_the_axis() {
    let square = [[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]];
    for side in [1.0, -1.0] {
        for backwards in [false, true] {
            let mut corners = square.map(|[u, v]| [side * u, v]);
            if backwards {
                corners.reverse();
            }
            let lines = [0, 1, 2, 3].map(|index| (corners[index], corners[(index + 1) % 4]));
            let (scan, mut ir, mut carriers) = revolved_outline(&lines);
            let count = transfer_breps(&scan, &mut ir, &mut Vec::new(), &mut carriers)
                .expect("transfer the ring");
            assert_eq!(count, 1);
            ir.finalize();
            let volume = crate::test_support::face_sense_volume(&ir);
            let expected = 3.0 * std::f64::consts::PI;
            assert!(
                (volume - expected).abs() < 1.0e-9,
                "side {side}, backwards {backwards}: {volume}"
            );
        }
    }
}

#[test]
fn a_rectangle_with_one_side_on_the_axis_revolves_into_a_cylinder() {
    let (scan, mut ir, mut carriers) = revolved_outline(&[
        ([0.0, 0.0], [2.0, 0.0]),
        ([2.0, 0.0], [2.0, 3.0]),
        ([2.0, 3.0], [0.0, 3.0]),
        ([0.0, 3.0], [0.0, 0.0]),
    ]);
    let mut losses = Vec::new();
    let count =
        transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer the cylinder");
    assert_eq!(count, 1, "losses: {losses:?}");
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 3);
    ir.finalize();
    let volume = crate::test_support::face_sense_volume(&ir);
    let expected = 12.0 * std::f64::consts::PI;
    assert!((volume - expected).abs() < 1.0e-9, "volume {volume}");
}

#[test]
fn open_inner_profile_loss_names_feature_and_profile() {
    let square = [
        ([1.0, 0.0], [2.0, 0.0]),
        ([2.0, 0.0], [2.0, 1.0]),
        ([2.0, 1.0], [1.0, 1.0]),
        ([1.0, 1.0], [1.0, 0.0]),
    ];
    let open_inner = [([1.2, 0.2], [1.8, 0.2]), ([1.8, 0.2], [1.8, 0.8])];
    let (scan, mut ir, mut carriers) = revolved_outlines(&[&square, &open_inner]);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 0);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].message.contains("40") && losses[0].message.contains("profile 1"),
        "expected loss to name feature 40 and profile 1, got: {}",
        losses[0].message
    );
}

#[test]
fn revolved_profile_with_apex_on_axis_emits_vertex_loops_on_incident_faces() {
    // Closed triangle with one vertex (0.0, 0.0) on the revolution axis (u == 0).
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
    let lines = [0, 1, 2].map(|index| (corners[index], corners[(index + 1) % 3]));
    let (scan, mut ir, mut carriers) = revolved_outline(&lines);
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers)
        .expect("transfer revolved triangle");
    assert_eq!(count, 1);
    let vertex_loops: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|lp| {
            matches!(
                lp.boundary,
                cadmpeg_ir::topology::LoopBoundary::Vertex { .. }
            )
        })
        .collect();
    assert_eq!(
        vertex_loops.len(),
        2,
        "cone and disk faces should each attach an apex vertex loop"
    );
    ir.finalize();
    let volume = crate::test_support::face_sense_volume(&ir);
    // Revolving (0,0)-(1,0)-(1,1) around u=0 forms a unit cylinder minus a unit cone.
    let expected = 2.0 * std::f64::consts::PI / 3.0;
    assert!((volume - expected).abs() < 1.0e-9, "volume={volume}");
}

#[test]
fn revolved_curved_profile_touching_axis_at_both_poles_emits_vertex_loops() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(crate::test_support::axis_line_section_definition());
    crate::test_support::push_revolve_of_section_40(&mut scan);
    let sketch_id = SketchId::mint("creo:model:sketch#40".to_string()).expect("sketch id");
    let id0 =
        SketchEntityId::mint("creo:featdefs:sketch_entity#40:0".to_string()).expect("entity id");
    let id1 =
        SketchEntityId::mint("creo:featdefs:sketch_entity#40:1".to_string()).expect("entity id");
    // Face 0: semicircle arc of radius 1 centered at (0, 0) from (0, -1) to (0, 1) (sphere poles on axis).
    let sphere_arc = entity(
        &id0,
        SectionGeometry::arc(
            Point2::new(0.0, 0.0),
            cadmpeg_ir::scalar::Length::new(1.0).expect("radius"),
            cadmpeg_ir::scalar::Angle::new(-std::f64::consts::FRAC_PI_2).expect("start angle"),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).expect("end angle"),
        )
        .expect("sphere arc"),
    );
    // Face 1: curved NURBS return from (0, 1) to (0, -1) bulging to u = 2.0 so enclosed area > 0.
    let return_curve = entity(
        &id1,
        SectionGeometry::Nurbs {
            curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, 1.0),
                    Point2::new(2.0, 0.0),
                    Point2::new(0.0, -1.0),
                ],
                None,
                false,
            )
            .expect("nurbs curve"),
        },
    );
    let mut carriers = carriers(section(
        &sketch_id,
        vec![sphere_arc, return_curve],
        vec![vec![forward(&id0), forward(&id1)]],
    ));
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers)
        .expect("transfer revolved profile touching axis at both poles");
    assert_eq!(count, 1, "losses={losses:?}");
    let vertex_loops = ir
        .geometry
        .loops
        .iter()
        .filter(|lp| {
            matches!(
                lp.boundary,
                cadmpeg_ir::topology::LoopBoundary::Vertex { .. }
            )
        })
        .count();
    assert_eq!(
        vertex_loops, 4,
        "both curved faces should attach vertex loops at both poles"
    );
}

/// The two loops of a torus face use the one seam edge in opposite senses.
fn assert_one_seam_edge_per_torus(ir: &CadIr, tori: usize) {
    let torus_faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| {
            ir.geometry.surfaces.iter().any(|surface| {
                surface.id == face.surface
                    && matches!(
                        surface.geometry,
                        cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Torus(_)
                        )
                    )
            })
        })
        .collect();
    assert_eq!(torus_faces.len(), tori);
    for face in torus_faces {
        let coedges: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| {
                ir.geometry
                    .loops
                    .iter()
                    .any(|lp| lp.face == face.id && lp.id == coedge.owner_loop)
            })
            .collect();
        let [first, second] = coedges.as_slice() else {
            panic!("two coedges, got {}", coedges.len());
        };
        assert_eq!(first.edge, second.edge);
        assert_ne!(first.sense, second.sense);
        assert_eq!(first.radial_next, second.id);
        assert_eq!(second.radial_next, first.id);
    }
}

#[test]
fn a_circular_hole_of_the_section_revolves_into_a_void_shell() {
    let outer = square(1.0, 4.0);
    let (scan, mut ir, mut carriers) = revolved_section(&[&outer], Some(([2.5, 2.5], 0.5)));
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 1, "losses: {losses:?}");
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 5);
    ir.finalize();
    assert_one_seam_edge_per_torus(&ir, 1);
    let volume = crate::test_support::face_sense_volume(&ir);
    let expected = 5.0 * std::f64::consts::PI * (9.0 - 0.25 * std::f64::consts::PI);
    assert!((volume - expected).abs() < 1.0e-9, "volume {volume}");
}

#[test]
fn a_sole_circle_revolves_into_a_torus() {
    let (scan, mut ir, mut carriers) = revolved_section(&[], Some(([3.0, 0.0], 1.0)));
    let mut losses = Vec::new();
    let count = transfer_breps(&scan, &mut ir, &mut losses, &mut carriers).expect("transfer");
    assert_eq!(count, 1, "losses: {losses:?}");
    assert_eq!(ir.geometry.faces.len(), 1);
    ir.finalize();
    assert_one_seam_edge_per_torus(&ir, 1);
    let volume = crate::test_support::face_sense_volume(&ir);
    let expected = 6.0 * std::f64::consts::PI * std::f64::consts::PI;
    assert!((volume - expected).abs() < 1.0e-9, "volume {volume}");
}
