// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::procedural::curve_bounded_sample;

#[test]
fn sampled_fallback_preserves_implicit_outer() {
    for implicit_outer in [true, false] {
        let (ir, sampled) = curve_bounded_sample(implicit_outer);
        let mut owners = Owners::new(&ir);
        owners.sampled = Some(&sampled);
        let face = &ir.geometry.faces[0];
        let surface = owners.surface(face.surface.as_str()).unwrap();
        let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
        assert_eq!(carrier.implicit_outer, implicit_outer);
        assert_eq!(carrier.face_surface.id, face.surface);
        if implicit_outer {
            assert!(matches!(
                carrier.chart(),
                Err(MeasureFailure::Unavailable {
                    reason: UnavailableReason::CarrierProceduralUnevaluated,
                    ..
                })
            ));
            let ctx = crate::test_support::builders::service_context();
            let pass = crate::budget::PassAllowance::new(1 << 30);
            let slice = pass.face_slice();
            let eval = crate::context::Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let edges = crate::fast_map();
            let result = crate::face::FaceInput {
                work: crate::context::Work::Row,
                owners: &owners,
                edges: &edges,
                fidelity: None,
                body: None,
                placement: Ok(Placement::identity()),
                flux_origin: None,
            }
            .measure(&eval, face, crate::face::FaceNeeds::Report)
            .expect("measurement completes");
            assert!(matches!(
                result.row.measures.area(),
                crate::value::Quantity::Unavailable(value)
                    if value.reason() == UnavailableReason::CarrierProceduralUnevaluated
            ));
            ctx.finish_session().expect("session stays unrefused");
            assert!(!carrier
                .chain
                .iter()
                .any(|item| item == "procedural:sampled"));
        } else {
            assert!(matches!(carrier.chart().unwrap(), Chart::Nurbs(_)));
            assert_eq!(carrier.chain[0], "procedural:sampled");
        }
    }
}

fn sampled_blend(direction: f64) -> (cadmpeg_ir::CadIr, SolvedSurfaceGeometry) {
    use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw};
    use cadmpeg_ir::geometry::nurbs::{
        NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
    };
    use cadmpeg_ir::ids::ProceduralSurfaceId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::NonZeroReal;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let construction = ProceduralSurfaceId::mint("test:model:construction#blend").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(
            BlendSurfacePayload::try_new(
                [None, None],
                None,
                BlendRadiusLaw::Constant {
                    signed_radius: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
                },
                BlendCrossSection::Circular,
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    let surface = ir.geometry.faces[0].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let pole = |x: f64, y: f64, z: f64, weight: f64| WeightedPole3 {
        point: Point3::new(x, y, z),
        weight: NonZeroReal::new(weight).unwrap(),
    };
    let row = |x: f64| {
        vec![
            pole(x, 1.0, 0.0, 1.0),
            pole(x, 1.0, 1.0, std::f64::consts::FRAC_1_SQRT_2),
            pole(x, 0.0, 1.0, 1.0),
        ]
    };
    let sample = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsPoleGrid::Rational {
            rows: vec![row(0.0), row(direction)],
        },
        false,
    )
    .unwrap();
    ir.finalize();
    (ir, SolvedSurfaceGeometry::Nurbs(sample))
}

#[test]
fn a_sampled_blend_fit_faces_away_from_its_ball_centre() {
    for (direction, reversed) in [(1.0, true), (-1.0, false)] {
        let (ir, sample) = sampled_blend(direction);
        let owners = Owners::new(&ir);
        let surface = owners
            .surface(ir.geometry.faces[0].surface.as_str())
            .unwrap();
        let ctx = crate::test_support::builders::service_context();
        let SolvedSurfaceGeometry::Nurbs(fit) =
            sampled_blend_facing_away(&ctx, &owners, surface, sample).unwrap()
        else {
            panic!("a NURBS fit");
        };
        assert_eq!(fit.normal_reversed(), reversed, "{direction}");
    }
}

#[test]
fn declared_normal_respects_procedural_chart_offset_reversal() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::ParallelOffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{Face, Sense};
    use cadmpeg_ir::CadIr;

    for reversed in [false, true] {
        let mut ir = CadIr::empty();
        let support = SurfaceId::mint("test:model:surface#support").unwrap();
        let offset = SurfaceId::mint("test:model:surface#offset").unwrap();
        let construction =
            ProceduralSurfaceId::mint("test:model:surface-construction#offset").unwrap();
        let rows = vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        ];
        let nurbs = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial { rows },
            reversed,
        )
        .unwrap();
        ir.geometry.surfaces.push(Surface::new(
            support.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::ParallelOffset(
                ParallelOffsetSurfaceConstruction::try_new(support, 2.0, None).unwrap(),
            ),
            None,
        ));
        let offset_surface = Surface::new(
            offset.clone(),
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        );
        ir.geometry.surfaces.push(offset_surface);
        ir.finalize();
        let owners = Owners::new(&ir);
        let surface = owners.surface(offset.as_str()).unwrap();
        let is_reversed = super::offset_base_normal_reversed(&owners, surface);
        assert_eq!(is_reversed, reversed);
        let chart = Chart::Procedural(ProceduralChart {
            surface: &surface.id,
            placement: Placement::identity(),
            periods: [None, None],
            seeds: [[0.0, 0.0], [0.0, 0.0]],
            seed_counts: [0, 0],
            clamps: [None, None],
            linear_v: false,
            normal_reversed: is_reversed,
        });
        let face = Face::new(
            cadmpeg_ir::ids::FaceId::mint("test:model:face#offset").unwrap(),
            cadmpeg_ir::ids::ShellId::mint("test:model:shell#offset").unwrap(),
            offset,
            Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        );
        let reading = crate::boundary::declared_normal(&face, Some(&chart));
        assert_eq!(
            reading,
            if reversed {
                crate::report::NormalReading::Reversed
            } else {
                crate::report::NormalReading::Surface
            }
        );
    }
}
