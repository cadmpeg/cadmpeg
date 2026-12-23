// SPDX-License-Identifier: Apache-2.0
//! Support-UV completion is a function of each lane's own inputs.

use crate::test_support::test_streams::{
    prt_with_ext11_intersection, two_support_ext11_charted_intersection_curve_stream,
};
use crate::NxCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportContext, pcurve::PcurveGeometry,
    procedural_curves::ProceduralCurveDefinition, ProceduralCurve,
};
use cadmpeg_ir::ids::ProceduralCurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_parasolid::test_support::fixed_streams::two_support_charted_intersection_curve_stream_with_second_plane_axis;
use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::ChartSamples;
use cadmpeg_parasolid::xt::carrier::support_uv::{complete_support_uv, SerializedSupportUv};
use cadmpeg_test_support::{edit, EditableDecodeResult};
use std::io::Cursor;

/// The completed side-0 pcurve of a copy of the decoded lane whose side 0 is
/// missing and whose side 1 keeps or drops its pcurve.
fn completed_first_side(keep_opposite: bool) -> (Option<PcurveGeometry>, bool) {
    let mut completed = (None, false);
    crate::test_support::with_decode_context(|ctx| {
        let stream = two_support_ext11_charted_intersection_curve_stream(false);
        let partition =
            two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
        let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
        let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
        let mut result = EditableDecodeResult::from(result);
        let mut lane: ProceduralCurve = result.ir().geometry.procedural_curves[0].clone();
        let id = ProceduralCurveId::mint("test:model:entity#synthetic:completion-order")
            .expect("identity grammar");
        lane.id = id.clone();
        lane.edit_definition(|definition| {
            let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                panic!("typed intersection");
            };
            edit::replace(context, |previous| {
                let mut sides = previous.sides().clone();
                sides[0].pcurve = None;
                if !keep_opposite {
                    sides[1].pcurve = None;
                }
                match previous.discontinuities() {
                    Some(lanes) => IntcurveSupportContext::try_new(
                        sides,
                        previous.parameter_range().endpoints(),
                        cadmpeg_ir::scalar::FiniteReal::raw_lanes(lanes),
                    ),
                    None => IntcurveSupportContext::without_discontinuities(
                        sides,
                        previous.parameter_range().endpoints(),
                    ),
                }
            })
            .unwrap();
        });
        {
            let mut ir = result.ir_mut();
            let owner = ir
                .geometry
                .procedural_curve_owner(&ir.geometry.procedural_curves[0].id)
                .unwrap()
                .clone();
            let mut carrier = ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == owner)
                .unwrap()
                .clone();
            carrier.id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#completion-order")
                .expect("identity grammar");
            let cadmpeg_ir::geometry::CurveGeometry::Procedural { construction, .. } =
                &mut carrier.geometry
            else {
                panic!("procedural carrier");
            };
            *construction = id.clone();
            ir.geometry.curves.push(carrier);
            ir.geometry.procedural_curves.push(lane);
        }
        let pending = vec![(
            id.clone(),
            ChartSamples::from_test_values(
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.01, 0.0, 0.0)],
                vec![0.0, 0.01],
            )
            .unwrap(),
            0.01,
            SerializedSupportUv::default(),
        )];
        complete_support_uv(ctx, &mut result.ir_mut(), &pending).unwrap();
        let ir = result.ir();
        let lane = ir
            .geometry
            .procedural_curves
            .iter()
            .find(|procedural| procedural.id == id)
            .unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } = lane.definition() else {
            panic!("typed intersection");
        };
        let opposite_complete = context.sides()[1].pcurve.is_some();
        completed = (
            context.sides()[0]
                .pcurve
                .as_ref()
                .map(|pcurve| pcurve.geometry.clone()),
            opposite_complete,
        );
    });
    completed
}

#[test]
fn chart_lane_completes_the_same_whether_its_opposite_lane_is_present_or_completed() {
    let (with_opposite, opposite_present) = completed_first_side(true);
    let (without_opposite, opposite_completed) = completed_first_side(false);
    assert!(opposite_present);
    assert!(opposite_completed);
    assert!(with_opposite.is_some());
    assert_eq!(with_opposite, without_opposite);
}
