// SPDX-License-Identifier: Apache-2.0
//! Traversal direction of Type 144 boundaries about the support normal.

use crate::test_support::decode;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, LoopBoundaryRole, Sense};
use cadmpeg_ir::CadIr;

use super::super::winding::polygon_signed_area_twice;
use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::test_boundary_direction::{
    ring_band_file, ring_band_with_bare_hole_file, trimmed_nurbs_patch_file,
    trimmed_plane_with_outer_and_inner,
};
use crate::test_support::test_drawing_and_trimming::{
    trimmed_plane_with_boundaries, trimmed_plane_with_inner_loop_file,
};

const CLOCKWISE_SQUARE: &str = "106,1,5,0,0.2,0.2,0.2,0.8,0.8,0.8,0.8,0.2,0.2,0.2;";

const SAMPLES_PER_COEDGE: u32 = 16;

fn loop_area_about(ir: &CadIr, loop_id: &str, normal: Vector3) -> f64 {
    let loop_ = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == loop_id)
        .unwrap();
    let mut points = Vec::new();
    for coedge_id in loop_.coedges() {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == *coedge_id)
            .unwrap();
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .unwrap();
        let [start, end] = edge.param_range().unwrap().get();
        let mut coedge_points = (0..=SAMPLES_PER_COEDGE)
            .map(|step| {
                let t = start + (end - start) * f64::from(step) / f64::from(SAMPLES_PER_COEDGE);
                cadmpeg_ir::eval::decode::curve_point(
                    EvaluationAdmission::Standard,
                    &curve.geometry,
                    t,
                )
                .unwrap()
                .get()
            })
            .collect::<Vec<Point3>>();
        if coedge.sense == Sense::Reversed {
            coedge_points.reverse();
        }
        points.extend(coedge_points);
    }
    let origin = points[0];
    let mut area = 0.0;
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        area += point
            .vector_from(origin)
            .cross(next.vector_from(origin))
            .dot(normal);
    }
    area
}

fn pcurve_area(ir: &CadIr, loop_id: &str) -> f64 {
    let loop_ = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str() == loop_id)
        .unwrap();
    let mut points = Vec::new();
    for coedge_id in loop_.coedges() {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|coedge| coedge.id == *coedge_id)
            .unwrap();
        for pcurve_use in &coedge.pcurves {
            let pcurve = ir
                .geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == pcurve_use.pcurve)
                .unwrap();
            let [start, end] = pcurve_use.parameter_range.map_or_else(
                || pcurve.parameter_range().unwrap().get(),
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints,
            );
            for step in 0..=SAMPLES_PER_COEDGE {
                let t = start + (end - start) * f64::from(step) / f64::from(SAMPLES_PER_COEDGE);
                let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    t,
                )
                .unwrap()
                .get();
                points.push([uv.u, uv.v]);
            }
        }
    }
    polygon_signed_area_twice(&points)
}

fn face_loops(ir: &CadIr) -> Vec<(String, LoopBoundaryRole)> {
    let [face] = ir.geometry.faces.as_slice() else {
        panic!("the model has one face");
    };
    assert_eq!(face.sense, Sense::Forward);
    face.loops
        .stated()
        .map(|id| (id.as_str().to_owned(), face.loop_role(id)))
        .collect()
}

fn decoded(bytes: Vec<u8>) -> CadIr {
    let result = decode(bytes);
    assert!(result.report().losses.is_empty());
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok());
    result.ir().clone()
}

fn assert_neutral_directions(ir: &CadIr) {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    for (loop_id, role) in face_loops(ir) {
        let area = loop_area_about(ir, &loop_id, normal);
        let parameter_area = pcurve_area(ir, &loop_id);
        match role {
            LoopBoundaryRole::Outer => {
                assert!(area > 0.0, "the outer loop runs counterclockwise");
                assert!(
                    parameter_area > 0.0,
                    "the outer pcurve runs counterclockwise"
                );
            }
            LoopBoundaryRole::Inner => {
                assert!(area < 0.0, "the inner loop runs clockwise");
                assert!(parameter_area < 0.0, "the inner pcurve runs clockwise");
            }
            LoopBoundaryRole::Unspecified => panic!("a loop has no role"),
        }
    }
}

fn only_coedge<'ir>(ir: &'ir CadIr, loop_id: &str) -> &'ir Coedge {
    let mut coedges = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.owner_loop.as_str() == loop_id);
    let coedge = coedges.next().expect("the loop has a coedge");
    assert!(coedges.next().is_none(), "the loop has one coedge");
    coedge
}

fn assert_reversed_use(ir: &CadIr, coedge: &Coedge, first: [f64; 2], second: [f64; 2]) {
    assert_eq!(coedge.sense, Sense::Reversed);
    let [pcurve_use] = coedge.pcurves.as_slice() else {
        panic!("the coedge has one pcurve use");
    };
    assert_eq!(
        pcurve_use.parameter_range,
        Some(DirectedParameterRange::new([4.0, 0.0]).unwrap())
    );
    let pcurve = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == pcurve_use.pcurve)
        .unwrap();
    assert_eq!(pcurve.parameter_range().unwrap().get(), [0.0, 4.0]);
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("the pcurve is a NURBS curve");
    };
    let poles = nurbs.control_points();
    assert_eq!([poles[0].u, poles[0].v], first);
    assert_eq!([poles[1].u, poles[1].v], second);
}

#[test]
fn counterclockwise_inner_boundary_runs_clockwise_about_the_support_normal() {
    let ir = decoded(trimmed_plane_with_inner_loop_file());
    assert_neutral_directions(&ir);
    let inner = only_coedge(&ir, "iges:model:loop#D15:1");
    assert_reversed_use(&ir, inner, [0.25, 0.25], [0.75, 0.25]);
}

#[test]
fn clockwise_outer_boundary_runs_counterclockwise_about_the_support_normal() {
    let ir = decoded(trimmed_plane_with_outer_and_inner(
        CLOCKWISE_SQUARE,
        CLOCKWISE_SQUARE,
        "106,1,5,0,0.4,0.4,0.4,0.6,0.6,0.6,0.6,0.4,0.4,0.4;",
        "144,1,1,1,7,13;",
    ));
    assert_neutral_directions(&ir);
    let outer = only_coedge(&ir, "iges:model:loop#D15:0");
    assert_reversed_use(&ir, outer, [0.2, 0.2], [0.2, 0.8]);
    assert_eq!(
        only_coedge(&ir, "iges:model:loop#D15:1").sense,
        Sense::Forward
    );
}

#[test]
fn clockwise_outer_boundary_on_a_nurbs_support_runs_counterclockwise() {
    let ir = decoded(trimmed_nurbs_patch_file(CLOCKWISE_SQUARE, true));
    assert_neutral_directions(&ir);
    let outer = only_coedge(&ir, "iges:model:loop#D9:0");
    assert_reversed_use(&ir, outer, [0.2, 0.2], [0.2, 0.8]);
}

#[test]
fn model_space_boundary_on_a_nurbs_support_reverses_clockwise_outer_loop() {
    let ir = decoded(trimmed_nurbs_patch_file(CLOCKWISE_SQUARE, false));
    let [coedge] = ir.geometry.coedges.as_slice() else {
        panic!("the face has one coedge");
    };
    assert_eq!(coedge.sense, Sense::Reversed);
    assert!(loop_area_about(&ir, "iges:model:loop#D9:0", Vector3::new(0.0, 0.0, 1.0)) > 0.0);
}

#[test]
fn inner_boundary_of_the_parameter_domain_runs_clockwise() {
    let ir = decoded(trimmed_plane_with_boundaries(
        "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        "144,1,0,1,,13;",
    ));
    let normal = Vector3::new(0.0, 0.0, 1.0);
    let loops = face_loops(&ir);
    assert_eq!(loops.len(), 1);
    for (loop_id, _) in loops {
        assert!(loop_area_about(&ir, &loop_id, normal) < 0.0);
        assert!(pcurve_area(&ir, &loop_id) < 0.0);
    }
}

fn band_read(bytes: Vec<u8>) -> (usize, usize) {
    super::super::winding::TURN_CLOSURE_CHECKS.with(|checks| checks.set(0));
    let result = crate::test_support::decode(bytes);
    let unresolved = IgesLossCode::BoundaryWindingUnresolved.kind().to_string();
    let losses = &result.report().losses;
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.to_string() == unresolved),
        "{losses:#?}"
    );
    (
        losses.len(),
        super::super::winding::TURN_CLOSURE_CHECKS.with(std::cell::Cell::get),
    )
}

#[test]
fn a_band_with_an_explicit_outer_ring_is_the_strip_between_its_rings() {
    assert_eq!(
        band_read(ring_band_file("144,1,1,1,7,13;", false, true)),
        (0, 1)
    );
}

#[test]
fn a_band_with_no_outer_boundary_keeps_the_unresolved_winding() {
    assert_eq!(
        band_read(ring_band_file("144,1,0,2,0,7,13;", false, true)),
        (2, 0)
    );
}

#[test]
fn a_band_with_a_ring_without_a_parameter_curve_keeps_the_unresolved_winding() {
    assert_eq!(
        band_read(ring_band_file("144,1,1,1,7,13;", false, false)),
        (2, 0)
    );
}

#[test]
fn a_band_with_a_bare_closed_hole_resolves_its_hole_and_rings() {
    assert_eq!(band_read(ring_band_with_bare_hole_file(true)), (0, 1));
}

#[test]
fn an_invalid_face_charges_no_unresolved_winding_for_its_valid_boundaries() {
    let result = crate::test_support::decode(ring_band_with_bare_hole_file(false));
    let losses = &result.report().losses;
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(
        matches!(
            result.ir().geometry.faces[0].loops,
            cadmpeg_ir::topology::FaceLoops::PartialClassified { .. }
        ),
        "{:?}",
        result.ir().geometry.faces[0].loops
    );
    assert!(
        losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.contains("do not form a closed ring")
        }),
        "{losses:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::BoundaryWindingUnresolved.kind()),
        "{losses:#?}"
    );
}

#[test]
fn a_bounded_surface_band_keeps_its_stated_directions() {
    assert_eq!(
        band_read(ring_band_file("143,1,1,2,7,13;", true, true)),
        (0, 0)
    );
}

#[test]
fn model_space_boundary_across_cylinder_seam_reverses_clockwise_outer_loop() {
    use crate::test_support::test_owned::{
        owned_test_file_with_fields, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
    };

    let radius = 10.0_f64;
    let theta = 0.4_f64;
    let x = radius * theta.cos();
    let y = radius * theta.sin();
    let bytes = owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(116, 0, "CENTER", "00010000", "116,0,0,0,0;"),
            OwnedTestEntity::new(123, 0, "AXIS", "00010000", "123,0,0,1;"),
            OwnedTestEntity::new(123, 0, "REFDIR", "00010000", "123,1,0,0;"),
            OwnedTestEntity::new(192, 1, "CYL", "00010000", "192,1,3,10,5;"),
            OwnedTestEntity::new(
                124,
                0,
                "FLIPX",
                "00000000",
                "124,1,0,0,0,0,-1,0,0,0,0,-1,0;",
            ),
            OwnedTestEntity::new(
                100,
                0,
                "TOPARC",
                "00010000",
                format!("100,3,0,0,{x:.15},{neg_y:.15},{x:.15},{y:.15};", neg_y = -y),
            ),
            OwnedTestEntity::new(
                110,
                0,
                "RIGHT",
                "00010000",
                format!("110,{x:.15},{y:.15},3,{x:.15},{y:.15},1;"),
            ),
            OwnedTestEntity::new(
                100,
                0,
                "BOTARC",
                "00010000",
                format!(
                    "100,-1,0,0,{x:.15},{neg_y:.15},{x:.15},{y:.15};",
                    neg_y = -y
                ),
            ),
            OwnedTestEntity::new(
                110,
                0,
                "LEFT",
                "00010000",
                format!(
                    "110,{x:.15},{neg_y:.15},1,{x:.15},{neg_y:.15},3;",
                    neg_y = -y
                ),
            ),
            OwnedTestEntity::new(102, 0, "COMP", "00010000", "102,4,11,13,15,17;"),
            OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,7,0,19,1;"),
            OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,7,1,0,21;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(15, 9)],
            ..Default::default()
        },
    );
    let ir = decoded(bytes);
    let [coedge] = ir.geometry.coedges.as_slice() else {
        panic!("the face has one composite-curve coedge");
    };
    assert_eq!(
        coedge.sense,
        Sense::Reversed,
        "clockwise seam-crossing outer boundary should reverse its coedge"
    );
}

#[test]
fn off_surface_model_space_boundary_reports_unresolved_winding() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    let bytes = owned_test_file(&[
        OwnedTestEntity::new(
            128,
            0,
            "SURFACE",
            "00010000",
            "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,0,1,0,1,1,0,0,1,0,1;",
        ),
        OwnedTestEntity::new(
            106,
            12,
            "LIFTED",
            "00010000",
            "106,2,5,0.2,0.2,0.5,0.2,0.8,0.5,0.8,0.8,0.5,0.8,0.2,0.5,0.2,0.2,0.5;",
        ),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,0,3,1;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,5;"),
    ]);
    let result = crate::test_support::decode(bytes);
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::BoundaryWindingUnresolved)
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn degenerate_pole_uv_boundary_resolves_winding_and_non_degenerate_open_uv_stays_unresolved() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

    // Degenerate NURBS triangle patch: u=0 collapses to (0,0,0) for all v in [0,1];
    // u=1 runs from (1,0,0) at v=0 to (0,1,0) at v=1.
    // Open UV boundary (0,0)->(1,0)->(1,1)->(0,1) closes along degenerate pole u=0!
    let build = |p01: &str, reversed_uv: bool| {
        let (e1, e2, e3) = if reversed_uv {
            ("110,0,1,0,1,1,0;", "110,1,1,0,1,0,0;", "110,1,0,0,0,0,0;")
        } else {
            ("110,0,0,0,1,0,0;", "110,1,0,0,1,1,0;", "110,1,1,0,0,1,0;")
        };
        owned_test_file(&[
            OwnedTestEntity::new(
                128,
                0,
                "SURF",
                "00010000",
                format!(
                    "128,1,1,1,1,0,0,1,0,0,0,0,1,1,0,0,1,1,1,1,1,1,0,0,0,1,0,0,{p01},0,1,0,0,1,0,1;"
                ),
            ),
            OwnedTestEntity::new(110, 0, "P1", "00010500", e1),
            OwnedTestEntity::new(110, 0, "P2", "00010500", e2),
            OwnedTestEntity::new(110, 0, "P3", "00010500", e3),
            OwnedTestEntity::new(102, 0, "PC", "00010500", "102,3,3,5,7;"),
            OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,9,0,1;"),
            OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,11;"),
        ])
    };

    for reversed in [false, true] {
        let result = crate::test_support::decode(build("0,0,0", reversed));
        assert_eq!(
            result.ir().geometry.faces.len(),
            1,
            "reversed={reversed} losses={:#?}",
            result.report().losses
        );
        assert!(
            result.report().losses.iter().all(|loss| {
                !crate::test_support::reports(loss, IgesLossCode::BoundaryWindingUnresolved)
            }),
            "reversed={reversed} losses={:#?}",
            result.report().losses
        );
        let validation =
            cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }

    // Non-degenerate surface whose u=0 edge starts and ends at (0,0,0) (so the 3D loop closes)
    // but bulges to (0,0,1) at v=0.5 (not a degenerate pole) -> open UV stays unresolved!
    let open = crate::test_support::decode(owned_test_file(&[
        OwnedTestEntity::new(
            128,
            0,
            "SURF",
            "00010000",
            "128,1,2,1,2,0,0,1,0,0,0,0,1,1,0,0,0,1,1,1,1,1,1,1,1,1,0,0,0,1,0,0,0,0,2,1,1,0,0,0,0,0,1,0,0,1,0,1;",
        ),
        OwnedTestEntity::new(110, 0, "P1", "00010500", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "P2", "00010500", "110,1,0,0,1,1,0;"),
        OwnedTestEntity::new(110, 0, "P3", "00010500", "110,1,1,0,0,1,0;"),
        OwnedTestEntity::new(102, 0, "PC", "00010500", "102,3,3,5,7;"),
        OwnedTestEntity::new(142, 0, "ONS", "00010000", "142,1,1,9,0,1;"),
        OwnedTestEntity::new(144, 0, "TRM", "00000000", "144,1,1,0,11;"),
    ]));
    assert!(
        open.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::BoundaryWindingUnresolved)
        }),
        "{:#?}",
        open.report().losses
    );
}
