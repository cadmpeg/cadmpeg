// SPDX-License-Identifier: Apache-2.0

use super::super::parameter_slot;
use crate::decode::sweep::nurbs::placed_tabulated_cylinder_directrix;
use crate::decode::sweep::nurbs::signed_unit_chart;
use cadmpeg_ir::math::Point3;

#[test]
fn tabulated_cylinder_offset_chart_resolves_signed_unit_axes() {
    assert_eq!(
        signed_unit_chart(
            [33.480_874_469_5, 34.047_445_706_6],
            [3.480_874_469_5, 4.047_445_706_6],
            30.0,
        ),
        Some((1.0, -30.0))
    );
    assert_eq!(
        signed_unit_chart(
            [0.576_336_341_1, 0.746_308_064_9],
            [-0.746_308_064_9, -0.576_336_341_1],
            0.0,
        ),
        Some((-1.0, 0.0))
    );
    assert_eq!(
        signed_unit_chart(
            [21.592_186_587_7, 21.604_574_667_3],
            [8.407_813_412_3, -8.395_425_332_7],
            30.0,
        ),
        Some((1.0, -30.0))
    );
    assert_eq!(signed_unit_chart([1.0, 2.0], [4.0, 5.0], 30.0), None);
}

#[test]
fn zero_offset_2d_tabulated_frame_retains_the_stored_span() {
    let replay = crate::surface::TabulatedCylinderCurveReplay {
        body: Vec::new(),
        surface_id: 815,
        curve_id: 1,
        curve_type: 0x13,
        flip: 1,
        tangent_condition: 0,
        degree: 3,
        parameter_body: Vec::new(),
        control_point_ids: [1, 2, 3, 4],
        successor_reference: 0,
        control_point_bodies: std::array::from_fn(|_| Vec::new().into()),
        control_points: [
            Some([2.603_530_729_189_511_6, -6.634_758_301_120_719]),
            Some([2.486_761_892_214_414, -6.583_162_851_673_087]),
            Some([2.403_937_662_020_322, -6.519_347_555_976_829]),
            Some([2.355_057_866_495_792, -6.440_596_814_034_794]),
        ],
        terminal_reference: 0,
        offset: 0,
        surface_row_offset: 0,
    };
    let body = vec![
        0x18, 0xe4, 0x0f, 0x00, 0x0c, 0x9a, 0x8d, 0xd7, 0x28, 0x94, 0x26, 0x4b, 0xb2, 0x2d, 0x19,
        0xc3, 0x2b, 0xcf, 0xac, 0x01, 0x44, 0x9e, 0x1e, 0xb8, 0x51, 0xeb, 0x85, 0x1f, 0x8f, 0xd4,
        0x07, 0xeb, 0x3f, 0xff, 0xf8, 0x2d, 0x1a, 0x89, 0xfe, 0x14, 0x80, 0xb6, 0x48, 0x9e, 0x85,
        0x1e, 0xb8, 0x51, 0xeb, 0x85,
    ];
    let tabulated_cylinder_frame = crate::surface::decode_tabulated_cylinder_frame(
        &body,
        &crate::scalar::ScalarCache::default(),
    )
    .map(|(frame, _)| frame);
    let parameters = crate::surface::SurfaceParameterRecord {
        surface_id: 815,
        body,
        scalar_tokens: Vec::new(),
        opaque_spans: vec![crate::surface::SurfaceParameterOpaqueSpan {
            raw: vec![0, 0x0c, 0x9a].into(),
            offset: 3,
        }],
        scalar_frames: vec![crate::surface::SurfaceParameterScalarFrame {
            offset: 0,
            slots: vec![
                parameter_slot(0.0),
                parameter_slot(1.0),
                parameter_slot(0.0),
            ],
        }],
        carrier: tabulated_cylinder_frame.map_or(
            crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Extrusion(
                    crate::surface::ExtrusionVariant::TabulatedCylinder,
                ),
            ),
            |frame| {
                crate::surface::SurfaceParameterCarrier::Resolved(
                    crate::surface::InlineSurfaceCarrier::Tabulated {
                        variant: crate::surface::ExtrusionVariant::TabulatedCylinder,
                        frame,
                    },
                )
            },
        ),
        boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        body_offset: 0,
    };
    let (curve, sweep) = placed_tabulated_cylinder_directrix(
        &replay,
        &parameters,
        None,
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("zero-offset directrix placement");
    assert_eq!(
        curve.control_points()[0],
        Point3::new(-2.603_530_729_189_511_6, 6.634_758_301_120_719, 4.78)
    );
    assert_eq!(
        curve.control_points()[3],
        Point3::new(-2.355_057_866_495_792, 6.440_596_814_034_794, 4.78)
    );
    assert_eq!(sweep, [0.0, 0.0, 0.099_999_999_999_999_64]);
}
