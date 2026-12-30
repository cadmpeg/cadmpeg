// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn binary_sampled_paths_use_only_the_stated_accuracy() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.framing.model_accuracy = cadmpeg_ir::scalar::PositiveReal::new(0.1);
    let path = crate::curve::TwoChartPcurveSamples {
        curve_id: 7,
        faces: [10, 11],
        samples: vec![[[0.0, 0.0]; 2], [[1.0, 0.0]; 2], [[2.0, 0.0]; 2]],
        offset: 0,
    };
    let first = SurfaceGeometry::Solved(plane_geometry([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    crate::decode::with_service_context(|ctx| {
        for (gap, admitted) in [(0.025, true), (0.2, false)] {
            let second = SurfaceGeometry::Solved(plane_geometry(
                [0.0, 0.0, gap],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            ));
            let result = super::super::sampled_edge_curve(
                ctx,
                &scan,
                &path,
                [Some(&first), Some(&second)],
                [[0.0; 3], [2.0, 0.0, 0.0]],
                None,
            )?;
            assert_eq!(result.is_some(), admitted);
            if let Some(result) = result {
                assert!(result.stated.is_some());
                assert!((result.curve.gap - gap).abs() <= 1.0e-12);
            }
        }
        scan.framing.model_accuracy = None;
        let second = SurfaceGeometry::Solved(plane_geometry(
            [0.0, 0.0, 0.025],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
        assert!(super::super::sampled_edge_curve(
            ctx,
            &scan,
            &path,
            [Some(&first), Some(&second)],
            [[0.0; 3], [2.0, 0.0, 0.0]],
            None,
        )?
        .is_none());
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("stated binary paths");
}
