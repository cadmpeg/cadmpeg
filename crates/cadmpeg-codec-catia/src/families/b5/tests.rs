// SPDX-License-Identifier: Apache-2.0
//! Record-decoder tests for the `b5` family over synthetic byte fixtures.

use crate::families::object_frames::object_stream_frames;
use crate::test_support::test_b5::{
    append_b5_record, b5_linear_pcurve_payload_with_knots, b5_plane_payload,
};
use crate::test_support::test_bytes::le_f64;

#[test]
fn revolution_profile_resolves_through_a_wrapped_plane_pcurve() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 0x100, &b5_plane_payload([0.0; 3]));
    append_b5_record(
        &mut bytes,
        0x21,
        0x140,
        &b5_linear_pcurve_payload_with_knots(0x100, [3.0, 5.0], [1.0, 3.0], [1.0, 5.0]),
    );
    let mut wrapper = vec![0x81, 0x18, 0x40, 0x01, 0x81, 0x01];
    for value in [3.0, 5.0, 0.0] {
        wrapper.extend_from_slice(&le_f64(value));
    }
    wrapper.push(0x01);
    append_b5_record(&mut bytes, 0x24, 0x150, &wrapper);
    let mut revolution = vec![0x81, 0x18, 0x50, 0x01];
    let angular_range = [1.0, 1.0 + std::f64::consts::PI];
    for value in [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
    ]
    .into_iter()
    .flatten()
    .chain(angular_range)
    .chain([0.0, 2.0])
    {
        revolution.extend_from_slice(&le_f64(value));
    }
    revolution.extend_from_slice(&[0x05, 0x05]);
    for value in [2.0, 1.0, 1.0, 0.0] {
        revolution.extend_from_slice(&le_f64(value));
    }
    revolution.push(0x01);
    revolution.extend_from_slice(&le_f64(1.0 + std::f64::consts::FRAC_PI_2));
    append_b5_record(&mut bytes, 0x2d, 0x160, &revolution);

    let revolution = crate::test_support::with_service_context(|ctx| {
        let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
        let mut refusals = crate::nurbs::LaneRefusals::new();
        let graph = crate::families::b5::graph::targeted_geometry_graph_from_frames(
            ctx,
            &bytes,
            &frames,
            &mut refusals,
        )
        .expect("parse the graph")
        .expect("geometry graph");
        crate::families::b5::transfer::resolved_surface_geometry(ctx, &graph, 0x160, &mut refusals)
            .expect("resolve the revolution")
            .expect("revolution geometry")
    });
    let point = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &revolution,
        4.0,
        1.0 + std::f64::consts::FRAC_PI_2,
    )
    .expect("point on the revolution")
    .get();
    // The scale halves the angle, which starts at the reference axis.
    let (sin, cos) = (0.5 + std::f64::consts::FRAC_PI_4).sin_cos();
    let expected = cadmpeg_ir::math::Point3::new(cos, 4.0, -sin);
    assert!(point.distance(expected) < 1.0e-12, "{point:?}");
}

pub(super) fn test_loop_metadata() -> crate::families::b5::graph::B5LoopMetadata {
    crate::families::b5::graph::B5LoopMetadata {
        framing_controls: [crate::families::b5::graph::controls::B5FramingControl::Control05; 2],
        extension: None,
    }
}

pub(super) fn test_loop_members(
    pcurves: &[u32],
    edges: &[u32],
) -> Vec<crate::families::b5::graph::B5LoopMember> {
    pcurves
        .iter()
        .zip(edges)
        .map(
            |(&pcurve, &edge)| crate::families::b5::graph::B5LoopMember {
                pcurve,
                edge,
                controls: [1, 1, 1],
            },
        )
        .collect()
}
