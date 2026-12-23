// SPDX-License-Identifier: Apache-2.0
//! End-to-end Creo decode contracts.

mod general_tolerance;
mod pmi;

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::build_prt;
use crate::test_support::jpeg_payload;
use crate::test_support::push_generated_plane_row;
use crate::test_support::push_generated_topology_row;
use crate::test_support::push_named_analytic_prototype;
use crate::test_support::test_design as design;
use crate::test_support::visibgeom_payload;
use cadmpeg_core::container::ContainerRole;

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::CreoCodec;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CreoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthesized Creo part should decode"),
    )
}

fn assert_valid(result: &EditableDecodeResult) {
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result.ir().native.namespace_any("creo").is_some());
}

/// One decode of the part serves every check of its B-rep.
#[test]
fn nist_ctc_01_brep_agrees_with_its_step_twin() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5");
    let result = decode(std::fs::read(path).expect("read NIST CTC-01 Creo part"));
    let fidelity =
        cadmpeg_ir::validate_neutral_with_source_fidelity(result.ir(), result.source_fidelity())
            .expect("validate the model and fidelity");
    assert!(fidelity.is_ok(), "{fidelity:#?}");
    assert!(result.ir().native.namespace_any("creo").is_some());
    nist_ctc_01_surface_frames_and_boundary_vertex_match_source(&result);
    nist_ctc_01_rounded_hexagon_has_oblique_cylinder_intersection(&result);
    nist_ctc_01_cylinder_intersections_have_surface_curves(&result);
    nist_ctc_01_cone_seams_follow_the_stored_generators(&result);
    nist_ctc_01_top_plane_keeps_its_boundary_and_holes(&result);
    nist_ctc_01_end_face_keeps_its_cut_boundaries(&result);
    nist_ctc_01_planar_face_keeps_both_bores(&result);
    nist_ctc_01_boundary_planes_keep_step_orientation(&result);
    nist_ctc_01_cut_caps_keep_disjoint_boundaries(&result);
    nist_ctc_01_disjoint_planar_regions_keep_their_bores(&result);
    nist_ctc_01_closed_solid_volume_accounts_for_native_blind_cut(&result);
    pmi::nist_ctc_01_transfers_geometric_tolerance_types_and_magnitudes(result.ir());
    nist_ctc_01_definition_states_its_general_tolerance(result.ir());
}

/// The binary record: 0.1 for one decimal place to 1e-6 for six, and half a
/// degree from one decimal place on.
fn nist_ctc_01_definition_states_its_general_tolerance(ir: &cadmpeg_ir::CadIr) {
    use cadmpeg_ir::products::{AngularGeneral, LinearGeneral};

    let stated: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| definition.general_tolerance.as_ref())
        .collect();
    let [general] = stated.as_slice() else {
        panic!("one definition states a general tolerance: {stated:?}");
    };
    let Some(LinearGeneral::ByDecimals(linear)) = &general.linear else {
        panic!("lengths follow the decimals: {general:?}");
    };
    let Some(AngularGeneral::ByDecimals(angular)) = &general.angular else {
        panic!("angles follow the decimals: {general:?}");
    };
    let linear_at = |decimals| 0.1_f64.powi(decimals);
    let angular_at = |_| 0.5_f64.to_radians();
    let rules: [(_, &dyn Fn(i32) -> f64); 2] = [(linear, &linear_at), (angular, &angular_at)];
    for (rule, deviation) in rules {
        assert_eq!(rule.keys().copied().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
        for (decimals, stated) in rule {
            let expected = deviation(i32::from(*decimals));
            assert!((stated.upper.get() - expected).abs() <= 1e-12);
            assert!((stated.lower.get() + expected).abs() <= 1e-12);
        }
    }
}

fn closed_plane_brep() -> Vec<u8> {
    let mut payload = b"srf_array\0\xf8\x04".to_vec();
    for (surface, reversed, u, v, origin) in [
        (1, true, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        (2, false, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        (3, false, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
        (
            4,
            false,
            [-2.0, -1.0, 2.0],
            [2.0, -2.0, 1.0],
            [1.0, 0.0, 0.0],
        ),
    ] {
        push_generated_plane_row(&mut payload, surface, reversed, u, v, origin);
    }
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\x06topol_ref_data\0");
    for (curve, faces, next) in [
        (10, [1, 2], [12, 13]),
        (11, [1, 3], [10, 15]),
        (12, [1, 4], [11, 14]),
        (13, [2, 3], [14, 11]),
        (14, [2, 4], [10, 15]),
        (15, [3, 4], [13, 12]),
    ] {
        push_generated_topology_row(&mut payload, curve, faces, next);
    }
    build_prt("integration", &[("VisibGeom", payload)])
}

#[test]
fn psb_pipeline_aligns_detection_inspection_layout_and_section_roles() {
    let bytes = build_prt(
        "integration",
        &[
            ("ND:0:VisibGeom:1", visibgeom_payload(7, 9)),
            ("AllFeatur", b"feature bytes".to_vec()),
            ("THMB_IMG_MAIN", jpeg_payload()),
        ],
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CreoCodec, &bytes),
        Confidence::High
    );
    let summary = CreoCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("Creo inspection");
    assert_eq!(summary.format(), "creo");
    assert_eq!(summary.container_kind, "psb");
    assert_eq!(summary.entries.len(), 3);
    assert!(summary.notes.iter().any(|note| note.contains("layout: ND")));
    assert!(summary
        .notes
        .iter()
        .any(|note| note.contains("srf_array=7")));
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role == ContainerRole::Thumbnail));
}

#[test]
fn visible_geometry_pipeline_places_a_complete_analytic_prototype() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x24, 4, 0x01, 0, 0]);
    push_named_analytic_prototype(&mut payload, "cylinder", &[("radius", 1.0)]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = decode(build_prt("integration", &[("ND:0:VisibGeom:0", payload)]));
    assert!(result.report().geometry_transferred());
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))
        if {
            let radius = cylinder_surface.radius().get();
            radius == 1.0
        })
    }));
    assert_valid(&result);
}

fn nist_ctc_01_surface_frames_and_boundary_vertex_match_source(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let face = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "creo:visibgeom:face#210")
        .expect("cylindrical source face 210");
    assert_eq!(face.surface.as_str(), "creo:visibgeom:surface#210");
    let boundary = geometry
        .loops
        .iter()
        .find(|lp| face.loops.contains(&lp.id))
        .expect("face 210 boundary");
    let coedges = boundary.coedges();
    assert_eq!(
        coedges
            .iter()
            .map(cadmpeg_ir::ids::CoedgeId::as_str)
            .collect::<Vec<_>>(),
        [
            "creo:visibgeom:coedge#211:0",
            "creo:visibgeom:coedge#159:1",
            "creo:visibgeom:coedge#213:1",
            "creo:visibgeom:coedge#107:1",
        ]
    );
    let mut directed_vertices = Vec::new();
    for coedge_id in coedges {
        let coedge = geometry
            .coedges
            .iter()
            .find(|coedge| &coedge.id == coedge_id)
            .expect("boundary coedge");
        let edge = geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .expect("boundary edge");
        for vertex in [
            &edge.ends.as_ref().unwrap().start,
            &edge.ends.as_ref().unwrap().end,
        ] {
            assert!(geometry.vertices.iter().any(|item| &item.id == vertex));
        }
        directed_vertices.push(match coedge.sense {
            cadmpeg_ir::topology::Sense::Forward => (
                &edge.ends.as_ref().unwrap().start,
                &edge.ends.as_ref().unwrap().end,
            ),
            cadmpeg_ir::topology::Sense::Reversed => (
                &edge.ends.as_ref().unwrap().end,
                &edge.ends.as_ref().unwrap().start,
            ),
        });
    }
    for index in 0..directed_vertices.len() {
        assert_eq!(
            directed_vertices[index].1,
            directed_vertices[(index + 1) % directed_vertices.len()].0
        );
    }
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("face carrier");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = &surface.geometry
    else {
        panic!("face 210 must use its cylindrical carrier");
    };
    let center: [f64; 3] = cylinder.origin().get().into();
    for (actual, expected) in center.into_iter().zip([-325.0, -175.0, 0.0]) {
        assert!((actual - expected).abs() < 1.0e-9);
    }
    assert!((cylinder.radius().get() - 17.5).abs() < 1.0e-9);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#1043")
        .expect("native cylinder 1043");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = &surface.geometry
    else {
        panic!("surface 1043 must be a cylinder");
    };
    let origin: [f64; 3] = cylinder.origin().get().into();
    let axis: [f64; 3] = (*cylinder.frame().axis().as_raw()).into();
    let reference: [f64; 3] = (*cylinder.frame().reference().as_raw()).into();
    let radius = cylinder.radius().get();
    for (v, expected) in [
        (245.54, [-225.0, -125.0, -50.0]),
        (295.54, [-225.0, -125.0, 0.0]),
    ] {
        for coordinate in 0..3 {
            let actual = origin[coordinate] + radius * reference[coordinate] + v * axis[coordinate];
            assert!((actual - expected[coordinate]).abs() < 1.0e-9);
        }
    }
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#2283")
        .expect("native tilted cylinder 2283");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = &surface.geometry
    else {
        panic!("surface 2283 must be a cylinder");
    };
    let origin: [f64; 3] = cylinder.origin().get().into();
    let axis: [f64; 3] = (*cylinder.frame().axis().as_raw()).into();
    let axial_parameter = (55.0 - origin[0]) / axis[0];
    let y = origin[1] + axial_parameter * axis[1];
    assert!((y - (-31.754_291_724_387_9)).abs() < 1.0e-4);
    assert!((origin[2] - 5.0).abs() < 1.0e-9);
    assert!((cylinder.radius().get() - 5.0).abs() < 1.0e-9);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#2169")
        .expect("native cone 2169");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = &surface.geometry else {
        panic!("surface 2169 must be a cone");
    };
    let origin: [f64; 3] = cone.origin().get().into();
    for (actual, expected) in origin
        .into_iter()
        .zip([-30.0, -73.991_393_809_724_5, -25.0])
    {
        assert!((actual - expected).abs() < 1.0e-9);
    }
    for (actual, expected) in <[f64; 3]>::from(*cone.frame().axis().as_raw())
        .into_iter()
        .zip([0.0, -1.0, 0.0])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#2256")
        .expect("native plane 2256");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("surface 2256 must be a plane");
    };
    let origin: [f64; 3] = plane.origin().get().into();
    let normal: [f64; 3] = (*plane.frame().axis().as_raw()).into();
    let expected_normal = [0.5, -3.0_f64.sqrt() / 2.0, 0.0];
    for (actual, expected) in normal.into_iter().zip(expected_normal) {
        assert!((actual - expected).abs() < 1.0e-9);
    }
    assert!((origin[1] + 100.0 / 3.0_f64.sqrt()).abs() < 1.0e-9);
    assert!(result
        .ir()
        .geometry
        .vertices
        .iter()
        .any(|vertex| vertex.id.as_str() == "creo:visibgeom:vertex#170"));
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "creo:visibgeom:point#170")
        .expect("native vertex 170 point");
    let position: [f64; 3] = (*point.position()).into();
    for (actual, expected) in position
        .into_iter()
        .zip([50.0, -50.0 / 3.0_f64.sqrt(), 5.0])
    {
        assert!((actual - expected).abs() < 1.0e-9);
    }
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#238")
        .expect("native plane 238");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("surface 238 must be a plane");
    };
    let normal: [f64; 3] = (*plane.frame().axis().as_raw()).into();
    for (actual, expected) in normal.into_iter().zip([-3.0_f64.sqrt() / 2.0, -0.5, 0.0]) {
        assert!((actual - expected).abs() < 1.0e-9);
    }
}

#[test]
fn topology_pipeline_reconstructs_a_closed_plane_intersection_solid() {
    let result = decode(closed_plane_brep());
    assert_eq!(result.ir().geometry.points.len(), 4);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_eq!(result.ir().geometry.edges.len(), 6);
    assert_eq!(result.ir().geometry.faces.len(), 4);
    assert_eq!(result.ir().geometry.coedges.len(), 12);
    assert_eq!(result.ir().geometry.pcurves.len(), 12);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    assert_valid(&result);
}

#[test]
fn rotation_plane_pipeline_shares_boundary_and_origin_admission() {
    for trailing_scalar in [false, true] {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend_from_slice(&[7, 0x22, 4, 1, 0, 0]);
        payload.extend_from_slice(&[0x0f; 10]);
        payload.push(0xe3);
        for (index, value) in [0.6_f64, 0.0, 0.8, 0.0, 0.0, 0.0, 0.8, 0.0, -0.6]
            .into_iter()
            .enumerate()
        {
            if value == 0.0 {
                payload.push(if index == 4 { 0x10 } else { 0x18 });
            } else {
                let bytes = value.to_be_bytes();
                payload.push(if value > 0.0 { 0x41 } else { 0x45 });
                payload.extend_from_slice(&bytes[1..if value > 0.0 { 8 } else { 7 }]);
            }
        }
        payload.extend_from_slice(&[0x2d, 0x10, 0, 0, 0, 0, 0, 0]);
        payload.extend_from_slice(&[0x8b, 0, 0, 0, 0, 0, 0]);
        payload.extend_from_slice(&[0x46, 0x20, 0, 0, 0, 0, 0, 0]);
        if trailing_scalar {
            payload.push(0x0f);
        }
        payload.push(0xe3);
        payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
        let result = decode(build_prt("integration", &[("VisibGeom", payload)]));
        let plane =
            result
                .ir()
                .geometry
                .surfaces
                .iter()
                .find_map(|surface| match &surface.geometry {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                    _ => None,
                });
        if trailing_scalar {
            assert!(plane.is_none());
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::PlaneLocalSystemUnresolved.kind()
            }));
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.kind()
            }));
        } else {
            assert_eq!(
                plane.expect("placed plane").origin().get(),
                cadmpeg_ir::math::Point3::new(4.0, 2.0, -8.0)
            );
        }
        assert_valid(&result);
    }
}

#[test]
fn plane_carrier_report_excludes_untransferred_rows() {
    let fixture = include_bytes!("../tests/golden/fixtures/axis_aligned_plane.prt");
    for compatible in [true, false] {
        let mut input = fixture.to_vec();
        if !compatible {
            let prefix = [0x0f, 0x0f, 0x0f, 0x0f, 0x43];
            let offset = input
                .windows(prefix.len())
                .position(|bytes| bytes == prefix)
                .expect("literal envelope prefix");
            input[offset + 12] = 0x43;
            input[offset + 13] = 0xf0;
            input[offset + 15] = 0x0f;
        }
        let result = decode(input);
        let transferred = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry.solved(),
                    Some(SolvedSurfaceGeometry::Plane(_))
                )
            })
            .count();
        assert_eq!(transferred, usize::from(compatible));
        let losses = &result.report().losses;
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == crate::loss::CreoLossCode::CarrierVisibGeomPlanes.kind()),
            compatible
        );
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code == crate::loss::CreoLossCode::PlaneCarrierUnresolved.kind()),
            !compatible
        );
        assert_eq!(result.report().geometry_transferred(), compatible);
        assert_valid(&result);
    }
}

#[test]
fn datum_pipeline_merges_placed_geometry_with_ordered_feature_history() {
    let mut datum = b"srf_array\0\xf8\x01".to_vec();
    datum.extend([4, 0x22, 4, 1, 1, 0]);
    datum.extend([0x0f; 4]);
    for value in [2.0_f64, 0.0, 3.0, -2.0, 0.0, -3.0] {
        if value == 0.0 {
            datum.push(0x0f);
        } else {
            let mut bytes = value.to_be_bytes();
            bytes[0] = if value.is_sign_negative() { 0x2d } else { 0x46 };
            datum.extend(bytes);
        }
    }
    let result = decode(build_prt(
        "integration",
        &[
            ("ActDatums", datum),
            ("MdlStatus", b"Round id 3\0Datum Plane id 4\0".to_vec()),
        ],
    ));
    let datum_feature = design::feature(result.ir(), 4);
    assert!(design::datum_plane(datum_feature).is_some());
    assert!(result.ir().geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        )
    }));
    assert_valid(&result);
}

#[test]
fn featdefs_pipeline_projects_mixed_sketch_entities_and_native_constraints() {
    let mut payload =
        b"feat_defs_40\0segtab_ptr\0\xf8\x05\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2".to_vec();
    payload.extend_from_slice(&[2, 0, 0, 0, 7, 8, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    payload.extend_from_slice(&[3, 0, 0, 0, 8, 9, 10, 1, 0, 11, 12, 43, 0xe2, 0xe3]);
    payload.extend_from_slice(&[2, 0, 0, 0, 9, 10, 0xf6, 0, 0, 0xf6, 0xf6, 0x80, 0xe3, 0xe2]);
    payload.extend_from_slice(&[0xe3, 0xe2, 0, 0xf6, 0xe2, 0xc0, 0x80]);
    payload.extend_from_slice(&[2, 0, 0, 0, 11, 12, 0xf6, 0, 0, 0xf6, 0xf6, 0, 0xe2]);
    payload.extend_from_slice(&[0xe3, 0xe2, 0, 0xf6, 0xe2]);
    payload.extend_from_slice(&[5, 1, 0, 0xe4, 13, 0xe4, 0xf6, 0, 2, 0xf6, 0xf6, 4, 0xe2]);
    payload.extend_from_slice(b"dimtab_ptr\0");

    let result = decode(build_prt("integration", &[("FeatDefs", payload)]));
    assert_eq!(result.ir().design.sketches.len(), 1);
    for id in ["42", "43", "227", "0", "4"] {
        let id = format!("creo:featdefs:sketch_entity#40:{id}");
        assert!(
            result
                .ir()
                .design
                .sketch_entities
                .iter()
                .any(|entity| entity.id.as_str() == id),
            "{id}"
        );
    }
    assert!(result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .any(|constraint| matches!(constraint.relation, SketchRelation::Native { .. })));
    assert_valid(&result);
}

#[test]
fn featdefs_pipeline_retains_solver_relations_and_resolved_dimension_inputs() {
    let mut payload = b"feat_defs_40\0relat_ptr\0\xf4\x04\xf8\x04\xf7\x6a\xfb\xe2\
        \xe0\x01id\0\xe0\x01used\0\xe0\x01type\0\xf1\xf7\x6a\xe2\
        \x34\x00\x05\x01\xf6\xe4\x00\xe6\x0f\x10\x0f\xe4\x00\x00\x00\xe2\
        \x35\x01\x07\x29\x32\xf6\x00\xe6\x0f\x10\x0f\xe4\x01\x2a\x03\xe2"
        .to_vec();
    payload.extend_from_slice(
        b"skamp_ptr\0\xf3\xf8\x01\xf7\x6b\xfb\xe2\
          \xe0\x01id\0\x05\xe0\x01type\0\x02\xe0\x01flags\0\x03\
          \xe0\x01status\0\x04\xe0\x01items\0\xf8\x01\xf7\x6c\xfb\xe2\
          \xe0\x01ent_id\0\x2a\xe0\x01sense\0\x01\xf1\xf7\x6c\xe2\
          \xf3\xf7\x6b\xe2\
          triples_ptr\0\xf4\x04\xf8\x02\xf7\x6d\xfb\xe2\
          \xe0\x01rel_id\0\x07\xe0\x01eqn_id\0\x08\xe0\x01skamp_id\0\x05\
          \xf1\xf7\x6d\xe2\xf6\x09\x05\xe2",
    );
    let result = decode(build_prt("integration", &[("FeatDefs", payload)]));
    let sketches = &result.ir().native.namespace_any("creo").unwrap().arenas()["sketches"];
    assert_eq!(sketches.len(), 1);
    let fields = sketches[0].fields().unwrap();
    let headers = fields["table_headers"].as_array().unwrap();
    assert!(headers
        .iter()
        .any(|header| header["kind"] == "solver_incidences"));
    assert!(headers
        .iter()
        .any(|header| header["kind"] == "relation_triples"));
    assert_valid(&result);
}

#[test]
fn container_only_pipeline_preserves_geometry_thumbnail_and_design_sections() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let bytes = build_prt(
        "integration",
        &[
            ("VisibGeom", geometry),
            ("FeatDefs", b"feat_defs_40\0".to_vec()),
            ("THMB_IMG_MAIN", jpeg_payload()),
        ],
    );
    let result = EditableDecodeResult::from(
        CreoCodec
            .decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("container-only Creo decode"),
    );
    assert!(result.report().container_only());
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().design.features.is_empty());
    assert_eq!(result.ir().native_unknowns("creo").unwrap().len(), 2);
    assert!(!result.source_fidelity().retained_records().is_empty());
    assert_valid(&result);
}

mod assembly;

mod carrier_rejection;

mod loss_codes;

mod recovery;

mod principal_units;

#[test]
fn rotation_cylinder_pipeline_requires_the_stored_envelope_and_radius() {
    fn payload(radius: f64) -> Vec<u8> {
        fn scalar(bytes: &mut Vec<u8>, value: f64) {
            let raw = value.to_be_bytes();
            assert_eq!(raw[0], 0x40);
            bytes.push(0x2d);
            bytes.extend_from_slice(&raw[1..]);
        }
        let mut bytes = b"srf_array\0\xf8\x02".to_vec();
        bytes.extend_from_slice(&[7, 0x24, 4, 1, 0, 0, 0x18, 0xe4, 0x12]);
        for value in [4.0, 4.0, 6.0, 8.0, 6.0, 8.0, 12.0] {
            scalar(&mut bytes, value);
        }
        bytes.extend_from_slice(&[0xf7, 0x25, 0xe3]);
        bytes.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f]);
        for value in [4.0, 6.0, 8.0] {
            scalar(&mut bytes, value);
        }
        bytes.extend_from_slice(if radius == 2.0 {
            &[0x2f, 0x00, 0x00]
        } else {
            &[0x2f, 0x08, 0x00]
        });
        bytes.push(0xe3);
        bytes.extend_from_slice(&[8, 0x22, 4, 1, 0, 0]);
        bytes.extend_from_slice(&[0x18; 10]);
        bytes.extend_from_slice(&[
            0xe3, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0xe1, 0xf7, 0x25, 0xe3,
        ]);
        bytes.extend_from_slice(b"crv_array\0\xf3\xf8\0");
        bytes
    }
    for radius in [2.0, 3.0] {
        let result = decode(build_prt(
            "integration",
            &[("ND:0:VisibGeom:0", payload(radius))],
        ));
        let cylinders = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .filter_map(|surface| match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                    Some(cylinder)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(result.ir().geometry.surfaces.iter().any(|surface| {
            surface.id.as_str() == "creo:visibgeom:surface#8"
                && matches!(&surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))
                    if plane.origin().get() == cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
        }));
        if radius == 2.0 {
            assert_eq!(cylinders.len(), 1);
            assert_eq!(cylinders[0].radius().get(), 2.0);
            assert_eq!(cylinders[0].origin().get(), [4.0, 6.0, 8.0].into());
            assert_eq!(
                *cylinders[0].frame().axis().as_raw(),
                [0.0, 0.0, 1.0].into()
            );
            assert_eq!(
                *cylinders[0].frame().reference().as_raw(),
                [1.0, 0.0, 0.0].into()
            );
        } else {
            assert!(cylinders.is_empty());
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::CylinderRotationEnvelopeUnresolved.kind()
            }));
        }
        assert_valid(&result);
    }
}

#[test]
fn compact_rotation_cylinder_decode_and_validation_share_admission() {
    let body = [
        0x11, 0x18, 0x13, 0x2f, 0x10, 0, 0x2f, 0, 0, 0x18, 0x48, 0x10, 0, 0x2f, 0x18, 0, 0x2f,
        0x10, 0, 0x18, 0xe3, 0x0f, 0x18, 0xe6, 0x10, 0x18, 0x0f, 0x18, 0x2f, 0x10, 0, 0xe4, 0x48,
        0, 0, 0x2f, 0, 0, 0xe3,
    ];
    for section in ["ActDatums", "VisibGeom"] {
        for agrees in [true, false] {
            let mut body = body;
            if !agrees {
                body[10] = 0x2f;
            }
            let mut payload = b"srf_array\0\xf8\x02".to_vec();
            payload.extend_from_slice(&[9, 0x24, 4, 0xf6, 0, 11]);
            payload.extend_from_slice(&body[..20]);
            payload.extend_from_slice(
                b"\xe0\x00srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
            );
            payload.extend_from_slice(&body[21..35]);
            payload.extend_from_slice(b"\xe0\x02radius\0");
            payload.extend_from_slice(&body[35..38]);
            payload.extend_from_slice(b"\xf1\xf7\x0e\xe3");
            payload.extend_from_slice(&[11, 0x24, 4, 0xf6, 0, 0]);
            payload.extend_from_slice(&body);
            let section_name = format!("ND:0:{section}:0");
            let mut curves = b"crv_array\0\xf3\xf8\x02".to_vec();
            curves.extend_from_slice(
                b"crv_id\0\x15 type\0\x08 feat_id\0\x04 crv_pnt_dir\0\xf8\x02\x01\xf6",
            );
            curves.extend_from_slice(b"crv_hdr_geom_ptr[0]\0\x09 crv_hdr_geom_ptr[1]\0\x0b next_crv_hdr_ptr[0]\0\x16 next_crv_hdr_ptr[1]\0\x16 topol_ref_data\0\xe3");
            push_generated_topology_row(&mut curves, 22, [9, 11], [21, 21]);
            let result = decode(build_prt(
                "c",
                &[
                    (section_name.as_str(), payload),
                    ("ND:0:VisibGeom:1", curves),
                ],
            ));
            let namespace = if section == "ActDatums" {
                "actdatums"
            } else {
                "visibgeom"
            };
            assert_valid(&result);
            let native = result
                .ir()
                .native
                .namespace_any("creo")
                .expect("retained native topology");
            let promoted = native
                .arenas()
                .get("curve_topology_rows")
                .into_iter()
                .flatten()
                .any(|row| {
                    row.fields().is_ok_and(|fields| {
                        fields.get("curve_id") == Some(&cadmpeg_core::json!(21))
                    })
                });
            assert_eq!(promoted, agrees || section == "VisibGeom");
            if agrees {
                for id in [9, 11] {
                    let cylinder = result
                        .ir()
                        .geometry
                        .surfaces
                        .iter()
                        .find_map(|surface| {
                            if surface.id.as_str() != format!("creo:{namespace}:surface#{id}") {
                                return None;
                            }
                            match &surface.geometry {
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                                    cylinder,
                                )) => Some(cylinder),
                                _ => None,
                            }
                        })
                        .expect("admitted named or positional cylinder");
                    assert_eq!(cylinder.origin().get(), [4.0, 4.0, -2.0].into());
                    assert_eq!(*cylinder.frame().axis().as_raw(), [0.0, -1.0, 0.0].into());
                }
            } else {
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code == crate::loss::CreoLossCode::CylinderRotationFrameUnresolved.kind()
                }));
                for id in [9, 11] {
                    assert!(!result.ir().geometry.surfaces.iter().any(|surface| {
                        surface.id.as_str() == format!("creo:{namespace}:surface#{id}")
                            && matches!(
                                surface.geometry,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
                            )
                    }));
                }
            }
        }
    }
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[9, 0x24, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[
        0x11, 0x18, 0x13, 0x2f, 0x10, 0, 0x48, 0, 0, 0x18, 0x19, 0, 0, 0, 0, 0, 0, 0, 0x2f, 0, 0,
        0x2f, 0x10, 0, 0x2f, 0, 0,
    ]);
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03\x0f\x18\xe6\x0f\x18\x10\x18\xe6\xe0\x02radius\0\x2f\x00\x00\xf1\xf7\x0e");
    let result = decode(build_prt("c", &[("ND:0:VisibGeom:0", payload)]));
    assert_valid(&result);
    let cylinder = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| {
            if surface.id.as_str() == "creo:visibgeom:surface#9" {
                if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                    &surface.geometry
                {
                    return Some(cylinder);
                }
            }
            None
        })
        .expect("named first-instance cylinder");
    assert_eq!(cylinder.origin().get(), [0.0, 0.0, 0.0].into());
}
#[test]
fn floating_sample_fields_decode_and_validate_with_exact_bounds() {
    use std::collections::BTreeSet;
    let mut body = vec![0x11, 0x1d, 0x92, 0xab, 0xcd, 0xef, 0x12, 0x34, 0x15, 0x1e];
    body.extend_from_slice(&[0x15, 0x26, 0x37, 0x48, 0x59, 0x6a, 0x7b]);
    body.extend_from_slice(&[0x13, 0x18, 0x11, 0x18, 0x11, 0x18, 0x13, 0x18]);
    let make_payload = |body: &[u8], count: u8| {
        let mut payload = b"crv_array\0\xe0\x01crv_id\0\x09\xe0\x02crv_pnt_arr\0\xf9".to_vec();
        payload.extend_from_slice(&[count, 4]);
        payload.extend_from_slice(body);
        payload.extend_from_slice(b"\xe0\x01crv_hdr_geom_ptr[0]\0\x0a\xe0\x01crv_hdr_geom_ptr[1]\0\x0b\xe0\x01next_crv_hdr_ptr[0]\0\x09\xe0\x01next_crv_hdr_ptr[1]\0\x09topol_ref_data\0");
        payload
    };
    let mut losses = Vec::new();
    let records = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples(
            ctx,
            &make_payload(&body, 3),
            Some(&BTreeSet::from([10, 11])),
            &mut losses,
        )
    })
    .expect("bounded angular samples");
    assert!(losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::PcurveSampleCoordinatesDropped.kind()
        && loss.message.contains("3 paired boundary samples")));
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].samples[0][0][1],
        f64::from_bits(0x3c92_abcd_ef12_3400)
    );
    assert_eq!(
        records[0].samples[0][1][1],
        f64::from_bits(0x3d15_2637_4859_6a7b)
    );
    for (body, count) in [(&body[..7], 3), (&body[..16], 3), (&body[..], 4)] {
        let mut losses = Vec::new();
        let records = crate::decode::with_service_context(|ctx| {
            crate::curve::two_chart_pcurve_samples(
                ctx,
                &make_payload(body, count),
                Some(&BTreeSet::from([10, 11])),
                &mut losses,
            )
        })
        .expect("bounded sample refusal");
        assert!(records.is_empty());
        assert!(losses.iter().any(|loss| loss.code
            == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()
            && loss.message.contains("Curve 9")));
    }
    for (bytes, complete) in [(&body[..], true), (&body[..7], false), (&body[..16], false)] {
        let result = decode(build_prt(
            "samples",
            &[("ND:0:VisibGeom:0", make_payload(bytes, 3))],
        ));
        assert_valid(&result);
        let expected = if complete {
            crate::loss::CreoLossCode::PcurveSampleCoordinatesDropped
        } else {
            crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved
        };
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == expected.kind()));
    }
}
#[test]
fn floating_cylinder_instances_share_bounded_frame_admission() {
    let envelope = [
        0x18, 0x18, 0x13, 0x2f, 0x1c, 0, 0x2f, 0x10, 0, 0x18, 0x48, 0x24, 0, 0x2f, 0x28, 0, 0x2f,
        0x1c, 0, 0x48, 0, 0,
    ];
    for section in ["ActDatums", "VisibGeom"] {
        for refusal in 0..7 {
            let mut envelope = envelope;
            if refusal == 1 {
                envelope[7] = 0x08;
            } else if refusal == 2 {
                envelope[17] = 0x18;
            } else if refusal == 4 {
                envelope[2] = 0x18;
            }
            let tiny = if section == "ActDatums" { 0x32 } else { 0x19 };
            let mut matrix = vec![tiny, 0x90, 0, 0, 0, 0, 0, 0, 0x0f, 0x18, 0xe5, 0x10, 0x10];
            matrix.extend_from_slice(&[tiny, 0x90, 0, 0, 0, 0, 0, 0, 0x18]);
            if refusal == 5 || refusal == 6 {
                // A rotation whose axis tilts by 0.5 rad refuses the carrier:
                // neither the coordinate-axis production (the axis is no
                // coordinate axis) nor the complete-rotation production (the
                // tilted carrier disagrees with the stored corners) admits
                // it. Columns u=(cos,sin,0), v=(0,0,1), n=(sin,-cos,0) in
                // row-major slots, tilted in opposite directions.
                let (sin, cos) = if refusal == 5 {
                    (-0.5_f64).sin_cos()
                } else {
                    0.5_f64.sin_cos()
                };
                let token = |value: f64| -> Vec<u8> {
                    match value {
                        0.0 => vec![0x18],
                        1.0 => vec![0x0f],
                        x if x > 0.0 => {
                            let mut bytes = vec![0x28];
                            bytes.extend_from_slice(&x.to_be_bytes()[1..]);
                            bytes
                        }
                        x => {
                            let mut bytes = vec![0x45];
                            bytes.extend_from_slice(&x.to_be_bytes()[1..7]);
                            bytes
                        }
                    }
                };
                matrix = [cos, 0.0, sin, sin, 0.0, -cos, 0.0, 1.0, 0.0]
                    .into_iter()
                    .flat_map(token)
                    .collect();
            }
            matrix.extend_from_slice(&[0x2f, 0x20, 0, 0x2f, 0x1c, 0, 0x48, 0x18, 0]);
            let radius = [0x2f, if refusal == 3 { 0x08 } else { 0x10 }, 0];
            let mut payload = b"srf_array\0\xf8\x02".to_vec();
            payload.extend_from_slice(&[9, 0x24, 4, 0xf6, 0, 11]);
            payload.extend_from_slice(&envelope);
            payload.extend_from_slice(
                b"\xe0\x00srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
            );
            payload.extend_from_slice(&matrix);
            payload.extend_from_slice(b"\xe0\x02radius\0");
            payload.extend_from_slice(&radius);
            payload.extend_from_slice(b"\xf1\xf7\x0e\xe3");
            payload.extend_from_slice(&[11, 0x24, 4, 0xf6, 0, 0]);
            payload.extend_from_slice(&envelope);
            payload.push(0xe3);
            payload.extend_from_slice(&matrix);
            payload.extend_from_slice(&radius);
            payload.push(0xe3);
            let name = format!("ND:0:{section}:0");
            let result = decode(build_prt("c", &[(name.as_str(), payload)]));
            assert_valid(&result);
            let namespace = if section == "ActDatums" {
                "actdatums"
            } else {
                "visibgeom"
            };
            for id in [9, 11] {
                let cylinder = result.ir().geometry.surfaces.iter().find_map(|surface| {
                    if surface.id.as_str() == format!("creo:{namespace}:surface#{id}") {
                        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                            &surface.geometry
                        {
                            return Some(cylinder);
                        }
                    }
                    None
                });
                assert_eq!(
                    cylinder.is_some(),
                    refusal == 0,
                    "section={section} refusal={refusal} id={id}"
                );
                if let Some(cylinder) = cylinder {
                    assert_eq!(cylinder.origin().get(), [8.0, 7.0, -6.0].into());
                    assert_eq!(*cylinder.frame().axis().as_raw(), [0.0, -1.0, 0.0].into());
                    assert_eq!(cylinder.radius().get(), 4.0);
                }
            }
            if refusal != 0 {
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code == crate::loss::CreoLossCode::CylinderRotationFrameUnresolved.kind()
                }));
            }
        }
    }
}

#[test]
fn subunit_rotation_pipeline_uses_the_shared_frame_gate() {
    let mut frame = vec![0x0f, 0x18, 0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x18, 0x10, 0x18];
    frame.extend([0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x18, 0x10]);
    frame.extend([0x18, 0x2f, 0x08, 0, 0x2f, 0x10, 0]);
    let envelope = [
        0x18, 0x2f, 0x10, 0, 0x11, 0x2f, 0x24, 0, 0x48, 0, 0, 0x0f, 0x48, 0x18, 0, 0x2f, 0, 0,
        0x2f, 0x08, 0, 0x19, 0x80, 0, 0, 0, 0, 0, 0,
    ];
    for trailing in [false, true] {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend([7, 0x24, 4, 0x01, 0, 0]);
        payload.extend(envelope);
        payload.extend(b"\xe0\0srf_prim_ptr(cylinder)\0\xe0\x02local_sys\0\xf9\x04\x03");
        payload.extend(&frame);
        if trailing {
            payload.push(0x18);
        }
        payload.extend(b"\xe0\x02radius\0\x2f\x00\x00\xe1crv_array\0\xf3\xf8\0");
        let mut active = b"srf_array\0\xf8\x01".to_vec();
        active.extend([9, 0x22, 4, 0xf6, 0, 7]);
        active.extend([
            0x18, 0x18, 0x2f, 0, 0, 0x2f, 0, 0, 0x18, 0x2f, 0x08, 0, 0x2f, 0x10, 0, 0x2f, 0, 0,
            0x0f, 0x2f, 0x10, 0,
        ]);
        active.push(0xe3);
        active.extend(&frame);
        if trailing {
            active.push(0x18);
        }
        active.extend([0xe3, 0xe1]);
        let result = decode(build_prt(
            "integration",
            &[("ND:0:VisibGeom:0", payload), ("ND:0:ActDatums:0", active)],
        ));
        assert_valid(&result);
        let native = result
            .ir()
            .native
            .namespace_any("creo")
            .expect("native Creo");
        let parameter = native.arenas()["surface_parameters"]
            .iter()
            .find(|record| record.id() == "creo:visibgeom:surface_parameter#7")
            .expect("named envelope");
        assert_eq!(
            crate::test_support::native_bytes(&parameter.fields().expect("fields")["body"]),
            envelope
        );
        let active_plane = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "creo:actdatums:surface#9");
        if trailing {
            assert!(active_plane.is_none());
            assert!(result.report().losses.iter().any(|loss| loss.code
                == crate::loss::CreoLossCode::ActiveBoundaryPlaneUnresolved.kind()
                && loss.message.contains('9')));
        } else {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
                active_plane.expect("source-owned boundary plane").geometry
            else {
                panic!("plane chart");
            };
            assert_eq!(<[f64; 3]>::from(plane.origin().get()), [0.0, 3.0, 4.0]);
            assert!(plane.frame().axis().as_raw().z < -0.999_999_999);
        }
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id.as_str() == "creo:visibgeom:surface#7");
        if trailing {
            assert!(surface.is_none_or(|surface| matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )));
            assert!(result.report().losses.iter().any(|loss| loss.code
                == crate::loss::CreoLossCode::RevolutionCarrierUnresolved.kind()
                && loss.message.contains('7')));
        } else {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                surface.expect("named cylinder").geometry
            else {
                panic!("cylinder carrier");
            };
            assert_eq!(cylinder.radius().get(), 2.0);
            assert_eq!(<[f64; 3]>::from(cylinder.origin().get()), [0.0, 3.0, 4.0]);
        }
    }
    for trailing in [false, true] {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend([7, 0x24, 4, 0x01, 0, 0]);
        payload.extend(envelope);
        payload.push(0xe3);
        payload.extend(&frame);
        if trailing {
            payload.push(0x18);
        }
        payload.extend([0x2f, 0, 0, 0xe3]);
        payload.extend(b"crv_array\0\xf3\xf8\0");
        let result = decode(build_prt("integration", &[("ND:0:VisibGeom:0", payload)]));
        assert_valid(&result);
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id.as_str() == "creo:visibgeom:surface#7");
        if trailing {
            assert!(surface.is_none_or(|surface| matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )));
            assert!(result.report().losses.iter().any(|loss| loss.code
                == crate::loss::CreoLossCode::RevolutionCarrierUnresolved.kind()
                && loss.message.contains('7')));
        } else {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                surface.expect("inline cylinder").geometry
            else {
                panic!("cylinder carrier");
            };
            assert_eq!(cylinder.radius().get(), 2.0);
            assert_eq!(<[f64; 3]>::from(cylinder.origin().get()), [0.0, 3.0, 4.0]);
        }
    }
    let mut sampled = b"topol_ref_data\0".to_vec();
    sampled.extend([13, 0, 4, 1, 0xf6, 0xfc, 2]);
    sampled.extend([
        0x18, 0xe4, 0x13, 0x18, 0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x2f, 0x14, 0, 0x13, 0x2f, 0x14, 0,
    ]);
    sampled.extend([11, 9, 13, 13, 0, 0, 0xe3, 0xe1, 0xe3]);
    let samples = crate::decode::with_service_context(|ctx| {
        crate::curve::two_chart_pcurve_samples(
            ctx,
            &sampled,
            Some(&std::collections::BTreeSet::from([11, 9])),
            &mut Vec::new(),
        )
    })
    .expect("counted endpoint charts");
    assert_eq!(samples.len(), 1);
    assert_eq!(
        samples[0].samples[1][0],
        [f64::from_bits(0x3c80_0000_0000_0000), 5.0]
    );
}
#[test]
fn angular_wall_chart_pipeline_requires_a_complete_rotation() {
    fn scalar(bytes: &mut Vec<u8>, value: f64) {
        let raw = value.to_be_bytes();
        if value == 0.0 {
            bytes.push(0x18);
        } else if value == 1.0 {
            bytes.push(0x0f);
        } else if value == -0.6 {
            assert_eq!(&raw[..2], &[0xbf, 0xe3]);
            bytes.push(0xb6);
            bytes.extend_from_slice(&raw[2..]);
        } else {
            bytes.push(if raw[0] == 0x3f { 0x41 } else { 0x2d });
            bytes.extend_from_slice(&raw[1..]);
        }
    }
    for complete in [true, false] {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend_from_slice(&[9, 0x22, 4, 1, 1, 0]);
        for value in [0.0, 0.0, 4.0, 6.0, 7.0, 11.0, 13.0, 11.0, 15.8, 16.6] {
            scalar(&mut payload, value);
        }
        payload.push(0xe3);
        for value in [
            1.0, 0.0, 0.0, 0.0, 0.8, -0.6, 0.0, 0.6, 0.8, 7.0, 11.0, 13.0,
        ] {
            scalar(&mut payload, value);
        }
        if !complete {
            payload.push(0xff);
        }
        payload.extend_from_slice(b"\xe3crv_array\0\xf3\xf8\0");
        let result = decode(build_prt("integration", &[("ND:0:VisibGeom:0", payload)]));
        let plane = result.ir().geometry.surfaces.iter().find_map(|surface| {
            if surface.id.as_str() != "creo:visibgeom:surface#9" {
                return None;
            }
            match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                _ => None,
            }
        });
        if complete {
            let plane = plane.expect("complete wall rotation");
            assert_eq!(plane.origin().get(), [7.0, 11.0, 13.0].into());
            let normal = plane.frame().axis().as_raw();
            assert!(normal.x.abs() < 1.0e-12);
            assert!((normal.y + 0.6).abs() < 1.0e-12);
            assert!((normal.z - 0.8).abs() < 1.0e-12);
        } else {
            assert!(plane.is_none());
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.kind()
                    && loss.message.contains('9')
            }));
        }
        assert_valid(&result);
    }
}

#[test]
fn angular_wall_envelope_arbitrates_between_rotation_and_support_frame() {
    fn scalar(bytes: &mut Vec<u8>, value: f64) {
        let raw = value.to_be_bytes();
        if value == 0.0 {
            bytes.push(0x18);
        } else if value == 1.0 {
            bytes.push(0x0f);
        } else if raw[0] == 0xbf && (0xdf..=0xfc).contains(&raw[1]) {
            // Negative values between about -0.49 and -1.9 are dictionary
            // tokens: the opener carries the second IEEE byte.
            bytes.push(raw[1] - 0x2d);
            bytes.extend_from_slice(&raw[2..]);
        } else {
            bytes.push(if raw[0] == 0x3f { 0x28 } else { 0x2d });
            bytes.extend_from_slice(&raw[1..]);
        }
    }
    // The envelope of the rectangle `rect` under the angular chart whose first
    // two columns are `rotation`'s and whose origin is `origin`.
    fn envelope(rotation: [f64; 9], origin: [f64; 3], rect: [f64; 4]) -> [f64; 10] {
        let [u0, v0, u1, v1] = rect;
        let corner = |u: f64, v: f64| -> [f64; 3] {
            std::array::from_fn(|axis| {
                origin[axis] + u * rotation[axis * 3] + v * rotation[axis * 3 + 1]
            })
        };
        let corners = [
            corner(u0, v0),
            corner(u0, v1),
            corner(u1, v0),
            corner(u1, v1),
        ];
        let mut values = [0.0; 10];
        values[..4].copy_from_slice(&rect);
        for axis in 0..3 {
            values[4 + axis] = corners
                .iter()
                .map(|point| point[axis])
                .fold(f64::INFINITY, f64::min);
            values[7 + axis] = corners
                .iter()
                .map(|point| point[axis])
                .fold(f64::NEG_INFINITY, f64::max);
        }
        values
    }
    // Both readings below decode the same bytes: the support-frame production
    // reads `wall`'s first row as zero and negates the origin, so its chart
    // differs from the angular chart, which owns the stored envelope.
    let wall = [1.0, 0.0, 0.0, 0.0, 0.8, -0.6, 0.0, 0.6, 0.8];
    // A rotation about Z; the production's chart is the mirror of the angular
    // chart, and over a rectangle centred on the origin both span one box.
    let turn = [0.8, -0.6, 0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 1.0];
    let cases = [
        // (rotation, origin, rectangle, outcome)
        (wall, [7.0, 11.0, 13.0], [0.0, 0.0, 4.0, 6.0], "rotation"),
        (wall, [0.0, 0.0, 0.0], [0.0, 0.0, 4.0, 6.0], "rotation"),
        (turn, [0.0, 0.0, 0.0], [-1.0, -1.0, 1.0, 1.0], "refused"),
    ];
    for (rotation, origin, rect, outcome) in cases {
        let mut payload = b"srf_array\0\xf8\x01".to_vec();
        payload.extend_from_slice(&[9, 0x22, 4, 1, 1, 0]);
        for value in envelope(rotation, origin, rect) {
            scalar(&mut payload, value);
        }
        payload.push(0xe3);
        for value in rotation.into_iter().chain(origin) {
            scalar(&mut payload, value);
        }
        payload.extend_from_slice(b"\xe3crv_array\0\xf3\xf8\0");
        let result = decode(build_prt("integration", &[("ND:0:VisibGeom:0", payload)]));
        assert_valid(&result);
        let plane = result.ir().geometry.surfaces.iter().find_map(|surface| {
            if surface.id.as_str() != "creo:visibgeom:surface#9" {
                return None;
            }
            match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                _ => None,
            }
        });
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("Plane 9 local system"))
            .collect::<Vec<_>>();
        match outcome {
            "rotation" => {
                let plane = plane.expect("rotation kept");
                assert_eq!(plane.origin().get(), origin.into());
                let normal = plane.frame().axis().as_raw();
                assert!(normal.x.abs() < 1.0e-12);
                assert!((normal.y + 0.6).abs() < 1.0e-12);
                assert!((normal.z - 0.8).abs() < 1.0e-12);
                assert!(losses.is_empty());
            }
            _ => {
                // Both reproduce the envelope with different charts: no
                // carrier, the bytes stay native, and one attributed loss.
                // The rotation and the production are both refused, so the
                // frame bytes stay in the native parameter body. The flat
                // envelope still yields its axis-aligned plane; neither
                // chart's reference direction is used.
                let native = result
                    .ir()
                    .native
                    .namespace_any("creo")
                    .expect("native Creo");
                let local_system = native.arenas()["plane_local_systems"]
                    .first()
                    .expect("retained local system");
                assert!(local_system.fields().expect("fields")["u_axis"].is_null());
                let body = crate::test_support::native_bytes(
                    &local_system.fields().expect("fields")["body"],
                );
                let mut frame = Vec::new();
                for value in rotation.into_iter().chain(origin) {
                    scalar(&mut frame, value);
                }
                assert!(body.ends_with(&frame));
                let plane = plane.expect("envelope-only plane");
                assert_eq!(plane.origin().get(), [0.0, 0.0, 0.0].into());
                assert_eq!(losses.len(), 1);
                assert_eq!(
                    losses[0].code,
                    crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.kind()
                );
            }
        }
    }
}

#[test]
fn positive_lower_bend_pipeline_reconciles_named_and_inline_carriers() {
    fn scalar(bytes: &mut Vec<u8>, value: f64) {
        if value == 0.0 {
            bytes.push(0x18);
            return;
        }
        let raw = value.to_be_bytes();
        bytes.push(if raw[0] == 0x3f { 0x28 } else { 0x2d });
        bytes.extend_from_slice(&raw[1..]);
    }
    let lower = 0.7_f64;
    let radius = 4.0;
    let mut envelope = Vec::new();
    scalar(&mut envelope, lower);
    scalar(&mut envelope, 0.0);
    envelope.push(0x12);
    for value in [
        5.0,
        7.0,
        11.0 + radius * lower.sin(),
        13.0,
        7.0 + radius * lower.cos(),
        11.0 + radius,
        18.0,
    ] {
        scalar(&mut envelope, value);
    }
    let mut matrix = vec![0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f];
    for value in [7.0, 11.0, 13.0] {
        scalar(&mut matrix, value);
    }
    for section in ["VisibGeom", "ActDatums"] {
        for agrees in [true, false] {
            let encoded_radius = if agrees {
                [0x2f, 0x10, 0]
            } else {
                [0x2f, 0x14, 0]
            };
            let mut payload = b"srf_array\0\xf8\x02".to_vec();
            payload.extend_from_slice(&[9, 0x24, 4, 0xf6, 1, 11]);
            payload.extend_from_slice(&envelope);
            payload.extend_from_slice(
                b"\xe0\0srf_prim_ptr(cylinder)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
            );
            payload.extend_from_slice(&matrix);
            payload.extend_from_slice(b"\xe0\x02radius\0");
            payload.extend_from_slice(&encoded_radius);
            payload.extend_from_slice(b"\xf1\xf7\x0e\xe3");
            payload.extend_from_slice(&[11, 0x24, 4, 0xf6, 1, 0]);
            payload.extend_from_slice(&envelope);
            payload.extend_from_slice(b"\xf7\x25\xe3");
            payload.extend_from_slice(&matrix);
            payload.extend_from_slice(&encoded_radius);
            payload.extend_from_slice(b"\xe3crv_array\0\xf3\xf8\0");
            let result = decode(build_prt(
                "integration",
                &[(&format!("ND:0:{section}:0"), payload)],
            ));
            let cylinders = result
                .ir()
                .geometry
                .surfaces
                .iter()
                .filter_map(|surface| match &surface.geometry {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                        Some(cylinder)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            if agrees {
                assert_eq!(cylinders.len(), 2);
                for cylinder in cylinders {
                    assert_eq!(cylinder.origin().get(), [7.0, 11.0, 13.0].into());
                    assert_eq!(cylinder.radius().get(), radius);
                    assert_eq!(*cylinder.frame().axis().as_raw(), [0.0, 0.0, 1.0].into());
                    assert_eq!(
                        *cylinder.frame().reference().as_raw(),
                        [1.0, 0.0, 0.0].into()
                    );
                    let frame = crate::surface::PositionalCylinderFrame::new(
                        [7.0, 11.0, 13.0],
                        [0.0, 0.0, 1.0],
                        [1.0, 0.0, 0.0],
                        radius,
                        None,
                    )
                    .expect("signed cylinder");
                    assert_eq!(
                        crate::surface::cylinder_frame_readers::rotation_cylinder_parameter_bounds(
                            &envelope, frame,
                        ),
                        Some([[lower, std::f64::consts::FRAC_PI_2], [0.0, 5.0]])
                    );
                }
            } else {
                assert!(cylinders.is_empty());
                assert!(result.report().losses.iter().any(|loss| {
                    loss.code
                        == crate::loss::CreoLossCode::CylinderRotationEnvelopeUnresolved.kind()
                        && loss.message.contains("11")
                }));
            }
            assert_valid(&result);
        }
    }
}
fn nist_ctc_01_rounded_hexagon_has_oblique_cylinder_intersection(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    for (curve_id, faces) in [
        (2445, [2283, 2308]),
        (2446, [2308, 2303]),
        (2447, [2303, 2298]),
        (2448, [2298, 2293]),
        (2449, [2288, 2283]),
        (2450, [2293, 2288]),
    ] {
        let curve = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("creo:visibgeom:curve#{curve_id}"))
            .expect("rounded-hexagon edge");
        assert!(matches!(
            curve.geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_)
            )
        ));
        for face in faces {
            assert!(geometry
                .faces
                .iter()
                .any(|item| item.id.as_str() == format!("creo:visibgeom:face#{face}")));
            assert!(geometry
                .pcurves
                .iter()
                .any(|pcurve| pcurve.id.as_str()
                    == format!("creo:visibgeom:pcurve#{curve_id}:{face}")));
        }
    }
}

fn nist_ctc_01_cylinder_intersections_have_surface_curves(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    for (curve_id, face_id) in [
        (1797, 1053),
        (1800, 1058),
        (1803, 1043),
        (1806, 1048),
        (1796, 1257),
        (1796, 1277),
        (1799, 1262),
        (1799, 1282),
        (1802, 1267),
        (1802, 1287),
        (1805, 1272),
        (1805, 1292),
    ] {
        let curve = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("creo:visibgeom:curve#{curve_id}"))
            .expect("intersection curve");
        assert!(matches!(
            curve.geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_)
            )
        ));
        assert!(geometry
            .faces
            .iter()
            .any(|face| { face.id.as_str() == format!("creo:visibgeom:face#{face_id}") }));
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| {
                pcurve.id.as_str() == format!("creo:visibgeom:pcurve#{curve_id}:{face_id}")
            })
            .expect("intersection surface curve");
        assert!(matches!(
            pcurve.geometry,
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarNurbs { .. }
        ));
    }
}

fn nist_ctc_01_cone_seams_follow_the_stored_generators(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    for (curve_id, faces) in [(2146, [2151, 2169]), (2187, [2192, 2210])] {
        let curve = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("creo:visibgeom:curve#{curve_id}"))
            .expect("cone generator");
        assert!(matches!(
            curve.geometry,
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Line(_)
            )
        ));
        for face_id in faces {
            assert!(geometry
                .faces
                .iter()
                .any(|face| face.id.as_str() == format!("creo:visibgeom:face#{face_id}")));
            assert!(geometry.pcurves.iter().any(|pcurve| pcurve.id.as_str()
                == format!("creo:visibgeom:pcurve#{curve_id}:{face_id}")));
        }
    }
}

fn nist_ctc_01_top_plane_keeps_its_boundary_and_holes(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#2298")
        .expect("rounded hexagon carrier");
    assert!(matches!(
        surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    ));
    let face = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "creo:visibgeom:face#106")
        .expect("top plane");
    assert_eq!(face.loops.stated().count(), 12);
    let outer = geometry
        .loops
        .iter()
        .find(|lp| lp.id.as_str() == "creo:visibgeom:loop#106")
        .expect("top boundary");
    assert_eq!(outer.coedges().len(), 44);
    let point = geometry
        .points
        .iter()
        .find(|point| point.id.as_str() == "creo:visibgeom:point#172")
        .expect("hexagon vertex")
        .position()
        .get();
    assert!(point.x.abs() < 1.0e-9);
    assert!((point.y - 110.0 / 3.0_f64.sqrt()).abs() < 1.0e-9);
    assert!(point.z.abs() < 1.0e-9);
}

fn nist_ctc_01_end_face_keeps_its_cut_boundaries(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let face = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "creo:visibgeom:face#254")
        .expect("end plane");
    assert_eq!(face.loops.stated().count(), 3);
    for face_id in [3741, 3743, 3745, 3765] {
        assert!(geometry
            .faces
            .iter()
            .any(|face| face.id.as_str() == format!("creo:visibgeom:face#{face_id}")));
    }
}

fn nist_ctc_01_planar_face_keeps_both_bores(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let face = geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "creo:visibgeom:face#240")
        .expect("planar face between the two bores");
    assert_eq!(face.surface.as_str(), "creo:visibgeom:surface#240");
    assert_eq!(face.loops.stated().count(), 3);
    let edges: std::collections::BTreeSet<_> = face
        .loops
        .stated()
        .flat_map(|loop_id| {
            let lp = geometry
                .loops
                .iter()
                .find(|lp| &lp.id == loop_id)
                .expect("loop");
            lp.coedges().iter().map(|coedge_id| {
                &geometry
                    .coedges
                    .iter()
                    .find(|coedge| &coedge.id == coedge_id)
                    .expect("coedge")
                    .edge
            })
        })
        .collect();
    for edge in [122, 651, 2177, 2178, 2218, 2219] {
        assert!(edges
            .iter()
            .any(|id| id.as_str() == format!("creo:visibgeom:edge#{edge}")));
    }
    for (curve_id, x) in [(2177, -30.0), (2218, 30.0)] {
        let curve = geometry
            .curves
            .iter()
            .find(|curve| curve.id.as_str() == format!("creo:visibgeom:curve#{curve_id}"))
            .expect("bore boundary curve");
        let cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle),
        ) = &curve.geometry
        else {
            panic!("bore boundary must be circular");
        };
        let center: [f64; 3] = circle.center().get().into();
        for (actual, expected) in center.into_iter().zip([x, -125.0, -25.0]) {
            assert!((actual - expected).abs() < 1.0e-9);
        }
        assert!((circle.radius().get() - 10.0).abs() < 1.0e-9);
    }
}

fn nist_ctc_01_boundary_planes_keep_step_orientation(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    for id in [228, 252] {
        let face = geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == format!("creo:visibgeom:face#{id}"))
            .expect("boundary face");
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .expect("face surface");
        let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
        ) = &surface.geometry
        else {
            panic!("boundary plane");
        };
        let normal = *plane.frame().axis().as_raw();
        let oriented = match face.sense {
            cadmpeg_ir::topology::Sense::Forward => normal,
            cadmpeg_ir::topology::Sense::Reversed => normal.scale(-1.0),
        };
        assert!((oriented.x).abs() < 1.0e-12);
        assert!((oriented.y + 1.0).abs() < 1.0e-12);
        assert!((oriented.z).abs() < 1.0e-12);
    }
}

fn nist_ctc_01_cut_caps_keep_disjoint_boundaries(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let faces: Vec<_> = geometry
        .faces
        .iter()
        .filter(|face| face.surface.as_str() == "creo:visibgeom:surface#3682")
        .collect();
    assert_eq!(faces.len(), 2);
    for (outer, edge_count) in [(3683, 12), (3695, 20)] {
        let lp = geometry
            .loops
            .iter()
            .find(|lp| {
                faces
                    .iter()
                    .any(|face| face.loops.stated().any(|id| id == &lp.id))
                    && lp.coedges().iter().any(|id| {
                        geometry.coedges.iter().any(|coedge| {
                            &coedge.id == id
                                && coedge.edge.as_str() == format!("creo:visibgeom:edge#{outer}")
                        })
                    })
            })
            .expect("cut cap loop");
        assert_eq!(lp.coedges().len(), edge_count);
    }
}

fn nist_ctc_01_disjoint_planar_regions_keep_their_bores(result: &EditableDecodeResult) {
    let geometry = &result.ir().geometry;
    let faces: Vec<_> = geometry
        .faces
        .iter()
        .filter(|face| face.surface.as_str() == "creo:visibgeom:surface#158")
        .collect();
    assert_eq!(faces.len(), 4);
    for (outer, hole) in [(182, 163), (998, 159), (1006, 165), (1014, 161)] {
        let matching: Vec<_> = faces
            .iter()
            .filter(|face| {
                let edge_ids: std::collections::BTreeSet<_> = face
                    .loops
                    .stated()
                    .flat_map(|loop_id| {
                        let lp = geometry
                            .loops
                            .iter()
                            .find(|lp| &lp.id == loop_id)
                            .expect("face loop");
                        lp.coedges().iter().map(|coedge_id| {
                            &geometry
                                .coedges
                                .iter()
                                .find(|coedge| &coedge.id == coedge_id)
                                .expect("loop coedge")
                                .edge
                        })
                    })
                    .collect();
                edge_ids
                    .iter()
                    .any(|edge| edge.as_str() == format!("creo:visibgeom:edge#{outer}"))
                    && edge_ids
                        .iter()
                        .any(|edge| edge.as_str() == format!("creo:visibgeom:edge#{hole}"))
            })
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].loops.stated().count(), 2);
    }
}

/// The native model has a 2 mm blind cut that its STEP twin lacks. The cut
/// removes its bottom faces' area times its depth from the STEP volume.
fn nist_ctc_01_closed_solid_volume_accounts_for_native_blind_cut(result: &EditableDecodeResult) {
    const UNOWNED_SOURCE_FACES: [u32; 4] = [336, 409, 476, 543];
    const STEP_TWIN_VOLUME_MM3: f64 = 14_644_820.506;
    const CUT_BOTTOM_SURFACE: &str = "creo:visibgeom:surface#3682";
    const NATIVE_CUT_DEPTH_MM: f64 = 2.0;
    const FEATURE_LENGTH_TOLERANCE_MM: f64 = 1.0e-12;

    assert!(result.report().geometry_transferred());

    let ir = result.ir();
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one native body");
    };
    assert!(matches!(&body.kind, BodyKind::Solid));

    let native = ir
        .native
        .namespace_any("creo")
        .expect("native Creo records");
    let surface_rows = native.arenas().get("surface_rows").expect("surface rows");
    let surface_parameters = native
        .arenas()
        .get("surface_parameters")
        .expect("surface parameters");
    let unowned_surface_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::CreoLossCode::TopologyExplicitUnownedSurface.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(unowned_surface_losses.len(), UNOWNED_SOURCE_FACES.len());
    for face_id in UNOWNED_SOURCE_FACES {
        let face_identity = format!("creo:visibgeom:face#{face_id}");
        for region in ir.geometry.stated_body_regions(&body.id) {
            for shell_id in &region.stated_shells().cloned().collect::<Vec<_>>() {
                assert!(ir
                    .geometry
                    .stated_shell_faces(shell_id)
                    .all(|shell_face| shell_face.id.as_str() != face_identity));
            }
        }

        let surface_row_identity = format!("creo:visibgeom:surface_row#{face_id}");
        assert!(surface_rows
            .iter()
            .any(|record| record.id() == surface_row_identity));
        let surface_parameter_identity = format!("creo:visibgeom:surface_parameter#{face_id}");
        assert!(surface_parameters
            .iter()
            .any(|record| record.id() == surface_parameter_identity));

        let face_loss_fragment = format!("source face {face_id}");
        assert_eq!(
            unowned_surface_losses
                .iter()
                .filter(|loss| loss.message.contains(&face_loss_fragment))
                .count(),
            1
        );
    }

    let cut = design::extrude(design::feature(ir, 3646));
    assert!(matches!(
        cut.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(matches!(
        &cut.profile.picks,
        Picks::Named(picks)
            if matches!(
                &picks.as_slice()[0].target,
                PickTarget::Sketch(sketch) if sketch.as_str() == "creo:model:sketch#3646"
            )
    ));
    let Some(Span::Between { start, end }) = &cut.span else {
        panic!("feature 3646 has a blind termination: {:#?}", cut.span);
    };
    assert_eq!(**start, Limit::AtOrigin);
    let Limit::Amount(Dimension::Literal(length)) = &**end else {
        panic!("feature 3646 has a blind termination: {end:#?}");
    };
    let cut_depth_mm = length.get();
    assert!((cut_depth_mm - NATIVE_CUT_DEPTH_MM).abs() <= FEATURE_LENGTH_TOLERANCE_MM);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("measure context");
    let report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: result.report().geometry_transferred(),
        },
        MeasureOptions::default(),
    )
    .measure(&ctx, &Selection::default())
    .expect("measure CTC-01 body");

    let [measured_body] = report.bodies().as_slice() else {
        panic!("one measured body");
    };
    assert!(matches!(measured_body.kind(), BodyKind::Solid));
    assert!(!measured_body.shells().is_empty());
    assert!(measured_body.shells().iter().all(|shell| *shell.closed()));
    let measured_volume = measured_body
        .volume()
        .as_ref()
        .and_then(cadmpeg_measure::value::Quantity::measured)
        .expect("closed native body has a measured volume");

    let bottom_faces = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.surface.as_str() == CUT_BOTTOM_SURFACE)
        .map(|face| face.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(bottom_faces.len(), 2);
    let face_report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: result.report().geometry_transferred(),
        },
        MeasureOptions::default(),
    )
    .measure(
        &ctx,
        &Selection {
            faces: bottom_faces,
            ..Selection::default()
        },
    )
    .expect("measure CTC-01 cut bottoms");
    ctx.finish_session()
        .expect("measurement session stays unrefused");
    let (bottom_area_mm2, bottom_area_error_mm2) =
        face_report
            .faces()
            .iter()
            .fold((0.0, 0.0), |(value, error), face| {
                let area = face
                    .measures()
                    .area()
                    .measured()
                    .expect("measured cut bottom");
                (
                    value + area.value().value.get(),
                    error + area.numeric_error().get() + area.model_uncertainty().get(),
                )
            });
    let cut_volume_mm3 = cut_depth_mm * bottom_area_mm2;
    let expected_volume_mm3 = STEP_TWIN_VOLUME_MM3 - cut_volume_mm3;
    let measurement_error_mm3 = measured_volume.numeric_error().get()
        + measured_volume.model_uncertainty().get()
        + cut_depth_mm * bottom_area_error_mm2;
    assert!(measurement_error_mm3 < cut_volume_mm3);
    assert!(
        (measured_volume.value().value.get() - expected_volume_mm3).abs() <= measurement_error_mm3,
        "measured volume agrees with STEP volume less the native cut within measurement error"
    );
}
