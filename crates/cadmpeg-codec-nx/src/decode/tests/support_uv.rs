// SPDX-License-Identifier: Apache-2.0
//! Support-UV admission and invalidation tests.

use cadmpeg_core::serde_erase::json;
use cadmpeg_parasolid::xt::carrier::intersection::chart_samples::ChartSamples;
use cadmpeg_test_support::{edit, EditableDecodeResult};

use crate::test_support::test_streams::prt_with_ext11_intersection;
use crate::test_support::test_streams::two_support_ext11_charted_intersection_curve_stream;
use cadmpeg_parasolid::test_support::fixed_streams::two_support_charted_intersection_curve_stream_with_second_plane_axis;
use cadmpeg_parasolid::xt::carrier::support_uv::SerializedSupportUv;

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::ids::ProceduralCurveId;
use cadmpeg_ir::math::Point3;

use crate::NxCodec;

#[test]
fn invalidation_preserves_lanes_with_a_prior_validation_proof() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let stream = two_support_ext11_charted_intersection_curve_stream(false);
        let partition =
            two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
        let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
        let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
        let mut result = EditableDecodeResult::from(result);
        let validated_id = result.ir().geometry.procedural_curves[0].id.clone();
        let unvalidated_id =
            ProceduralCurveId::mint("test:model:entity#synthetic:unvalidated-support-uv")
                .expect("identity grammar");
        let mut unvalidated = result.ir().geometry.procedural_curves[0].clone();
        unvalidated.id = unvalidated_id.clone();
        {
            let mut ir = result.ir_mut();
            let original_owner = ir.geometry.procedural_curve_owner(&validated_id).unwrap();
            let mut carrier = ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == *original_owner)
                .unwrap()
                .clone();
            carrier.id =
                cadmpeg_ir::ids::CurveId::mint("test:model:curve#unvalidated-support-uv").unwrap();
            let cadmpeg_ir::geometry::CurveGeometry::Procedural { construction, .. } =
                &mut carrier.geometry
            else {
                panic!("procedural carrier");
            };
            *construction = unvalidated_id.clone();
            ir.geometry.curves.push(carrier);
            ir.geometry.procedural_curves.push(unvalidated);
            for procedural_id in [&validated_id, &unvalidated_id] {
                let procedural = ir
                    .geometry
                    .procedural_curves
                    .iter_mut()
                    .find(|procedural| procedural.id == *procedural_id)
                    .unwrap();
                procedural.edit_definition(|definition| {
                    let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                        panic!("typed intersection");
                    };
                    edit::replace(context, |previous| {
                        let mut sides = previous.sides().clone();
                        let range = previous.parameter_range().endpoints();
                        let stated =
                            previous.discontinuities().map(cadmpeg_ir::scalar::FiniteReal::raw_lanes);
                        {
                            let context_sides: &mut [cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide; 2] =
                                &mut sides;

                            let Some(support) = (*context_sides)[0].pcurve.as_mut() else {
                                panic!("NURBS support lane");
                            };
                            let PcurveGeometry::Nurbs { nurbs } = &mut support.geometry else {
                                panic!("NURBS support lane");
                            };
                            nurbs
                                .try_map_control_points(|_, point| {
                                    let point = point.get();
                                    cadmpeg_ir::units::FinitePoint2::new(
                                        cadmpeg_ir::math::Point2::new(point.u + 100.0, point.v),
                                    )
                                    .ok_or(())
                                })
                                .unwrap();
                        };
                        match stated {
                            Some(discontinuities) => {
                                cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                    sides,
                                    range,
                                    discontinuities,
                                )
                            }
                            None => cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::without_discontinuities(
                                sides,
                                range,
                            ),
                        }
                    })
                    .unwrap();
                });
            }
        }
        let points = vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)];
        let parameters = vec![0.0, 0.01];
        let pending = vec![
            (
                validated_id.clone(),
                ChartSamples::from_test_values(points.clone(), parameters.clone()).unwrap(),
                0.01,
                SerializedSupportUv::default(),
            ),
            (
                unvalidated_id.clone(),
                ChartSamples::from_test_values(points, parameters).unwrap(),
                0.01,
                SerializedSupportUv::default(),
            ),
        ];
        let validated_lanes = BTreeSet::from([(validated_id.clone(), 0)]);
        let support_budget = WorkBudget::new(10);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                cadmpeg_parasolid::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
            );

        crate::test_support::with_decode_context(|ctx| cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
        ctx,
        &mut result.ir_mut(),
        &pending,
        &validated_lanes,
        &support_budget,
        &geometry_budget,
        None,
    ))
    .expect("evaluation stays within session limits");

        let pcurve_present = |procedural_id: &ProceduralCurveId| {
            let procedural = result
                .ir()
                .geometry
                .procedural_curves
                .iter()
                .find(|procedural| procedural.id == *procedural_id)
                .unwrap();
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                panic!("typed intersection");
            };
            context.sides()[0].pcurve.is_some()
        };
        assert!(pcurve_present(&validated_id));
        assert!(!pcurve_present(&unvalidated_id));
    });
}

#[test]
fn validated_support_uv_exposes_ordered_endpoint_witnesses() {
    let stream = two_support_ext11_charted_intersection_curve_stream(false);
    let partition =
        two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
    let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
    let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
    let procedural = &result.ir().geometry.procedural_curves[0];
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        panic!("typed intersection");
    };
    let side = context
        .sides()
        .iter()
        .enumerate()
        .find(|(_, side)| side.surface.is_some() && side.pcurve.is_some())
        .map(|(side, side_data)| (side, side_data.surface.clone().unwrap()))
        .expect("charted support lane");
    let points = vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)];
    let parameters = context.parameter_range().endpoints().to_vec();
    let pcurve = context.sides()[side.0].pcurve.clone().unwrap();
    let parameter_range = context.parameter_range().endpoints();
    let pending = vec![(
        procedural.id.clone(),
        ChartSamples::from_test_values(points.clone(), parameters).unwrap(),
        0.01,
        SerializedSupportUv::default(),
    )];
    let validated_lanes = BTreeSet::from([(procedural.id.clone(), side.0)]);
    let owner = result
        .ir()
        .geometry
        .procedural_curve_owner(&procedural.id)
        .expect("intersection owner")
        .clone();

    let witnesses = {
        cadmpeg_parasolid::xt::carrier::support_uv::validated_support_uv_endpoint_witnesses(
            result.ir(),
            &pending,
            &validated_lanes,
        )
    };

    assert_eq!(
        cadmpeg_parasolid::xt::carrier::pcurves::endpoint_witness_for_candidate(
            &witnesses,
            &(owner.clone(), side.1.clone()),
            &pcurve.geometry,
            parameter_range,
        ),
        Some([points[0], points[1]])
    );
    assert_eq!(
        cadmpeg_parasolid::xt::carrier::pcurves::endpoint_witness_for_candidate(
            &witnesses,
            &(owner, side.1),
            &pcurve.geometry,
            [parameter_range[0], parameter_range[1] + 1.0],
        ),
        None
    );
}

#[test]
fn full_support_uv_validation_publishes_endpoint_witnesses() {
    const EPS_SUPPORT_WITNESS: f64 = 1e-9;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let stream = two_support_ext11_charted_intersection_curve_stream(false);
        let partition =
            two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
        let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
        let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
        let mut result = EditableDecodeResult::from(result);
        let (procedural_id, curve_id, surface, pcurve, parameter_range) = {
            let procedural = &result.ir().geometry.procedural_curves[0];
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                panic!("typed intersection");
            };
            let (_, side) = context
                .sides()
                .iter()
                .enumerate()
                .find(|(_, side)| side.surface.is_some() && side.pcurve.is_some())
                .expect("charted support lane");
            (
                procedural.id.clone(),
                result
                    .ir()
                    .geometry
                    .procedural_curve_owner(&procedural.id)
                    .expect("intersection owner")
                    .clone(),
                side.surface.clone().unwrap(),
                side.pcurve.clone().unwrap(),
                context.parameter_range().endpoints(),
            )
        };
        let points = {
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(result.ir());
            parameter_range
                .map(|parameter| {
                    let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                        &pcurve.geometry,
                        parameter,
                    )
                    .expect("pcurve endpoint")
                    .get();
                    model_surface_point_by_id(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                        &index,
                        &surface,
                        uv.u,
                        uv.v,
                    )
                    .expect("surface endpoint")
                    .get()
                })
                .to_vec()
        };
        let pending = vec![(
            procedural_id,
            ChartSamples::from_test_values(points.clone(), parameter_range.to_vec()).unwrap(),
            EPS_SUPPORT_WITNESS,
            SerializedSupportUv::default(),
        )];
        let support_budget =
            WorkBudget::new(cadmpeg_parasolid::xt::carrier::support_uv::MAX_SUPPORT_UV_SAMPLES);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                geometry_ctx,
                cadmpeg_parasolid::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
            );

        let witnesses =
        crate::test_support::with_decode_context(|ctx| cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx,
            &mut result.ir_mut(),
            &pending,
            &BTreeSet::new(),
            &support_budget,
            &geometry_budget,
            None,
        ))
        .expect("evaluation stays within session limits")
        .endpoint_witnesses;

        let witness = cadmpeg_parasolid::xt::carrier::pcurves::endpoint_witness_for_candidate(
            &witnesses,
            &(curve_id, surface),
            &pcurve.geometry,
            parameter_range,
        )
        .expect("complete validation endpoint witness");
        assert!(Point3::distance(witness[0], points[0]) <= EPS_SUPPORT_WITNESS);
        assert!(Point3::distance(witness[1], points[1]) <= EPS_SUPPORT_WITNESS);
    });
}

#[test]
fn coupled_uv_completion_uses_values_lane_before_budgeted_offset_inverse() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::nurbs::NurbsSurface;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
        SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Vector3};

    const FIT_TOLERANCE: f64 = 1.0e-6;
    const GEOMETRY_WORK: usize = 2_048;

    crate::test_support::with_decode_context(|geometry_ctx| {
        let support = SurfaceId::mint("test:model:entity#synthetic:seeded-offset-support")
            .expect("identity grammar");
        let offset =
            SurfaceId::mint("test:model:entity#synthetic:seeded-offset").expect("identity grammar");
        let offset_construction =
            ProceduralSurfaceId::mint("test:model:entity#synthetic:seeded-offset-construction")
                .expect("identity grammar");
        let plane = SurfaceId::mint("test:model:entity#synthetic:seeded-intersection-plane")
            .expect("identity grammar");
        let curve = CurveId::mint("test:model:entity#synthetic:seeded-intersection-curve")
            .expect("identity grammar");
        let procedural_id =
            ProceduralCurveId::mint("test:model:entity#synthetic:seeded-intersection")
                .expect("identity grammar");
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        ir.geometry.surfaces.extend([
            Surface {
                id: support.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                    NurbsSurface::from_lanes(
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                            3,
                            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                            false,
                        ),
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                            1,
                            vec![0.0, 0.0, 1.0, 1.0],
                            false,
                        ),
                        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                            vec![
                                vec![Point3::new(-3.0, 0.0, 0.0), Point3::new(-3.0, 0.0, 1.0)],
                                vec![Point3::new(3.0, 2.0, 0.0), Point3::new(3.0, 2.0, 1.0)],
                                vec![Point3::new(-3.0, 4.0, 0.0), Point3::new(-3.0, 4.0, 1.0)],
                                vec![Point3::new(3.0, 6.0, 0.0), Point3::new(3.0, 6.0, 1.0)],
                            ],
                            None,
                        ),
                        false,
                    )
                    .expect("valid seeded offset support"),
                )),
                source_object: None,
            },
            Surface {
                id: offset.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: offset_construction.clone(),
                    cache: None,
                },
                source_object: None,
            },
            Surface {
                id: plane.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.45),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                source_object: None,
            },
        ]);
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            offset_construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                    support,
                    0.75,
                    cadmpeg_ir::geometry::OffsetAsm::Legacy {
                        u_sense: 0,
                        v_sense: 0,
                        flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                        cache: None,
                    },
                )
                .unwrap(),
            ),
            None,
        ));
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        let _attached = ir.geometry.add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                procedural_id.clone(),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(offset.clone()),
                                pcurve: None,
                            },
                            IntcurveSupportSide {
                                surface: Some(plane),
                                pcurve: None,
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                    asm: None,
                    cache: None,
                },
            ),
        );

        let offset_parameters = [Point2::new(0.2, 0.45), Point2::new(0.4, 0.45)];
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let points = offset_parameters
            .into_iter()
            .map(|parameter| {
                cadmpeg_ir::eval::model_surface_point_by_id(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &index,
                    &offset,
                    parameter.u,
                    parameter.v,
                )
                .expect("offset chart point")
                .get()
            })
            .collect::<Vec<_>>();
        let pending = vec![(
            procedural_id,
            ChartSamples::from_test_values(points, vec![0.0, 1.0]).unwrap(),
            FIT_TOLERANCE,
            SerializedSupportUv::from_values([
                Some(
                    offset_parameters
                        .map(|parameter| [parameter.u, parameter.v])
                        .to_vec(),
                ),
                None,
            ]),
        )];
        let limited_ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut limited = ir.clone();
        // The original slice cannot admit the typed carrier walk: the lane
        // reports its exhausted geometry work and the session continues.
        let exhausted =
            cadmpeg_parasolid::xt::carrier::support_uv::complete_coupled_support_uv_with_geometry_budget_for_test(
                &limited_ctx,
                &mut limited,
                &pending,
                GEOMETRY_WORK,
            )
            .expect("an exhausted geometry slice skips the lane");
        assert!(exhausted);
        assert!(limited_ctx.finish_session().is_ok());
        let mut seeded = ir.clone();
        let mut unseeded = ir;
        cadmpeg_parasolid::xt::carrier::support_uv::complete_coupled_support_uv_with_geometry_budget_for_test(
            geometry_ctx,
            &mut seeded,
            &pending,
            32768,
        )
        .expect("serialized seeds complete the lane within the geometry work slice");
        let exhausted =
            cadmpeg_parasolid::xt::carrier::support_uv::complete_coupled_support_uv_with_geometry_budget_for_test(
                geometry_ctx,
                &mut unseeded,
                &[(
                    pending[0].0.clone(),
                    pending[0].1.clone(),
                    pending[0].2,
                    SerializedSupportUv::default(),
                )],
                GEOMETRY_WORK,
            )
            .expect("an unseeded inverse that exceeds the geometry work slice skips the lane");
        assert!(exhausted);
        assert!(geometry_ctx.resource_refusal().is_none());

        let pcurve_present = |ir: &cadmpeg_ir::document::CadIr| {
            let ProceduralCurveDefinition::Intersection { context, .. } =
                ir.geometry.procedural_curves[0].definition()
            else {
                panic!("intersection");
            };
            context.sides()[0].pcurve.is_some()
        };
        assert!(pcurve_present(&seeded));
        assert!(!pcurve_present(&unseeded));
    });
}

#[test]
fn support_uv_validation_skips_pending_lanes_after_local_geometry_exhaustion() {
    let stream = two_support_ext11_charted_intersection_curve_stream(false);
    let partition =
        two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
    let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
    let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
    let mut result = EditableDecodeResult::from(result);
    let (procedural_id, parameter_range) = {
        let procedural = &result.ir().geometry.procedural_curves[0];
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("typed intersection");
        };
        assert!(context
            .sides()
            .iter()
            .any(|side| side.surface.is_some() && side.pcurve.is_some()));
        (procedural.id.clone(), context.parameter_range().endpoints())
    };
    let pending = vec![(
        procedural_id,
        ChartSamples::from_test_values(
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            parameter_range.to_vec(),
        )
        .unwrap(),
        0.01,
        SerializedSupportUv::default(),
    )];
    let lanes_before = json::to_value(&result.ir().geometry.procedural_curves).unwrap();

    crate::test_support::with_decode_context(|ctx| {
        let support_budget =
            WorkBudget::new(cadmpeg_parasolid::xt::carrier::support_uv::MAX_SUPPORT_UV_SAMPLES);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(ctx, 0);
        assert!(!geometry_budget.charge());
        let validation =
            cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
                ctx,
                &mut result.ir_mut(),
                &pending,
                &BTreeSet::new(),
                &support_budget,
                &geometry_budget,
                Some(cadmpeg_parasolid::xt::carrier::support_uv::SupportUvLaneWork::default()),
            )
            .expect("an exhausted geometry slice skips the pending lanes");
        assert!(geometry_budget.exhausted());
        assert!(validation.endpoint_witnesses.is_empty());
        assert!(ctx.resource_refusal().is_none());
    });
    assert_eq!(
        json::to_value(&result.ir().geometry.procedural_curves).unwrap(),
        lanes_before
    );
    // A loose-fit/prior-validation certificate cannot rescue a structural
    // contradiction, even when numerical work has no allowance left.
    let constant_side = 0;
    {
        let mut ir = result.ir_mut();
        ir.geometry.procedural_curves[0].edit_definition(|definition| {
            let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                panic!("typed intersection");
            };
            let mut geometry = context.sides()[constant_side]
                .pcurve
                .as_ref()
                .unwrap()
                .geometry
                .clone();
            let PcurveGeometry::Nurbs { nurbs } = &mut geometry else {
                panic!("NURBS support lane");
            };
            nurbs
                .try_map_control_points(|_, _| {
                    cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0., 0.))
                        .ok_or(())
                })
                .unwrap();
            context.set_unmapped_pcurve(constant_side, Some(geometry));
        });
    }
    let prior = [(pending[0].0.clone(), constant_side)]
        .into_iter()
        .collect();
    crate::test_support::with_decode_context(|ctx| {
        let support_budget = WorkBudget::new(0);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(ctx, 0);
        assert!(!geometry_budget.charge());
        let validation = cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
            ctx, &mut result.ir_mut(), &pending, &prior, &support_budget, &geometry_budget, Some(cadmpeg_parasolid::xt::carrier::support_uv::SupportUvLaneWork::default()),
        ).unwrap();
        assert!(validation.endpoint_witnesses.is_empty());
        assert!(ctx.resource_refusal().is_none());
    });
    let definition = result.ir().geometry.procedural_curves[0].definition();
    let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
        panic!("typed intersection");
    };
    assert!(context.sides()[constant_side].pcurve.is_none());
}

#[test]
fn support_uv_validation_reports_an_exhausted_lane_slice() {
    use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::transform::Transform;

    let stream = two_support_ext11_charted_intersection_curve_stream(false);
    let partition =
        two_support_charted_intersection_curve_stream_with_second_plane_axis([0.0, 0.0, 1.0]);
    let mut cur = Cursor::new(prt_with_ext11_intersection(&partition, &stream));
    let result = NxCodec.decode(&mut cur, &DecodeOptions::default()).unwrap();
    let mut result = EditableDecodeResult::from(result);
    let (procedural_id, support, parameter_range) = {
        let procedural = &result.ir().geometry.procedural_curves[0];
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            panic!("typed intersection");
        };
        let support = context
            .sides()
            .iter()
            .find(|side| side.surface.is_some() && side.pcurve.is_some())
            .and_then(|side| side.surface.clone())
            .expect("charted support lane");
        (
            procedural.id.clone(),
            support,
            context.parameter_range().endpoints(),
        )
    };
    // A placed carrier charges one geometry work unit per evaluation; the
    // decoded plane charges none. The identity placement keeps every point.
    {
        let mut ir = result.ir_mut();
        let surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == support)
            .expect("support surface");
        let SurfaceGeometry::Solved(solved) = &surface.geometry else {
            panic!("solved support surface");
        };
        let placed = PlacedSurface::try_new(Box::new(solved.clone()), Transform::identity())
            .expect("identity placement");
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed));
    }
    let pending = vec![(
        procedural_id,
        ChartSamples::from_test_values(
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            parameter_range.to_vec(),
        )
        .unwrap(),
        0.01,
        SerializedSupportUv::default(),
    )];
    let support_lane_is_charted = |ir: &cadmpeg_ir::CadIr| {
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("typed intersection");
        };
        context
            .sides()
            .iter()
            .any(|side| side.surface.as_ref() == Some(&support) && side.pcurve.is_some())
    };

    crate::test_support::with_decode_context(|ctx| {
        let support_budget =
            WorkBudget::new(cadmpeg_parasolid::xt::carrier::support_uv::MAX_SUPPORT_UV_SAMPLES);
        // The model slice has no work left but has refused no charge, so the
        // lane is admitted with an empty child slice.
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(ctx, 0);
        assert!(!geometry_budget.exhausted());
        let validation =
            cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
                ctx,
                &mut result.ir_mut(),
                &pending,
                &BTreeSet::new(),
                &support_budget,
                &geometry_budget,
                Some(cadmpeg_parasolid::xt::carrier::support_uv::SupportUvLaneWork::default()),
            )
            .expect("an exhausted lane slice skips the lane");
        assert!(validation.lane_geometry_exhausted);
        assert!(validation.endpoint_witnesses.is_empty());
        assert!(ctx.resource_refusal().is_none());
    });
    // The skipped lane keeps its pcurve. The plane lane needs no geometry work,
    // so it is still validated against the samples.
    assert!(support_lane_is_charted(result.ir()));

    crate::test_support::with_decode_context(|ctx| {
        let support_budget =
            WorkBudget::new(cadmpeg_parasolid::xt::carrier::support_uv::MAX_SUPPORT_UV_SAMPLES);
        let geometry_budget =
            cadmpeg_parasolid::xt::carrier::geometry_work::GeometryWorkBudget::from_context(
                ctx,
                cadmpeg_parasolid::xt::carrier::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK,
            );
        let validation =
            cadmpeg_parasolid::xt::carrier::support_uv::invalidate_inconsistent_support_uv_with_validated_lanes_and_status(
                ctx,
                &mut result.ir_mut(),
                &pending,
                &BTreeSet::new(),
                &support_budget,
                &geometry_budget,
                Some(cadmpeg_parasolid::xt::carrier::support_uv::SupportUvLaneWork::default()),
            )
            .expect("a lane slice with work validates the lane");
        assert!(!validation.lane_geometry_exhausted);
    });
    // With work, the samples invalidate the same lane.
    assert!(!support_lane_is_charted(result.ir()));
}
