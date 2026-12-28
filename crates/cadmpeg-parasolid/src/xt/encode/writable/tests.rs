// SPDX-License-Identifier: Apache-2.0
//! Unit tests for carrier reduction before XT writing.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ParabolaCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use super::writable_model;
use crate::test_support::derived::{derived_model, linear_sweep};
use crate::test_support::intersection::{blend_on_laned_offset_spine, blend_on_offset_spine};
use crate::test_support::polyline::cube_with_unbounded_polyline_edge;

const PLACED_COORDINATE_TOLERANCE: f64 = 1.0e-12;

fn quarter_turn() -> Transform {
    cadmpeg_test_support::model::quarter_turn_z(10.0, 20.0, 30.0)
}

fn mirror() -> Transform {
    cadmpeg_test_support::model::scale_xyz(-1.0, 1.0, 1.0)
}

fn cube() -> CadIr {
    cadmpeg_ir::examples::unit_cube().expect("the example cube")
}

fn close(left: [f64; 3], right: [f64; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= PLACED_COORDINATE_TOLERANCE)
}

fn raw(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

fn vector(value: Vector3) -> [f64; 3] {
    [value.x, value.y, value.z]
}

fn placed_plane() -> SurfaceGeometry {
    let plane = PlaneSurface::try_new(
        Point3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a plane");
    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        PlacedSurface::try_new(
            Box::new(SolvedSurfaceGeometry::Plane(plane)),
            quarter_turn(),
        )
        .expect("one placement"),
    ))
}

#[test]
fn a_rigidly_placed_plane_states_the_placed_origin_and_frame() {
    let mut ir = cube();
    ir.geometry.surfaces[0].geometry = placed_plane();
    let writable = writable_model(&ir).expect("the model is writable");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
        &writable.ir.geometry.surfaces[0].geometry
    else {
        panic!("the placed plane states a plane");
    };
    assert!(close(raw(plane.origin().get()), [10.0, 21.0, 30.0]));
    assert!(close(
        vector(*plane.frame().axis().as_raw()),
        [0.0, 0.0, 1.0]
    ));
    assert!(close(
        vector(*plane.frame().reference().as_raw()),
        [0.0, 1.0, 0.0]
    ));
}

#[test]
fn a_placement_chain_composes_outermost_first() {
    let circle = CircleCurve::try_new(
        Point3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    )
    .expect("a circle");
    let inner = PlacedCurve::try_new(
        Box::new(SolvedCurveGeometry::Circle(circle)),
        quarter_turn(),
    )
    .expect("one placement");
    let outer = PlacedCurve::try_new(
        Box::new(SolvedCurveGeometry::Transformed(inner)),
        quarter_turn(),
    )
    .expect("two placements");
    let mut ir = cube();
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(outer));
    let writable = writable_model(&ir).expect("the model is writable");
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(placed)) =
        &writable.ir.geometry.curves[0].geometry
    else {
        panic!("the placed circle states a circle");
    };
    assert!(close(raw(placed.center().get()), [-11.0, 30.0, 60.0]));
    assert!(close(
        vector(*placed.frame().reference().as_raw()),
        [-1.0, 0.0, 0.0]
    ));
    assert_eq!(placed.radius().get(), 2.0);
}

#[test]
fn a_mirrored_analytic_carrier_stays_placed() {
    let mut ir = cube();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed)) = placed_plane() else {
        panic!("a placed plane");
    };
    let mirrored =
        PlacedSurface::try_new(Box::new(placed.basis().clone()), mirror()).expect("one placement");
    ir.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(mirrored));
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(matches!(
        writable.ir.geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(_))
    ));
}

#[test]
fn a_mirrored_nurbs_curve_places_its_poles() {
    let finite = |values: &[f64]| {
        values
            .iter()
            .map(|value| FiniteReal::new(*value).expect("a finite knot"))
            .collect::<Vec<_>>()
    };
    let pole = |x: f64, y: f64| FinitePoint3::new(Point3::new(x, y, 0.0)).expect("a pole");
    let nurbs = NurbsCurve::from_finite_lanes(
        1,
        finite(&[0.0, 0.0, 1.0, 1.0]),
        vec![pole(1.0, 2.0), pole(3.0, 4.0)],
        None,
        false,
    )
    .expect("a line segment");
    let placed = PlacedCurve::try_new(Box::new(SolvedCurveGeometry::Nurbs(nurbs)), mirror())
        .expect("one placement");
    let mut ir = cube();
    ir.geometry.curves[0].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed));
    let writable = writable_model(&ir).expect("the model is writable");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &writable.ir.geometry.curves[0].geometry
    else {
        panic!("the placed B-spline states a B-spline");
    };
    let poles: Vec<[f64; 3]> = nurbs
        .control_points()
        .into_iter()
        .map(|pole| raw(pole.get()))
        .collect();
    assert_eq!(poles, [[-1.0, 2.0, 0.0], [-3.0, 4.0, 0.0]]);
}

#[test]
fn a_cached_procedural_curve_states_its_cache_and_names_its_construction() {
    use cadmpeg_ir::geometry::{procedural_curves::ProceduralCurveDefinition, ProceduralCurve};
    use cadmpeg_ir::ids::ProceduralCurveId;

    use super::{CarrierFamily, ReducedProcedural};

    let mut ir = cube();
    let CurveGeometry::Solved(cache) = ir.geometry.curves[0].geometry.clone() else {
        panic!("the cube states solved curves");
    };
    let construction = ProceduralCurveId::mint("test:model:exact#0").expect("identity grammar");
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Exact { cache: None },
    ));
    ir.geometry.curves[0].geometry = CurveGeometry::Procedural {
        construction,
        cache: Some(cache.clone()),
    };
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(
        writable.ir.geometry.curves[0].geometry,
        CurveGeometry::Solved(cache)
    );
    assert_eq!(
        writable.reduced,
        [ReducedProcedural {
            carrier: CarrierFamily::Curve,
            id: ir.geometry.curves[0].id.to_string(),
            construction: "exact".to_owned(),
        }]
    );
}

#[test]
fn an_unreferenced_opaque_carrier_is_omitted_and_named() {
    use super::{CarrierFamily, OmissionReason, OmittedCarrier};
    use cadmpeg_ir::geometry::{Curve, Surface};
    use cadmpeg_ir::ids::{CurveId, SurfaceId};

    let mut ir = cube();
    let curve = CurveId::mint("test:model:curve#opaque").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
    ));
    let surface = SurfaceId::mint("test:model:surface#opaque").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
    ));
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(
        writable.ir.geometry.curves.len(),
        ir.geometry.curves.len() - 1
    );
    assert_eq!(
        writable.ir.geometry.surfaces.len(),
        ir.geometry.surfaces.len() - 1
    );
    assert_eq!(
        writable.omitted,
        [
            OmittedCarrier {
                carrier: CarrierFamily::Surface,
                id: surface.to_string(),
                kind: "opaque".to_owned(),
                reason: OmissionReason::NoRecordFamily,
            },
            OmittedCarrier {
                carrier: CarrierFamily::Curve,
                id: curve.to_string(),
                kind: "opaque".to_owned(),
                reason: OmissionReason::NoRecordFamily,
            },
        ]
    );
}

#[test]
fn an_edge_on_an_opaque_curve_states_no_curve() {
    let mut ir = cube();
    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("a curved edge");
    for carrier in &mut ir.geometry.curves {
        if carrier.id == curve {
            carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
        }
    }
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(
        writable.ir.geometry.curves.len(),
        ir.geometry.curves.len() - 1
    );
    assert_eq!(writable.ir.geometry.edges[0].curve(), None);
    assert_eq!(
        writable.opaque.edge_curves,
        [ir.geometry.edges[0].id.to_string()]
    );
    assert!(writable.opaque.faces.is_empty());
    assert_eq!(writable.omitted.len(), 1);
    assert_eq!(writable.omitted[0].id, curve.to_string());
}

#[test]
fn an_edge_on_the_offset_of_an_ellipse_states_a_fitted_curve() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;

    let mut ir = cube();
    let [low, high] = ir.geometry.edges[0]
        .param_range()
        .expect("a bounded edge")
        .get();
    let owner = cadmpeg_test_support::cacheless::state_first_edge_as_an_ellipse_offset(&mut ir);
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(writable.fitted_curves, [owner.to_string()]);
    assert!(writable.opaque.edge_curves.is_empty());
    assert!(writable.reduced.is_empty());
    let written = writable
        .ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == owner)
        .expect("the edge keeps its curve");
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    for share in [0.0, 0.3, 0.5, 0.9, 1.0] {
        let at = low + (high - low) * share;
        let expected = cadmpeg_ir::eval::model_curve_point_by_id(
            EvaluationAdmission::Standard,
            &index,
            &owner,
            at,
        )
        .expect("the offset has a point");
        let found = super::curve_point(&written.geometry, at)
            .expect("no refusal")
            .expect("the fitted curve has a point");
        assert!(found.get().distance(expected.get()) <= ir.tolerances.linear.get());
    }
}

#[test]
fn a_face_on_an_opaque_surface_is_omitted_and_its_solid_states_a_sheet() {
    use cadmpeg_ir::topology::BodyKind;
    let mut ir = cube();
    let face = ir.geometry.faces[0].clone();
    for carrier in &mut ir.geometry.surfaces {
        if carrier.id == face.surface {
            carrier.geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        }
    }
    let writable = writable_model(&ir).expect("the model is writable");
    let model = &writable.ir.geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len() - 1);
    assert!(model.loops.iter().all(|loop_| loop_.face != face.id));
    assert!(model
        .surfaces
        .iter()
        .all(|surface| surface.id != face.surface));
    assert!(model.faces.iter().all(|candidate| candidate.id != face.id));
    assert_eq!(model.edges.len(), ir.geometry.edges.len());
    assert_eq!(model.vertices.len(), ir.geometry.vertices.len());
    assert!(model.coedges.iter().all(|coedge| model
        .coedges
        .iter()
        .any(|other| other.id == coedge.radial_next)));
    assert_eq!(model.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(writable.opaque.faces.len(), 1);
    assert_eq!(writable.opaque.faces[0].face, face.id.to_string());
    assert_eq!(
        writable.opaque.sheet_bodies,
        [ir.geometry.bodies[0].id.to_string()]
    );
}

#[test]
fn a_blend_on_an_opaque_support_is_omitted_with_its_face() {
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        legacy_cache::CacheContract, procedural_surfaces::ProceduralSurfaceDefinition,
        ProceduralSurface,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    let mut ir = cube();
    let opaque = SurfaceId::mint("test:model:surface#opaque").expect("identity grammar");
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            opaque.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
    let construction = ProceduralSurfaceId::mint("test:model:blend#0").expect("identity grammar");
    let blend = cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
        [
            Some(BlendSupport {
                surface: ir.geometry.surfaces[1].id.clone(),
                reversed: false,
            }),
            Some(BlendSupport {
                surface: opaque.clone(),
                reversed: false,
            }),
        ],
        Some(ir.geometry.curves[0].id.clone()),
        BlendRadiusLaw::constant(1.0).expect("a finite radius"),
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .expect("a blend");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    let face_surface = ir.geometry.faces[0].surface.clone();
    for carrier in &mut ir.geometry.surfaces {
        if carrier.id == face_surface {
            carrier.geometry = SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            };
        }
    }
    let writable = writable_model(&ir).expect("the model is writable");
    let model = &writable.ir.geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len() - 1);
    assert!(model
        .procedural_surfaces
        .iter()
        .all(|procedural| procedural.id != construction));
    assert!(model
        .surfaces
        .iter()
        .all(|surface| surface.id != opaque && surface.id != face_surface));
    assert_eq!(writable.opaque.faces.len(), 1);
}

fn cube_with_polar_pcurve() -> (CadIr, cadmpeg_ir::ids::PcurveId) {
    use cadmpeg_ir::geometry::pcurve::{
        Pcurve, PcurveGeometry, PcurveMetadata, PolarHarmonicPcurve,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = cube();
    let id = cadmpeg_ir::ids::PcurveId::mint("test:cube:pcurve#polar").expect("a pcurve id");
    let geometry = PolarHarmonicPcurve::try_new(
        Point2::new(0.0, 0.0),
        Point2::new(0.0, -1.0),
        Point2::new(1.0, 0.0),
        1.0,
        1.0,
        0.0,
    )
    .expect("a polar harmonic curve");
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::PolarHarmonic(geometry),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves = vec![PcurveUse::new(id.clone())];
    (ir, id)
}

#[test]
fn a_polar_pcurve_on_an_edge_with_a_curve_is_omitted_and_named() {
    let (ir, id) = cube_with_polar_pcurve();
    let coedge = ir.geometry.coedges[0].id.to_string();
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.ir.geometry.coedges[0].pcurves.is_empty());
    assert!(writable
        .ir
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.id != id));
    assert_eq!(
        writable.omitted_pcurves,
        vec![super::PcurveUseRecord {
            coedge,
            pcurve: id.to_string(),
            kind: "polar harmonic".to_owned(),
        }]
    );
}

#[test]
fn a_polar_pcurve_on_an_edge_without_a_curve_stays_for_the_writer_to_refuse() {
    use cadmpeg_ir::topology::EdgeCarrier;

    let (mut ir, id) = cube_with_polar_pcurve();
    let edge = ir.geometry.coedges[0].edge.clone();
    for candidate in &mut ir.geometry.edges {
        if candidate.id == edge {
            candidate.carrier = EdgeCarrier::Free;
        }
    }
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.omitted_pcurves.is_empty());
    assert_eq!(writable.ir.geometry.coedges[0].pcurves[0].pcurve, id);
}

#[test]
fn a_polar_pcurve_whose_uses_reach_their_edge_is_fitted_and_named() {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

    let (ir, index) =
        crate::test_support::pcurve::polar_ray_pcurve_cube().expect("the pcurve fixture");
    let coedge = &ir.geometry.coedges[index];
    let pcurve = coedge.pcurves[0].pcurve.clone();
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.omitted_pcurves.is_empty());
    assert!(writable.unreached_pcurves.is_empty());
    assert_eq!(
        writable.fitted_pcurves,
        vec![super::PcurveUseRecord {
            coedge: coedge.id.to_string(),
            pcurve: pcurve.to_string(),
            kind: "polar NURBS".to_owned(),
        }]
    );
    assert_eq!(
        writable.ir.geometry.coedges[index].pcurves[0].pcurve,
        pcurve
    );
    let written = writable
        .ir
        .geometry
        .pcurves
        .iter()
        .find(|row| row.id == pcurve)
        .expect("the fitted pcurve");
    assert!(matches!(written.geometry, PcurveGeometry::Nurbs { .. }));
}

#[test]
fn an_offset_support_stays_while_its_offset_is_written() {
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, ProceduralSurface, Surface,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};

    let mut ir = cube();
    let offset_over = |ir: &mut CadIr, ordinal: usize| {
        let sweep = ProceduralSurfaceId::mint(format!("test:model:sweep#{ordinal}"))
            .expect("identity grammar");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            sweep.clone(),
            linear_sweep(ir, [0.0, 0.0, 2.0]),
            None,
        ));
        let support =
            SurfaceId::mint(format!("test:model:support#{ordinal}")).expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            support.clone(),
            SurfaceGeometry::Procedural {
                construction: sweep,
                cache: None,
            },
        ));
        let construction = ProceduralSurfaceId::mint(format!("test:model:offset#{ordinal}"))
            .expect("identity grammar");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::neutral(
                    support.clone(),
                    FiniteReal::new(1.0).expect("a finite distance"),
                )
                .with_linear_support_extension(true),
            ),
            None,
        ));
        let surface =
            SurfaceId::mint(format!("test:model:offset-surf#{ordinal}")).expect("identity grammar");
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
        ));
        (support, surface)
    };
    let (kept_support, kept) = offset_over(&mut ir, 0);
    let (omitted_support, omitted) = offset_over(&mut ir, 1);
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == omitted_support)
        .expect("the omitted support")
        .geometry = elliptical_cone();
    ir.geometry.faces[0].surface = kept.clone();
    let writable = writable_model(&ir).expect("the model is writable");
    let written: Vec<&SurfaceId> = writable
        .ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| &surface.id)
        .collect();
    assert!(written.contains(&&kept));
    assert!(written.contains(&&kept_support));
    assert!(!written.contains(&&omitted));
    assert!(!written.contains(&&omitted_support));
}

fn elliptical_cone() -> SurfaceGeometry {
    SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cone(1.0, 0.5, 0.3))
}

fn offset_of_first_surface(ir: &CadIr) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
        ir.geometry.surfaces[0].id.clone(),
        FiniteReal::ONE,
    ))
}

fn face_on_construction(
    surface: Option<SurfaceGeometry>,
    curve: Option<CurveGeometry>,
    definition: impl FnOnce(&CadIr) -> ProceduralSurfaceDefinition,
) -> CadIr {
    let mut ir = cube();
    let mut support = ir.geometry.surfaces[0].clone();
    support.id = SurfaceId::mint("test:model:surface#named").expect("identity grammar");
    support.geometry = surface.unwrap_or(support.geometry);
    ir.geometry.surfaces.insert(0, support);
    let mut directrix = ir.geometry.curves[0].clone();
    directrix.id = CurveId::mint("test:model:curve#named").expect("identity grammar");
    directrix.geometry = curve.unwrap_or(directrix.geometry);
    ir.geometry.curves.insert(0, directrix);
    let mut ir = derived_model(ir, definition);
    let derived = ir.geometry.surfaces.last().expect("the derived surface");
    ir.geometry.faces[0].surface = derived.id.clone();
    ir
}

#[test]
fn a_face_whose_construction_names_a_carrier_with_no_record_is_omitted() {
    let parabola = CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("a parabola"),
    ));
    let sweep = |ir: &CadIr| linear_sweep(ir, [0.0, 0.0, 1.0]);
    let cases = [
        (face_on_construction(None, None, sweep), 0),
        (face_on_construction(None, Some(parabola), sweep), 1),
        (face_on_construction(None, None, offset_of_first_surface), 0),
        (
            face_on_construction(Some(elliptical_cone()), None, offset_of_first_surface),
            1,
        ),
    ];
    for (position, (ir, omitted)) in cases.into_iter().enumerate() {
        let writable = writable_model(&ir).expect("the model is writable");
        let model = &writable.ir.geometry;
        assert_eq!(writable.opaque.faces.len(), omitted, "case {position}");
        assert_eq!(
            model.faces.len(),
            ir.geometry.faces.len() - omitted,
            "case {position}"
        );
        let named = model
            .surfaces
            .iter()
            .any(|row| row.id.as_str() == "test:model:surface#named")
            && model
                .curves
                .iter()
                .any(|row| row.id.as_str() == "test:model:curve#named");
        assert_eq!(named, omitted == 0, "case {position}");
    }
}

fn cube_with_unreferenced(
    definition: impl FnOnce(
        &CadIr,
    )
        -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
) -> (CadIr, cadmpeg_ir::ids::SurfaceId) {
    let ir = derived_model(cube(), definition);
    let surface = ir
        .geometry
        .surfaces
        .last()
        .expect("the derived surface")
        .id
        .clone();
    (ir, surface)
}

#[test]
fn an_unreferenced_unit_sweep_of_a_written_curve_stays() {
    let (ir, surface) = cube_with_unreferenced(|ir| linear_sweep(ir, [0.0, 0.6, 0.8]));
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.omitted.is_empty());
    assert!(writable
        .ir
        .geometry
        .surfaces
        .iter()
        .any(|written| written.id == surface));
}

#[test]
fn an_unreferenced_sweep_vector_of_another_length_stays_writable() {
    let (ir, surface) = cube_with_unreferenced(|ir| linear_sweep(ir, [0.0, 0.0, 2.0]));
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(
        writable.omitted.is_empty(),
        "non-unit linear sweep omitted: {:?}",
        writable.omitted
    );
    assert!(writable
        .ir
        .geometry
        .surfaces
        .iter()
        .any(|written| written.id == surface));
}

fn push_blend(
    ir: &mut CadIr,
    ordinal: usize,
    supports: [cadmpeg_ir::ids::SurfaceId; 2],
) -> cadmpeg_ir::ids::SurfaceId {
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        legacy_cache::CacheContract, procedural_surfaces::ProceduralSurfaceDefinition,
        ProceduralSurface, Surface,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};

    let construction =
        ProceduralSurfaceId::mint(format!("test:model:blend#{ordinal}")).expect("identity grammar");
    let surface =
        SurfaceId::mint(format!("test:model:blend-surf#{ordinal}")).expect("identity grammar");
    let [first, second] = supports;
    let blend = BlendSurfacePayload::try_new(
        [
            Some(BlendSupport {
                surface: first,
                reversed: false,
            }),
            Some(BlendSupport {
                surface: second,
                reversed: true,
            }),
        ],
        Some(ir.geometry.curves[0].id.clone()),
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(2.0).expect("a finite radius"),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .expect("a constant-radius blend");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
    ));
    surface
}

#[test]
fn an_unreferenced_blend_whose_supports_share_a_blend_stays() {
    let mut ir = cube();
    let faces = [
        ir.geometry.surfaces[0].id.clone(),
        ir.geometry.surfaces[1].id.clone(),
    ];
    let shared = push_blend(&mut ir, 0, faces.clone());
    let inner = push_blend(&mut ir, 1, [shared.clone(), faces[0].clone()]);
    let top = push_blend(&mut ir, 2, [inner.clone(), shared.clone()]);
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.omitted.is_empty(), "{:?}", writable.omitted);
    for surface in [shared, inner, top] {
        assert!(writable
            .ir
            .geometry
            .surfaces
            .iter()
            .any(|written| written.id == surface));
    }
}

#[test]
fn an_unreferenced_cacheless_surface_curve_is_omitted_as_a_surface_curve() {
    use super::{CarrierFamily, OmissionReason};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, surface_curves::SurfaceCurveFamily, Curve,
        ProceduralCurve,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
    use cadmpeg_ir::math::Point2;

    let mut ir = cube();
    let construction =
        ProceduralCurveId::mint("test:model:surface-curve#0").expect("identity grammar");
    let curve = CurveId::mint("test:model:surface-curve-carrier#0").expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    ));
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            None,
            false,
        )
        .expect("a degree-1 pcurve"),
    };
    let surface = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::try_new(
                            [
                                IntcurveSupportSide {
                                    surface: Some(surface),
                                    pcurve: Some(pcurve.into()),
                                    ..IntcurveSupportSide::new()
                                },
                                IntcurveSupportSide::new(),
                            ],
                            [0.0, 1.0],
                            [Vec::new(), Vec::new(), Vec::new()],
                        )
                        .expect("a one-sided context"),
                        tail: None,
                    },
                    fit_tolerance: None,
                },
            ),
        )
        .expect("the construction attaches");
    let writable = writable_model(&ir).expect("the model is writable");
    let [omitted] = &writable.omitted[..] else {
        panic!("one omitted carrier: {:?}", writable.omitted);
    };
    assert_eq!(omitted.carrier, CarrierFamily::Curve);
    assert_eq!(omitted.id, curve.to_string());
    assert_eq!(omitted.reason, OmissionReason::SurfaceCurveWithoutEdge);
    assert!(!writable
        .ir
        .geometry
        .curves
        .iter()
        .any(|written| written.id == curve));
}

/// The chart of a spine follows its written supports, so the spine keeps its
/// construction, whether or not a face lies on the blend.
#[test]
fn a_blend_spine_that_holds_a_chart_stays_procedural() {
    for (ir, spine) in [
        blend_on_offset_spine(true),
        blend_on_offset_spine(false),
        blend_on_laned_offset_spine(),
    ] {
        let writable = writable_model(&ir).expect("the model is writable");
        assert!(writable
            .reduced
            .iter()
            .all(|reduced| reduced.id != spine.to_string()));
    }
}

#[test]
fn a_polyline_without_source_parameters_is_named() {
    use crate::test_support::polyline::{polyline_cube, unparameterized_polyline_cube};

    let (parameterized, _) = polyline_cube(0.0).expect("the polyline fixture");
    assert!(writable_model(&parameterized)
        .expect("the model is writable")
        .indexed_polylines
        .is_empty());
    let (ir, _) = unparameterized_polyline_cube().expect("the polyline fixture");
    let polylines: Vec<String> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
            )
        })
        .map(|curve| curve.id.to_string())
        .collect();
    assert_eq!(
        writable_model(&ir)
            .expect("the model is writable")
            .indexed_polylines,
        polylines
    );
}

#[test]
fn pcurve_uses_stay_only_within_reader_resolution_and_matching_range() {
    use crate::test_support::pcurve::offset_line_pcurve_cube;
    use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
    use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;

    let ir = offset_line_pcurve_cube(0.5 * LINEAR_RESOLUTION_MM).expect("the pcurve fixture");
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.unreached_pcurves.is_empty());
    assert_eq!(writable.ir.geometry.coedges[0].pcurves.len(), 1);

    let ir = offset_line_pcurve_cube(2.0 * LINEAR_RESOLUTION_MM).expect("the pcurve fixture");
    let id = ir.geometry.pcurves[0].id.clone();
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.ir.geometry.coedges[0].pcurves.is_empty());
    assert!(writable
        .ir
        .geometry
        .pcurves
        .iter()
        .all(|pcurve| pcurve.id != id));
    assert_eq!(
        writable.unreached_pcurves,
        vec![super::PcurveUseRecord {
            coedge: ir.geometry.coedges[0].id.to_string(),
            pcurve: id.to_string(),
            kind: "line".to_owned(),
        }]
    );

    let mut ir = offset_line_pcurve_cube(0.0).expect("the pcurve fixture");
    ir.geometry.coedges[0].pcurves[0].parameter_range =
        Some(DirectedParameterRange::new([0.0, 0.5]).expect("a finite range"));
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.ir.geometry.coedges[0].pcurves.is_empty());
    assert_eq!(writable.unreached_pcurves.len(), 1);
}

#[test]
fn a_shell_that_face_omission_disconnects_splits_into_connected_shells() {
    use std::collections::BTreeSet;
    let mut ir = cube();
    let model = &ir.geometry;
    let face_vertices = |face: &cadmpeg_ir::topology::Face| -> BTreeSet<String> {
        model
            .coedges
            .iter()
            .filter(|coedge| {
                model
                    .loops
                    .iter()
                    .any(|loop_| loop_.id == coedge.owner_loop && loop_.face == face.id)
            })
            .flat_map(|coedge| {
                let edge = model
                    .edges
                    .iter()
                    .find(|edge| edge.id == coedge.edge)
                    .expect("the coedge edge");
                [
                    edge.start().unwrap().to_string(),
                    edge.end().unwrap().to_string(),
                ]
            })
            .collect()
    };
    let first = &model.faces[0];
    let opposite = model
        .faces
        .iter()
        .find(|face| face_vertices(face).is_disjoint(&face_vertices(first)))
        .expect("the opposite face");
    let kept = [first.id.clone(), opposite.id.clone()];
    let opaque: BTreeSet<_> = model
        .faces
        .iter()
        .filter(|face| !kept.contains(&face.id))
        .map(|face| face.surface.clone())
        .collect();
    for surface in &mut ir.geometry.surfaces {
        if opaque.contains(&surface.id) {
            surface.geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        }
    }
    let writable = writable_model(&ir).expect("the model is writable");
    let model = &writable.ir.geometry;
    assert_eq!(model.faces.len(), 2);
    assert_eq!(model.shells.len(), 2);
    for shell in &model.shells {
        let shell_faces: Vec<_> = model.stated_shell_faces(&shell.id).collect();
        let [face] = shell_faces.as_slice() else {
            panic!("one face per shell");
        };
        assert_eq!(face.shell, shell.id);
    }
    assert_eq!(
        model
            .regions
            .iter()
            .map(|region| region.stated_shells().count())
            .sum::<usize>(),
        2
    );
}

#[test]
fn omitting_opaque_faces_drops_orphaned_points() {
    use cadmpeg_ir::ids::PointId;
    use cadmpeg_ir::topology::Point;

    let mut ir = cube();
    // Add an unrelated free point that no vertex references.
    let free_point = PointId::mint("test:model:point#free").expect("identity grammar");
    ir.geometry.points.push(Point::new(
        free_point.clone(),
        FinitePoint3::new(Point3::new(9.0, 9.0, 9.0)).expect("finite"),
        None,
    ));
    // Mark every surface opaque so every face, edge, and vertex is omitted.
    for surface in &mut ir.geometry.surfaces {
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    }
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.ir.geometry.faces.is_empty());
    assert!(writable.ir.geometry.edges.is_empty());
    assert!(writable.ir.geometry.vertices.is_empty());
    assert_eq!(
        writable
            .ir
            .geometry
            .points
            .iter()
            .map(|point| &point.id)
            .collect::<Vec<_>>(),
        vec![&free_point],
        "only the unrelated free point should remain"
    );
}

#[test]
fn unbounded_edges_are_named_only_inside_their_polyline_domain() {
    let ir = cube_with_unbounded_polyline_edge(1.0);
    let writable = writable_model(&ir).expect("the model is writable");
    assert_eq!(
        writable.vertex_intervals,
        [ir.geometry.edges[0].id.to_string()]
    );

    let ir = cube_with_unbounded_polyline_edge(0.0);
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(writable.vertex_intervals.is_empty());
}

#[test]
fn unreferenced_polyline_and_polygonal_carriers_stay_writable() {
    use cadmpeg_ir::geometry::sampled::{
        PolygonalSurface, PolylineCurve, PolylineSamples, PolylineVertex,
    };
    use cadmpeg_ir::geometry::{Curve, Surface};
    use cadmpeg_ir::ids::{CurveId, SurfaceId};

    let mut ir = cube();
    let polyline_id = CurveId::mint("test:model:curve#free_polyline").expect("identity grammar");
    let polyline = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: vec![
                PolylineVertex {
                    parameter: 0.0,
                    point: Point3::new(0.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 1.0,
                    point: Point3::new(1.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 2.0,
                    point: Point3::new(1.0, 1.0, 0.0),
                },
            ]
            .try_into()
            .expect("polyline samples"),
        },
        0.0,
    )
    .expect("valid polyline");
    ir.geometry.curves.push(Curve::new(
        polyline_id,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
    ));
    let mesh_id = SurfaceId::mint("test:model:surface#free_mesh").expect("identity grammar");
    let mesh = PolygonalSurface::new(
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 1, 2]],
        0.01,
    )
    .expect("valid mesh");
    ir.geometry.surfaces.push(Surface::new(
        mesh_id,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(mesh)),
    ));
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(
        writable.omitted.is_empty(),
        "writable carriers omitted: {:?}",
        writable.omitted
    );
}

#[test]
fn bounded_edge_on_polyline_reports_dropped_interval() {
    use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    use cadmpeg_ir::geometry::Curve;
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::topology::EdgeCarrier;

    let mut ir = cube();
    let polyline_id = CurveId::mint("test:model:curve#bounded_polyline").expect("identity grammar");
    let polyline = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: vec![
                PolylineVertex {
                    parameter: 0.0,
                    point: Point3::new(0.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 1.0,
                    point: Point3::new(1.0, 0.0, 0.0),
                },
                PolylineVertex {
                    parameter: 2.0,
                    point: Point3::new(2.0, 0.0, 0.0),
                },
            ]
            .try_into()
            .expect("polyline samples"),
        },
        0.0,
    )
    .expect("valid polyline");
    ir.geometry.curves.push(Curve::new(
        polyline_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
    ));
    let edge_id = ir.geometry.edges[0].id.clone();
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(polyline_id.clone()), Some([0.0, 2.0])).expect("bounded");
    assert!(writable_model(&ir)
        .expect("the model is writable")
        .dropped_edge_intervals
        .is_empty());
    ir.geometry.edges[0].carrier =
        EdgeCarrier::new(Some(polyline_id), Some([0.0, 1.0])).expect("bounded");
    let writable = writable_model(&ir).expect("the model is writable");
    assert!(
        writable
            .dropped_edge_intervals
            .contains(&edge_id.to_string()),
        "bounded polyline edge must report dropped interval: {:?}",
        writable.dropped_edge_intervals
    );
}
