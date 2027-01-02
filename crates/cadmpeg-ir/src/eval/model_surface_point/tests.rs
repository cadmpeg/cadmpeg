// SPDX-License-Identifier: Apache-2.0
use crate::eval::admission::EvaluationAdmission;
use crate::eval::{model_surface_point_by_id, EvaluationFailure};
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use crate::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::CadIr;

fn fixture(revolution: bool, parallel: bool, distance: f64) -> (CadIr, SurfaceId, SurfaceId) {
    let curve = CurveId::mint("test:model:curve#profile").unwrap();
    let support = SurfaceId::mint("test:model:surface#support").unwrap();
    let offset = SurfaceId::mint("test:model:surface#offset").unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#support").unwrap();
    let offset_construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#offset").unwrap();
    let poles = if revolution {
        vec![Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 2.0)]
    } else {
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0)]
    };
    let definition = if revolution {
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                curve.clone(),
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )
    } else {
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(
                curve.clone(),
                if parallel {
                    Vector3::new(1.0, 0.0, 0.0)
                } else {
                    Vector3::new(0.0, 0.0, 1.0)
                },
            )
            .unwrap(),
        )
    };
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        curve,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], poles, None, false).unwrap(),
        )),
    ));
    ir.geometry.surfaces = vec![
        Surface::new(
            support.clone(),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ),
        Surface::new(
            offset.clone(),
            SurfaceGeometry::Procedural {
                construction: offset_construction.clone(),
                cache: None,
            },
        ),
    ];
    ir.geometry.procedural_surfaces = vec![
        ProceduralSurface::new(construction, definition, None),
        ProceduralSurface::new(
            offset_construction,
            ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                support.clone(),
                FiniteReal::new(distance).unwrap(),
            )),
            None,
        ),
    ];
    (ir, support, offset)
}

#[test]
fn resolved_surface_keeps_results_and_work_refusals() {
    use crate::eval::{model_surface_partials_by_id, ModelSurfaceEvaluator};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, WorkBudget};

    let (procedural, support, offset) = fixture(false, false, 2.0);
    let direct = crate::examples::unit_cube().unwrap();
    let direct_id = direct.geometry.faces[0].surface.clone();
    let mut nurbs = CadIr::empty();
    let nurbs_id = SurfaceId::mint("test:model:surface#nurbs").unwrap();
    nurbs.geometry.surfaces.push(Surface::new(
        nurbs_id.clone(),
        SurfaceGeometry::Solved(crate::geometry::SolvedSurfaceGeometry::Nurbs(
            crate::geometry::nurbs::NurbsSurface::from_lanes(
                crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                crate::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                crate::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        )),
    ));
    for (ir, id) in [
        (&direct, &direct_id),
        (&nurbs, &nurbs_id),
        (&procedural, &support),
        (&procedural, &offset),
    ] {
        let index = ModelIndex::new_model_only(ir);
        let selected = ModelSurfaceEvaluator::new(&index, id).unwrap();
        for limit in (0..256).chain([512, 4096]) {
            let point = |resolved: bool| {
                let arena = DecodeArena::new();
                let policy = DecodePolicy::service();
                let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
                let work = WorkBudget::new(limit);
                let result =
                    EvaluationAdmission::Write(&ctx).within_work_slice(&work, |admission| {
                        if resolved {
                            selected.point(admission, 0.25, 0.75)
                        } else {
                            model_surface_point_by_id(admission, &index, id, 0.25, 0.75)
                        }
                    });
                (
                    result,
                    work.consumed(),
                    work.exhausted(),
                    ctx.resource_refusal(),
                )
            };
            let partials = |resolved: bool| {
                let arena = DecodeArena::new();
                let policy = DecodePolicy::service();
                let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
                let work = WorkBudget::new(limit);
                let result =
                    EvaluationAdmission::Write(&ctx).within_work_slice(&work, |admission| {
                        if resolved {
                            selected.partials(admission, 0.25, 0.75)
                        } else {
                            model_surface_partials_by_id(admission, &index, id, 0.25, 0.75)
                        }
                    });
                (
                    result,
                    work.consumed(),
                    work.exhausted(),
                    ctx.resource_refusal(),
                )
            };
            assert_eq!(point(true), point(false), "point, limit {limit}");
            assert_eq!(partials(true), partials(false), "partials, limit {limit}");
        }
    }
}

#[test]
fn indexed_surface_points_preserve_cacheless_construction_geometry() {
    for revolution in [false, true] {
        let (ir, _, _) = fixture(revolution, false, 2.0);
        let geometry = &ir.geometry.surfaces[0].geometry;
        let index = ModelIndex::build(&ir);
        for (u, v) in [(0.0, 0.25), (0.25, 0.75), (0.9, 1.0)] {
            let point = crate::eval::model_surface_point(
                EvaluationAdmission::Standard,
                &index,
                geometry,
                u,
                v,
            )
            .unwrap()
            .get();
            let expected = if revolution {
                Point3::new(5.0 * u.cos(), 5.0 * u.sin(), 2.0 * v)
            } else {
                Point3::new(4.0 * u, 0.0, v)
            };
            assert!(point.distance(expected) < 1.0e-12);
        }
    }
}

#[test]
fn indexed_surface_points_reject_missing_constructions() {
    let (mut ir, _, _) = fixture(false, false, 2.0);
    ir.geometry.procedural_surfaces.remove(0);
    let index = ModelIndex::build(&ir);
    assert_eq!(
        crate::eval::model_surface_point(
            EvaluationAdmission::Standard,
            &index,
            &ir.geometry.surfaces[0].geometry,
            0.25,
            3.0,
        ),
        Err(EvaluationFailure::NoValue)
    );
}

#[test]
fn indexed_surface_points_keep_the_last_construction_with_an_identity() {
    let (mut ir, _, _) = fixture(false, false, 2.0);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        ir.geometry.procedural_surfaces[0].id.clone(),
        ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(
                ir.geometry.curves[0].id.clone(),
                Vector3::new(0.0, 0.0, 7.0),
            )
            .unwrap(),
        ),
        None,
    ));
    let index = ModelIndex::build(&ir);
    let point = crate::eval::model_surface_point(
        EvaluationAdmission::Standard,
        &index,
        &ir.geometry.surfaces[0].geometry,
        0.25,
        3.0,
    )
    .unwrap()
    .get();
    assert!(point.distance(Point3::new(1.0, 0.0, 21.0)) < 1.0e-12);
}

#[test]
fn cacheless_sweep_offsets_read_the_support_normal_with_both_polarities() {
    for distance in [-2.0, 2.0] {
        for revolution in [false, true] {
            let (ir, _, offset) = fixture(revolution, false, distance);
            let index = ModelIndex::build(&ir);
            let (u, v) = if revolution { (0.0, 0.25) } else { (0.25, 3.0) };
            let point =
                model_surface_point_by_id(EvaluationAdmission::Standard, &index, &offset, u, v)
                    .unwrap()
                    .get();
            let expected = if revolution {
                Point3::new(5.0 + distance, 0.0, 0.5)
            } else {
                Point3::new(1.0, -distance, 3.0)
            };
            assert!(point.distance(expected) < 1.0e-12);
        }
    }
}

#[test]
fn a_parallel_sweep_retains_its_point_and_withholds_its_offset_normal() {
    let (ir, support, offset) = fixture(false, true, 2.0);
    let index = ModelIndex::build(&ir);
    assert_eq!(
        model_surface_point_by_id(EvaluationAdmission::Standard, &index, &support, 0.25, 3.0)
            .unwrap()
            .get(),
        Point3::new(4.0, 0.0, 0.0)
    );
    assert_eq!(
        model_surface_point_by_id(EvaluationAdmission::Standard, &index, &offset, 0.25, 3.0),
        Err(EvaluationFailure::NoValue)
    );
}

#[test]
fn zero_offsets_keep_points_with_degenerate_support_normals() {
    for distance in [0.0, -0.0] {
        let (ir, support, offset) = fixture(false, true, distance);
        let index = ModelIndex::build(&ir);
        assert_eq!(
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, &offset, 0.25, 3.0),
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, &support, 0.25, 3.0)
        );
    }
}

#[test]
fn zero_offsets_keep_cone_apex_points() {
    use crate::geometry::{analytic::ConeSurface, SolvedSurfaceGeometry};
    for distance in [0.0, -0.0, 2.0] {
        let (mut ir, support, offset) = fixture(false, false, distance);
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                0.0,
                1.0,
                0.5,
            )
            .unwrap(),
        ));
        let index = ModelIndex::build(&ir);
        let point =
            model_surface_point_by_id(EvaluationAdmission::Standard, &index, &offset, 0.0, 0.0);
        if distance == 0.0 {
            assert_eq!(
                point,
                model_surface_point_by_id(
                    EvaluationAdmission::Standard,
                    &index,
                    &support,
                    0.0,
                    0.0
                )
            );
        } else {
            assert_eq!(point, Err(EvaluationFailure::NoValue));
        }
    }
}

fn construction_chain(
    support: SurfaceGeometry,
    definitions: impl IntoIterator<Item = impl Fn(SurfaceId) -> ProceduralSurfaceDefinition>,
) -> (CadIr, SurfaceId) {
    let mut last = SurfaceId::mint("test:model:surface#support").unwrap();
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(Surface::new(last.clone(), support));
    for (position, definition) in definitions.into_iter().enumerate() {
        let surface = SurfaceId::mint(format!("test:model:surface#{position}")).unwrap();
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:construction#{position}")).unwrap();
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            definition(last),
            None,
        ));
        last = surface;
    }
    (ir, last)
}

fn planar_net(normal_reversed: bool) -> SurfaceGeometry {
    use crate::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    SurfaceGeometry::Solved(crate::geometry::SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            axis(),
            axis(),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                ],
                None,
            ),
            normal_reversed,
        )
        .unwrap(),
    ))
}

fn offset_by_two(support: SurfaceId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
        support,
        FiniteReal::new(2.0).unwrap(),
    ))
}

fn parallel_offset(support: SurfaceId, distance: f64) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::ParallelOffset(
        crate::geometry::surface_payloads::ParallelOffsetSurfaceConstruction::try_new(
            support, distance, None,
        )
        .unwrap(),
    )
}

fn mirror(source: SurfaceId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Replica {
        source,
        transform: crate::transform::Transform::affine([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap(),
    }
}

fn doubled(source: SurfaceId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Replica {
        source,
        transform: crate::transform::Transform::affine([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ])
        .unwrap(),
    }
}

fn turned_subset(support: SurfaceId) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Subset(
        crate::geometry::surface_payloads::SubsetSurfaceConstruction::try_new(
            support,
            [[1.0, 0.0], [0.0, 1.0]],
            None,
            None,
            None,
        )
        .unwrap(),
    )
}

#[test]
fn an_offset_has_one_side_at_each_partial_order() {
    type Definition = fn(SurfaceId) -> ProceduralSurfaceDefinition;
    let cases: [(bool, &[Definition], Point3); 12] = [
        (false, &[offset_by_two], Point3::new(0.25, 0.75, 2.0)),
        (true, &[offset_by_two], Point3::new(0.25, 0.75, -2.0)),
        (
            true,
            &[|support| parallel_offset(support, 2.0)],
            Point3::new(0.25, 0.75, -2.0),
        ),
        (
            true,
            &[offset_by_two, offset_by_two],
            Point3::new(0.25, 0.75, -4.0),
        ),
        (
            false,
            &[turned_subset, offset_by_two],
            Point3::new(0.75, 0.75, -2.0),
        ),
        (
            true,
            &[turned_subset, offset_by_two],
            Point3::new(0.75, 0.75, 2.0),
        ),
        (
            false,
            &[mirror, offset_by_two],
            Point3::new(-0.25, 0.75, -2.0),
        ),
        (
            true,
            &[mirror, offset_by_two],
            Point3::new(-0.25, 0.75, 2.0),
        ),
        (
            true,
            &[offset_by_two, mirror],
            Point3::new(-0.25, 0.75, -2.0),
        ),
        (
            false,
            &[offset_by_two, mirror, offset_by_two],
            Point3::new(-0.25, 0.75, 0.0),
        ),
        (
            false,
            &[offset_by_two, doubled, offset_by_two],
            Point3::new(0.5, 1.5, 6.0),
        ),
        (
            true,
            &[offset_by_two, doubled, offset_by_two],
            Point3::new(0.5, 1.5, -6.0),
        ),
    ];
    for (position, (normal_reversed, definitions, expected)) in cases.into_iter().enumerate() {
        let (ir, surface) =
            construction_chain(planar_net(normal_reversed), definitions.iter().copied());
        let index = ModelIndex::build(&ir);
        let standard = EvaluationAdmission::Standard;
        let carrier = &ir.geometry.surfaces.last().unwrap().geometry;
        for point in [
            model_surface_point_by_id(standard, &index, &surface, 0.25, 0.75),
            crate::eval::model_surface_point(standard, &index, carrier, 0.25, 0.75),
            crate::eval::model_surface_partials_by_id(standard, &index, &surface, 0.25, 0.75)
                .map(|partials| partials.point),
        ] {
            let point = point.unwrap().get();
            assert!(
                point.distance(expected) < 1.0e-12,
                "case {position}: {point:?}"
            );
        }
    }
}

#[test]
fn an_offset_of_a_placed_net_keeps_the_stated_side_of_the_net() {
    use crate::geometry::{PlacedSurface, SolvedSurfaceGeometry};
    for (mirrored, x) in [(1.0, 1.25), (-1.0, 0.75)] {
        for (normal_reversed, side) in [(false, 1.0), (true, -1.0)] {
            let SurfaceGeometry::Solved(net) = planar_net(normal_reversed) else {
                panic!("a planar net is solved")
            };
            let placement = crate::transform::Transform::affine([
                [mirrored, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap();
            let placed = SolvedSurfaceGeometry::Transformed(
                PlacedSurface::try_new(Box::new(net), placement).unwrap(),
            );
            let (ir, surface) =
                construction_chain(SurfaceGeometry::Solved(placed), [offset_by_two]);
            let index = ModelIndex::build(&ir);
            let point = model_surface_point_by_id(
                EvaluationAdmission::Standard,
                &index,
                &surface,
                0.25,
                0.75,
            );
            let expected = Point3::new(x, 0.75, 2.0 * mirrored * side);
            let point = point.unwrap().get();
            assert!(point.distance(expected) < 1.0e-12, "{point:?}");
        }
    }
}

#[test]
fn a_zero_parallel_offset_keeps_the_point_of_a_degenerate_support() {
    let (mut ir, support, offset) = fixture(false, true, 0.0);
    ir.geometry.procedural_surfaces[1] = ProceduralSurface::new(
        ir.geometry.procedural_surfaces[1].id.clone(),
        parallel_offset(support.clone(), 0.0),
        None,
    );
    let index = ModelIndex::build(&ir);
    let point = |surface| {
        model_surface_point_by_id(EvaluationAdmission::Standard, &index, surface, 0.25, 3.0)
    };
    assert_eq!(point(&offset), point(&support));
    assert!(point(&offset).is_ok());
}

#[test]
fn an_unknown_cache_leaves_a_carrier_to_its_construction() {
    let (mut ir, surface) = construction_chain(planar_net(false), [offset_by_two]);
    let Some(SurfaceGeometry::Procedural { cache, .. }) = ir
        .geometry
        .surfaces
        .last_mut()
        .map(|surface| &mut surface.geometry)
    else {
        panic!("a constructed carrier");
    };
    *cache = Some(crate::geometry::SolvedSurfaceGeometry::Unknown { record: None });
    let index = ModelIndex::build(&ir);
    let geometry = &ir.geometry.surfaces.last().unwrap().geometry;
    let standard = EvaluationAdmission::Standard;
    let by_geometry = crate::eval::model_surface_point(standard, &index, geometry, 0.25, 0.75);
    assert_eq!(
        by_geometry,
        model_surface_point_by_id(standard, &index, &surface, 0.25, 0.75)
    );
    assert_eq!(
        by_geometry.map(crate::scalar::FinitePoint3::get),
        Ok(Point3::new(0.25, 0.75, 2.0))
    );
}

#[test]
fn the_normal_along_a_track_on_an_offset_turns_as_the_support_does() {
    use crate::geometry::analytic::CylinderSurface;
    use crate::geometry::blends::{RollingBallSide, RollingBallSupportSurface};
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::geometry::variable_blends::VariableBlendSupportKind;
    use crate::geometry::SolvedSurfaceGeometry;
    use crate::math::Point2;
    use crate::scalar::FinitePoint3;

    let origin = Point3::new(0.0, 0.0, 0.0);
    let cylinder = CylinderSurface::try_new(
        origin,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("a cylinder");
    for (distance, side) in [(0.0, 1.0), (1.0, 1.0), (-0.5, 1.0), (-3.0, -1.0)] {
        let (ir, surface) = construction_chain(
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
            [|support| parallel_offset(support, distance)],
        );
        let blend_side = RollingBallSide {
            surface: Some(RollingBallSupportSurface {
                surface,
                parameter_ranges: [[None, None], [None, None]],
            }),
            pcurve: Some(PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 2.0), Point2::new(1.0, 0.0)).expect("a line"),
            )),
            ..RollingBallSide::new(
                VariableBlendSupportKind::Surface,
                FinitePoint3::new(origin).expect("a finite point"),
            )
        };
        let index = ModelIndex::build(&ir);
        let angle = 0.3_f64;
        let track = EvaluationAdmission::Standard
            .within_model(|admission| {
                crate::eval::variable_blend_contact_track(
                    admission,
                    &index,
                    &blend_side,
                    angle,
                    crate::eval::TrackOrder::NormalDerivative,
                )
            })
            .expect("a track");
        let normal = Vector3::new(side * angle.cos(), side * angle.sin(), 0.0);
        let turn = Vector3::new(-side * angle.sin(), side * angle.cos(), 0.0);
        for (actual, expected) in [(track.normal(), normal), (track.normal_derivative, turn)] {
            let actual = actual.expect("a value");
            assert!(
                (actual - expected).norm() < 1.0e-12,
                "at the distance {distance}: {actual:?}, not {expected:?}"
            );
        }
    }
}

#[test]
fn offset_surface_jet_plain_matches_exact_near_principal_radius_and_sphere() {
    use super::{offset_surface_jet, SurfaceJet};
    use crate::scalar::{FinitePoint3, FiniteVector3};

    let fv = |x, y, z| FiniteVector3::new(Vector3::new(x, y, z)).unwrap();
    let origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();

    // Cross and derivative near the 1e-3 cancellation boundary, paired with
    // du opposite normal_u so du + distance * normal_u cancels to (1 - k * distance).
    let du = Vector3::new(
        -0.000_809_960_592_743_988_6,
        0.820_601_667_613_472_3,
        -9_016.088_856_042_523,
    );
    let dv = Vector3::new(
        -0.000_122_004_121_471_379_39,
        0.000_144_186_687_817_619_4,
        1.313_414_906_309_207_3e-8,
    );
    let duu = Vector3::new(
        62_055_563.341_873_646,
        52_508_554.118_212_68,
        -948.708_276_652_553_4,
    );
    let zero = Vector3::new(0.0, 0.0, 0.0);
    let base = SurfaceJet {
        point: origin,
        first: Ok([fv(du.x, du.y, du.z), fv(dv.x, dv.y, dv.z)]),
        second: Ok([
            fv(duu.x, duu.y, duu.z),
            fv(zero.x, zero.y, zero.z),
            fv(zero.x, zero.y, zero.z),
        ]),
    };
    for distance in [0.9, 0.99] {
        let exact = offset_surface_jet::<false>(base, distance).unwrap();
        let plain = offset_surface_jet::<true>(base, distance).unwrap();
        let [e_du, e_dv] = FiniteVector3::raw_array(exact.first.unwrap());
        let [p_du, p_dv] = FiniteVector3::raw_array(plain.first.unwrap());
        assert_eq!(p_du, e_du, "distance={distance}");
        assert_eq!(p_dv, e_dv, "distance={distance}");
    }

    // Inward offset of a sphere at 0.96 R cancels both first-partial lanes to 0.04.
    let radius = 10.0_f64;
    let distance = -0.96 * radius;
    for (u, v) in [(0.3_f64, 0.7_f64), (1.1, -0.4), (2.2, 0.9)] {
        let (su, cu) = u.sin_cos();
        let (sv, cv) = v.sin_cos();
        let point = FinitePoint3::new(Point3::new(radius * cv * cu, radius * cv * su, radius * sv))
            .unwrap();
        let s_du = fv(-radius * cv * su, radius * cv * cu, 0.0);
        let s_dv = fv(-radius * sv * cu, -radius * sv * su, radius * cv);
        let s_duu = fv(-radius * cv * cu, -radius * cv * su, 0.0);
        let s_duv = fv(radius * sv * su, -radius * sv * cu, 0.0);
        let s_dvv = fv(-radius * cv * cu, -radius * cv * su, -radius * sv);
        let sphere_jet = SurfaceJet {
            point,
            first: Ok([s_du, s_dv]),
            second: Ok([s_duu, s_duv, s_dvv]),
        };
        let exact = offset_surface_jet::<false>(sphere_jet, distance).unwrap();
        let plain = offset_surface_jet::<true>(sphere_jet, distance).unwrap();
        let [e_du, e_dv] = FiniteVector3::raw_array(exact.first.unwrap());
        let [p_du, p_dv] = FiniteVector3::raw_array(plain.first.unwrap());
        assert_eq!(p_du, e_du, "sphere u={u} v={v}");
        assert_eq!(p_dv, e_dv, "sphere u={u} v={v}");
    }
}
