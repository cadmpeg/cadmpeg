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
    let (sin, cos) = (0.5 + std::f64::consts::FRAC_PI_4).sin_cos();
    let expected = cadmpeg_ir::math::Point3::new(cos, 4.0, -sin);
    assert!(point.distance(expected) < 1.0e-12, "{point:?}");
}

#[test]
fn extrusion_and_offset_directrix_resolve_through_b5_class_25_sampled_map() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 0x100, &b5_plane_payload([0.0; 3]));
    append_b5_record(
        &mut bytes,
        0x21,
        0x140,
        &b5_linear_pcurve_payload_with_knots(0x100, [0.0, 10.0], [2.0, 2.0], [0.0, 10.0]),
    );
    append_b5_record(
        &mut bytes,
        0x21,
        0x142,
        &b5_linear_pcurve_payload_with_knots(0x100, [0.0, 10.0], [2.0, 2.0], [0.0, 10.0]),
    );

    // b5 03 25 sampled parameter map (identical layout to a8 03 25):
    // 82 <ref1=0x140> <ref2=0x142> 81 15 <ref_lo> <ref_hi> <fit> <co_lo> <co_hi>
    // <count=2 -> 0x09> <ref_samples[2]> <co_samples[2]> <active_lo> <active_hi> <fit> 01
    let mut map = vec![0x82, 0x18, 0x40, 0x01, 0x18, 0x42, 0x01, 0x81, 0x15];
    for value in [0.0, 10.0, 1.0e-6, 0.0, 10.0] {
        map.extend_from_slice(&le_f64(value));
    }
    map.push(0x82); // object_ref count = 2 (0x80 + 2)
    for value in [0.0, 10.0, 0.0, 10.0, 0.0, 10.0, 1.0e-6] {
        map.extend_from_slice(&le_f64(value));
    }
    map.push(0x01);
    append_b5_record(&mut bytes, 0x25, 0x150, &map);

    // Direct b5 03 2c extrusion over b5 03 25 directrix along +Z.
    let mut extrusion = vec![0x81, 0x18, 0x50, 0x01];
    for value in [0.0, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, 0.0, 10.0] {
        extrusion.extend_from_slice(&le_f64(value));
    }
    extrusion.extend_from_slice(&[0x05, 0x05]);
    append_b5_record(&mut bytes, 0x2c, 0x160, &extrusion);

    // Planar offset curve b5 03 14 over b5 03 25 directrix, then extrusion b5 03 2c.
    let mut offset_curve = vec![0x81, 0x18, 0x50, 0x01];
    for value in [0.0, 10.0] {
        offset_curve.extend_from_slice(&le_f64(value));
    }
    offset_curve.push(0x05);
    for value in [1.5, 0.0, 0.0, 1.0, 0.0, 10.0] {
        offset_curve.extend_from_slice(&le_f64(value));
    }
    append_b5_record(&mut bytes, 0x14, 0x170, &offset_curve);

    let mut offset_extrusion = vec![0x81, 0x18, 0x70, 0x01];
    for value in [0.0, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, 0.0, 10.0] {
        offset_extrusion.extend_from_slice(&le_f64(value));
    }
    offset_extrusion.extend_from_slice(&[0x05, 0x05]);
    append_b5_record(&mut bytes, 0x2c, 0x180, &offset_extrusion);

    let (direct, offset) = crate::test_support::with_service_context(|ctx| {
        let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
        let mut refusals = crate::nurbs::LaneRefusals::new();
        let graph = crate::families::b5::graph::targeted_geometry_graph_from_frames(
            ctx,
            &bytes,
            &frames,
            &mut refusals,
        )
        .expect("parse graph with b5 class 25 directrix")
        .expect("geometry graph");
        let direct = crate::families::b5::transfer::resolved_extrusion_surface(
            ctx,
            &graph,
            0x160,
            &mut refusals,
        )
        .expect("resolve direct extrusion")
        .expect("direct extrusion construction");
        let offset = crate::families::b5::transfer::resolved_extrusion_surface(
            ctx,
            &graph,
            0x180,
            &mut refusals,
        )
        .expect("resolve offset extrusion")
        .expect("offset extrusion construction");
        (direct, offset)
    });

    assert_eq!(direct.directrix_object_id, 0x150);
    assert_eq!(direct.parameter_bounds[0].endpoints(), [0.0, 10.0]);
    assert_eq!(direct.parameter_bounds[1].endpoints(), [0.0, 5.0]);
    assert!(matches!(
        direct.directrix,
        crate::families::b5::transfer::ResolvedExtrusionDirectrix::SurfaceCurve { .. }
    ));

    assert_eq!(offset.directrix_object_id, 0x170);
    assert_eq!(offset.parameter_bounds[0].endpoints(), [0.0, 10.0]);
    assert_eq!(offset.parameter_bounds[1].endpoints(), [0.0, 5.0]);
    assert!(matches!(
        offset.directrix,
        crate::families::b5::transfer::ResolvedExtrusionDirectrix::Offset { distance, .. }
            if (distance.get() - 1.5).abs() < 1.0e-12
    ));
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
