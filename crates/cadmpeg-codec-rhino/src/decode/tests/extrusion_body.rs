// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_archive as support;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::topology::{BodyKind, LoopBoundaryRole, Sense};

fn decode(payload: &[u8]) -> DecodeResult {
    let record = support::object_record(0x10, support::EXTRUSION_CLASS, payload);
    let result = crate::RhinoCodec
        .decode(
            &mut std::io::Cursor::new(support::archive(&[record])),
            &DecodeOptions::default(),
        )
        .expect("the extrusion decodes");
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
    result
}

#[test]
fn a_closed_extrusion_with_both_caps_is_one_solid() {
    for (with_hole, faces) in [(false, 3), (true, 4)] {
        let payload = crate::extrusion::tests::archive_payload(3, [true, true], with_hole, false);
        let result = decode(&payload);
        let geometry = &result.ir().geometry;
        let [body] = geometry.bodies.as_slice() else {
            panic!("one body");
        };
        assert_eq!(body.kind, BodyKind::Solid);
        assert_eq!(geometry.shells.len(), 1);
        assert_eq!(geometry.faces.len(), faces);
        for edge in &geometry.edges {
            let uses = geometry.coedges.iter().filter(|use_| use_.edge == edge.id);
            assert_eq!(uses.count(), 2, "{}", edge.id);
        }
    }
}

#[test]
fn extrusion_caps_build_outer_and_hole_loops_with_opposite_face_senses() {
    for (caps, kind) in [
        ([true, false], BodyKind::Sheet),
        ([false, true], BodyKind::Sheet),
        ([true, true], BodyKind::Solid),
    ] {
        let payload = crate::extrusion::tests::archive_payload(3, caps, true, false);
        let result = decode(&payload);
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies[0].kind, kind);
        for (cap, sense) in [Sense::Reversed, Sense::Forward].into_iter().enumerate() {
            let suffix = format!(".cap-{cap}");
            let face = geometry
                .faces
                .iter()
                .find(|face| face.id.as_str().ends_with(&suffix));
            assert_eq!(face.is_some(), caps[cap]);
            if let Some(face) = face {
                assert_eq!(face.sense, sense);
                let loops = geometry.loops.iter().filter(|loop_| loop_.face == face.id);
                assert_eq!(loops.count(), 2);
                let roles = face
                    .loops
                    .stated()
                    .map(|id| (id.as_str().ends_with(".profile-0"), face.loop_role(id)));
                assert_eq!(
                    roles.collect::<Vec<_>>(),
                    [
                        (true, LoopBoundaryRole::Outer),
                        (false, LoopBoundaryRole::Inner)
                    ]
                );
            }
        }
    }
}

#[test]
fn a_side_surface_and_its_construction_hold_the_edges_of_the_side() {
    use crate::extrusion::tests::{capped_payload_with_frame, Frame};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;
    use cadmpeg_ir::eval::{model_curve_point_by_id, model_surface_point_by_id};

    for (name, frame, translated) in [
        ("plain", Frame::default(), true),
        (
            "transposed",
            Frame {
                transposed: true,
                ..Frame::default()
            },
            true,
        ),
        (
            "mitered end",
            Frame {
                end_miter: Some([0.6, 0.0, 0.8]),
                ..Frame::default()
            },
            false,
        ),
    ] {
        let result = decode(&capped_payload_with_frame(&frame));
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.procedural_surfaces.len(), usize::from(translated));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(result.ir());
        let side = geometry
            .faces
            .iter()
            .find(|face| face.id.as_str().ends_with(".lateral-0"))
            .expect("a side face");
        assert_eq!(side.sense, Sense::Forward);
        let uses = geometry
            .coedges
            .iter()
            .filter(|use_| side.loops.stated().any(|id| *id == use_.owner_loop));
        let mut sides = 0;
        for coedge in uses {
            sides += 1;
            let use_ = &coedge.pcurves[0];
            let pcurve = geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == use_.pcurve)
                .expect("a pcurve");
            let edge = geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .expect("an edge");
            let curve = edge.curve().expect("an edge curve");
            let [start, end] = use_.parameter_range.expect("a use range").endpoints();
            for step in 0..=8 {
                let at = start + (end - start) * f64::from(step) / 8.0;
                let uv = pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, at)
                    .expect("a pcurve point")
                    .get();
                let on_side = model_surface_point_by_id(
                    EvaluationAdmission::Standard,
                    &index,
                    &side.surface,
                    uv.u,
                    uv.v,
                )
                .expect("a surface point");
                let on_edge =
                    model_curve_point_by_id(EvaluationAdmission::Standard, &index, curve, at)
                        .expect("an edge point");
                let gap = on_side.distance(on_edge.get());
                assert!(gap < 1.0e-9, "{name}: {gap} at {at} of {}", coedge.id);
            }
        }
        assert_eq!(sides, 4);
    }
}
