// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::edit;

use crate::families::b2::records::tests::b2_spatial_circle_stream;
use crate::test_support::test_a5a8::a5_surface_stream;
use crate::test_support::test_b2::b2_edge_node_stream;

#[test]
fn b2_spatial_circle_parser_rejects_nonorthonormal_invalid_charts_and_nonfinite_payload() {
    for scalar in [3usize, 6, 9, 11, 12] {
        let mut broken = b2_spatial_circle_stream();
        let offset = 5 + scalar * 8;
        broken[offset..offset + 8].copy_from_slice(&0.0f64.to_le_bytes());
        assert!(
            crate::families::b2::records::b2_spatial_circles(&broken).is_empty(),
            "scalar {scalar}"
        );
    }

    for scalar in [0usize, 3, 9, 10, 13] {
        let mut broken = b2_spatial_circle_stream();
        let offset = 5 + scalar * 8;
        broken[offset..offset + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(
            crate::families::b2::records::b2_spatial_circles(&broken).is_empty(),
            "nonfinite scalar {scalar}"
        );
    }
}

#[test]
fn offset_support_binding_scales_each_nurbs_parameter_domain() {
    use crate::families::b2::records::OffsetSupportBinding;
    let tiny = 1e-200_f64;
    let mut carriers = crate::test_support::with_service_context(|ctx| {
        crate::families::a5a8::records::a5_surfaces(
            ctx,
            &a5_surface_stream(),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("decode the A5 surfaces");
    let surface = &mut carriers[0].geometry;
    edit::replace(surface, |previous| {
        let mut knots = previous.u_knots().to_vec();
        {
            let knots: &mut [f64] = &mut knots;

            let lower = knots[0];
            let span = knots.last().copied().expect("nonempty knots") - lower;
            for knot in knots {
                *knot = (*knot - lower) / span * tiny;
            }
        };
        cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.u_degree(),
                knots,
                previous.u_periodic(),
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.v_degree(),
                previous.v_knots().to_vec(),
                previous.v_periodic(),
            ),
            previous.pole_grid().clone(),
            previous.normal_reversed(),
        )
    })
    .unwrap();
    edit::replace(surface, |previous| {
        let mut knots = previous.v_knots().to_vec();
        {
            let knots: &mut [f64] = &mut knots;

            let lower = knots[0];
            let span = knots.last().copied().expect("nonempty knots") - lower;
            for knot in knots {
                *knot = (*knot - lower) / span * tiny;
            }
        };
        cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.u_degree(),
                previous.u_knots().to_vec(),
                previous.u_periodic(),
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.v_degree(),
                knots,
                previous.v_periodic(),
            ),
            previous.pole_grid().clone(),
            previous.normal_reversed(),
        )
    })
    .unwrap();
    let interval = |range: [f64; 2]| {
        cadmpeg_ir::scalar::IncreasingParameterInterval::new(range)
            .expect("fixture interval is finite and increasing")
    };
    let exact = crate::families::b2::records::B2OffsetSupport {
        pos: 0,
        support_id: 1,
        distance: cadmpeg_ir::scalar::FiniteReal::new(tiny).expect("finite distance"),
        u_range: interval([0.0, tiny]),
        v_range: interval([0.0, tiny]),
    };
    assert_eq!(
        crate::families::b2::records::offset_support_carriers(
            std::slice::from_ref(&exact),
            &carriers,
        ),
        [OffsetSupportBinding::Bound(0)]
    );
    let duplicate = vec![carriers[0].clone(), carriers[0].clone()];
    assert_eq!(
        crate::families::b2::records::offset_support_carriers(
            std::slice::from_ref(&exact),
            &duplicate,
        ),
        [OffsetSupportBinding::Ambiguous]
    );

    let mut outside_u = exact.clone();
    outside_u.u_range = interval([0.0, 2.0 * tiny]);
    assert_eq!(
        crate::families::b2::records::offset_support_carriers(&[outside_u], &carriers),
        [OffsetSupportBinding::Missing]
    );
    let mut outside_v = exact;
    outside_v.v_range = interval([0.0, 2.0 * tiny]);
    assert_eq!(
        crate::families::b2::records::offset_support_carriers(&[outside_v], &carriers),
        [OffsetSupportBinding::Missing]
    );
}

#[test]
fn consolidated_edge_nodes_require_canonical_headers_and_terminal_controls() {
    let bytes = b2_edge_node_stream();
    assert_eq!(crate::families::b2::records::b2_edge_nodes(&bytes).len(), 1);

    let mut noncanonical_header = bytes.clone();
    noncanonical_header[0] = 0xb3;
    noncanonical_header[4] = 0x04;
    noncanonical_header.insert(5, 1);
    assert!(crate::families::b2::records::b2_edge_nodes(&noncanonical_header).is_empty());

    let mut wide_header = bytes.clone();
    wide_header[0] = 0xb3;
    wide_header[4] = 0x04;
    wide_header.insert(5, 0x40);
    let wide_nodes = crate::families::b2::records::b2_edge_nodes(&wide_header);
    let [wide_node] = wide_nodes.as_slice() else {
        panic!("canonical wide-header edge node")
    };
    assert_eq!(wide_node.header_token, 0x4004);

    let mut owned = bytes.clone();
    *owned.last_mut().expect("edge terminal") = 0x19;
    assert!(crate::families::b2::records::b2_edge_nodes(&owned).is_empty());
    let records = crate::wire::records::consolidated_records(&owned);
    let edge = crate::families::b2::records::owned_edge_nodes(&owned, &records)
        .next()
        .expect("owned backward terminal");
    assert_eq!(edge.terminal_value, 6);

    let mut invalid_terminal = bytes;
    *invalid_terminal.last_mut().expect("edge terminal") = 0x03;
    assert!(crate::families::b2::records::b2_edge_nodes(&invalid_terminal).is_empty());
}

#[test]
fn owned_edge_keeps_consecutive_wide_map_and_parameter_references() {
    use crate::families::b2::records::{b2_edge_nodes, owned_edge_nodes};
    use crate::test_support::test_b2::append_b2_frame;
    use crate::wire::bytes::AllocationReferenceEncoding::{
        BackwardDistance, OwnedChild, TaggedU24,
    };
    use crate::wire::records::consolidated_records;

    let frame = |last| {
        let mut bytes = Vec::new();
        append_b2_frame(
            &mut bytes,
            0x5e,
            &[0x0e, 1, 0, 1, 5, 3, 0x0e, 2, 0, 1, 0x0e, last, 0, 1, 0x21],
        );
        bytes
    };
    let bytes = frame(3);
    let records = consolidated_records(&bytes);
    let edge = owned_edge_nodes(&bytes, &records)
        .next()
        .expect("wide edge");
    assert_eq!(
        [
            edge.curve_ref,
            edge.start_vertex_ref,
            edge.end_vertex_ref,
            edge.start_parameter_ref,
            edge.end_parameter_ref
        ],
        [0x10001, 1, 0, 0x10002, 0x10003]
    );
    assert_eq!(
        edge.reference_encodings,
        [
            TaggedU24,
            BackwardDistance,
            OwnedChild,
            TaggedU24,
            TaggedU24
        ]
    );
    assert!(b2_edge_nodes(&bytes).is_empty());
    let broken = frame(4);
    assert!(owned_edge_nodes(&broken, &consolidated_records(&broken))
        .next()
        .is_none());
}
