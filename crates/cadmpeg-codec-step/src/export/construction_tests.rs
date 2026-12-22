// SPDX-License-Identifier: Apache-2.0
//! Supported constructions remain writable without a solved surface cache.

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::legacy_cache::CacheContract;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revision_forms::{
    RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
};
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, PcurveId, ProceduralSurfaceId, SurfaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveI64;
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::CadIr;
use std::io::Cursor;

#[test]
fn a_writable_surface_construction_preserves_faces_without_a_solved_cache() {
    for opaque_cache in [false, true] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("cube plane")
        };
        let directrix = CurveId::mint("test:model:curve#directrix").unwrap();
        let direction = plane.frame().binormal().into();
        ir.geometry.curves.push(Curve {
            id: directrix.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(plane.origin().get(), *plane.frame().reference().as_raw())
                    .unwrap(),
            )),
            parameter_range: None,
            source_object: None,
        });
        let owner = ir.geometry.surfaces[0].id.clone();
        ir.geometry
            .add_procedural_surface(
                &owner,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint("test:model:procedural-surface#sweep").unwrap(),
                    ProceduralSurfaceDefinition::LinearSweep(
                        LinearSweepSurfaceConstruction::try_new(directrix, direction).unwrap(),
                    ),
                    None,
                ),
            )
            .unwrap();
        let SurfaceGeometry::Procedural { cache, .. } = &mut ir.geometry.surfaces[0].geometry
        else {
            panic!("construction owner")
        };
        *cache = opaque_cache.then_some(SolvedSurfaceGeometry::Unknown { record: None });
        cadmpeg_ir::examples::add_document_root(&mut ir);
        let checked = cadmpeg_ir::validate_neutral(&ir).unwrap();
        assert!(checked.is_ok(), "{:?}", checked.findings);
        let mut bytes = Vec::new();
        let report = super::write_step(
            &ir,
            &mut bytes,
            crate::StepSchema::Ap214,
            &crate::StepWriteOptions::default(),
        )
        .unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert_eq!(text.matches("ADVANCED_FACE").count(), 6);
        assert!(text.contains("SURFACE_OF_LINEAR_EXTRUSION"));
        assert!(!report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::UnknownSurfaceFaceOmitted.kind()));
        let decoded = crate::StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert_eq!(decoded.ir().geometry.faces.len(), 6);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1);
        let checked = cadmpeg_ir::validate_neutral(decoded.ir()).unwrap();
        assert!(checked.is_ok(), "{:?}", checked.findings);
    }
}

/// The stored directrix of a test extrusion.
struct Directrix {
    degree: u32,
    knots: Vec<f64>,
    points: Vec<Point3>,
    weights: Option<Vec<f64>>,
}

/// The unit cube with face 0 on a cacheless source extrusion along the second
/// axis of its plane. `interval` and `bounds` state the directrix interval and
/// the record U bounds; `directrix_of` receives the plane origin and axes.
/// `pcurves` adds the line pcurves of the plane chart to the face.
///
/// Record bounds that reach past the interval map onto it, and the
/// construction then states no revision form, so it cannot be reversed.
fn source_extrusion_cube(
    interval: [f64; 2],
    bounds: Option<[f64; 2]>,
    reversed: bool,
    pcurves: bool,
    directrix_of: impl Fn(Point3, Vector3, Vector3) -> Directrix,
) -> (CadIr, SurfaceId) {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
        &ir.geometry.surfaces[0].geometry
    else {
        panic!("cube plane")
    };
    let origin = plane.origin().get();
    let along = *plane.frame().reference().as_raw();
    let sweep = *plane.frame().binormal().as_raw();
    let owner = ir.geometry.surfaces[0].id.clone();
    if pcurves {
        add_face_pcurves(&mut ir, &owner, origin, along, sweep);
    }
    let stored = directrix_of(origin, along, sweep);
    let directrix = CurveId::mint("test:model:curve#directrix").unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                stored.degree,
                stored.knots,
                stored.points,
                stored.weights,
                false,
            )
            .unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    let form = RevisionSurfaceForm {
        revision: PositiveI64::new(1).unwrap(),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![reversed],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization::default()),
        discontinuities: Default::default(),
        tail_flag: false,
        trailing_flags: Vec::new(),
    };
    let mapped = bounds.is_some_and(|[start, end]| start < interval[0] || end > interval[1]);
    assert!(
        !(mapped && reversed),
        "a reversal is stated by a revision form"
    );
    ir.geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("test:model:procedural-surface#extrusion").unwrap(),
                ProceduralSurfaceDefinition::Extrusion(
                    ExtrusionSurfaceConstruction::try_new(
                        directrix,
                        Some(interval),
                        sweep,
                        Some(Point3::new(0.0, 0.0, 0.0)),
                        CacheContract::from_form((!mapped).then_some(form)),
                    )
                    .unwrap(),
                ),
                bounds.map(|[start, end]| {
                    RecordBounds::try_from([Some(start), Some(end), None, None]).unwrap()
                }),
            ),
        )
        .unwrap();
    let SurfaceGeometry::Procedural { cache, .. } = &mut ir.geometry.surfaces[0].geometry else {
        panic!("construction owner")
    };
    *cache = None;
    cadmpeg_ir::examples::add_document_root(&mut ir);
    (ir, owner)
}

/// A line pcurve in the plane chart for each coedge of the face on `surface`.
fn add_face_pcurves(
    ir: &mut CadIr,
    surface: &SurfaceId,
    origin: Point3,
    along: Vector3,
    sweep: Vector3,
) {
    let geometry = &ir.geometry;
    let face = geometry.faces.iter().find(|face| &face.surface == surface);
    let face = face.expect("face on the surface").id.clone();
    let chart = |vertex: &VertexId| {
        let vertex = geometry.vertices.iter().find(|v| &v.id == vertex).unwrap();
        let point = geometry.points.iter().find(|p| p.id == vertex.point);
        let point = point.unwrap().position().get();
        let d = [point.x - origin.x, point.y - origin.y, point.z - origin.z];
        [
            d[0] * along.x + d[1] * along.y + d[2] * along.z,
            d[0] * sweep.x + d[1] * sweep.y + d[2] * sweep.z,
        ]
    };
    let lines = geometry
        .coedges
        .iter()
        .filter(|coedge| {
            let owner = geometry.loops.iter().find(|l| l.id == coedge.owner_loop);
            owner.is_some_and(|l| l.face == face)
        })
        .map(|coedge| {
            let edge = geometry.edges.iter().find(|e| e.id == coedge.edge).unwrap();
            let ends = edge.ends.as_ref().unwrap();
            let [start, end] = [chart(&ends.start), chart(&ends.end)];
            let length = (end[0] - start[0]).hypot(end[1] - start[1]);
            let line = LinePcurve::try_new(
                Point2::new(start[0], start[1]),
                Point2::new((end[0] - start[0]) / length, (end[1] - start[1]) / length),
            )
            .unwrap();
            (coedge.id.clone(), line)
        })
        .collect::<Vec<_>>();
    for (index, (coedge, line)) in lines.into_iter().enumerate() {
        let id = PcurveId::mint(format!("test:model:pcurve#extrusion-{index}")).unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::default(),
        });
        let coedge = ir.geometry.coedges.iter_mut().find(|c| c.id == coedge);
        coedge.unwrap().pcurves.push(PcurveUse {
            pcurve: id,
            isoparametric: Some(true),
            parameter_range: None,
        });
    }
}

fn write(ir: &CadIr) -> (String, cadmpeg_ir::report::export::ExportReport) {
    let mut bytes = Vec::new();
    let report = super::write_step(
        ir,
        &mut bytes,
        crate::StepSchema::Ap214,
        &crate::StepWriteOptions::default(),
    )
    .unwrap();
    (String::from_utf8(bytes).unwrap(), report)
}

fn offset(origin: Point3, axis: Vector3, t: f64) -> Point3 {
    Point3::new(
        origin.x + t * axis.x,
        origin.y + t * axis.y,
        origin.z + t * axis.z,
    )
}

/// The degree-one directrix `D(s) = origin + (scale * s + shift) * along`.
fn line(knots: [f64; 2], scale: f64, shift: f64) -> impl Fn(Point3, Vector3, Vector3) -> Directrix {
    move |origin, along, _| Directrix {
        degree: 1,
        knots: vec![knots[0], knots[0], knots[1], knots[1]],
        points: knots
            .iter()
            .map(|&s| offset(origin, along, scale * s + shift))
            .collect(),
        weights: None,
    }
}

/// The cubic directrix `D(s) = origin + s * along` over `[start, end]` with one
/// interior knot: its poles stand at the Greville abscissae.
fn cubic_line(
    [start, end]: [f64; 2],
    interior: f64,
) -> impl Fn(Point3, Vector3, Vector3) -> Directrix {
    move |origin, along, _| Directrix {
        degree: 3,
        knots: vec![start, start, start, start, interior, end, end, end, end],
        points: [
            start,
            (2.0 * start + interior) / 3.0,
            (start + interior + end) / 3.0,
            (interior + 2.0 * end) / 3.0,
            end,
        ]
        .iter()
        .map(|&s| offset(origin, along, s))
        .collect(),
        weights: None,
    }
}

/// A directrix over `knots` that leaves the plane of the face.
fn curved(
    degree: u32,
    knots: Vec<f64>,
    weights: Option<Vec<f64>>,
) -> impl Fn(Point3, Vector3, Vector3) -> Directrix {
    move |origin, along, sweep| {
        let normal = Vector3::new(
            along.y * sweep.z - along.z * sweep.y,
            along.z * sweep.x - along.x * sweep.z,
            along.x * sweep.y - along.y * sweep.x,
        );
        let poles = knots.len() - usize::try_from(degree).unwrap() - 1;
        Directrix {
            degree,
            knots: knots.clone(),
            points: (0..poles)
                .zip([
                    (-8.0, 0.0),
                    (-3.0, 4.0),
                    (1.0, -2.0),
                    (5.0, 3.0),
                    (9.0, 1.0),
                ])
                .map(|(_, (a, h))| offset(offset(origin, along, a), normal, h))
                .collect(),
            weights: weights.clone(),
        }
    }
}

/// Writes `ir`, reads it back, and compares the written sweep with the model's
/// evaluation of the source construction at the same parameters.
fn assert_written_sweep_matches(ir: &CadIr, surface: &SurfaceId, parameters: &[f64]) -> CadIr {
    let (text, report) = write(ir);
    assert_eq!(text.matches("ADVANCED_FACE").count(), 6);
    for code in [
        crate::loss::StepLossCode::UnknownSurfaceFaceOmitted,
        crate::loss::StepLossCode::GeometryCarrierNotWritten,
    ] {
        assert!(
            !report.losses.iter().any(|loss| loss.code == code.kind()),
            "{:?}",
            report.losses
        );
    }
    let decoded = crate::StepCodec::default()
        .decode(
            &mut Cursor::new(text.into_bytes()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let decoded = decoded.ir().clone();
    let written = decoded
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.geometry.procedural_construction().is_some())
        .expect("written sweep");
    let source_index = ModelIndex::build(ir);
    let written_index = ModelIndex::build(&decoded);
    for &u in parameters {
        for v in [0.0, 3.0] {
            let point = |index: &ModelIndex<'_>, surface: &SurfaceId| {
                model_surface_point_by_id(EvaluationAdmission::Standard, index, surface, u, v)
                    .unwrap()
                    .get()
            };
            let source = point(&source_index, surface);
            let target = point(&written_index, &written.id);
            let distance = (source.x - target.x)
                .hypot(source.y - target.y)
                .hypot(source.z - target.z);
            assert!(distance < 1e-9, "at {u} {v}: {distance}");
        }
    }
    decoded
}

/// The written sweep stands in the chart of the source for each way the source
/// maps `u` to its directrix, and the face pcurves stay on it.
#[test]
fn a_source_extrusion_is_written_in_the_chart_the_model_evaluates() {
    type Case = (
        [f64; 2],
        Option<[f64; 2]>,
        bool,
        Box<dyn Fn(Point3, Vector3, Vector3) -> Directrix>,
    );
    let cases: [Case; 5] = [
        // No record bounds: `u` is the directrix parameter.
        (
            [-16.0, 16.0],
            None,
            false,
            Box::new(line([-16.0, 16.0], 1.0, 0.0)),
        ),
        // Equal bounds, with an interior knot that no map may move.
        (
            [-12.1, 13.3],
            Some([-12.1, 13.3]),
            false,
            Box::new(cubic_line([-12.1, 13.3], 0.1)),
        ),
        // The same without bounds.
        (
            [-12.1, 13.3],
            None,
            false,
            Box::new(cubic_line([-12.1, 13.3], 0.1)),
        ),
        // Bounds that map affinely onto the interval.
        (
            [0.0, 64.0],
            Some([-16.0, 16.0]),
            false,
            Box::new(line([0.0, 64.0], 0.5, -16.0)),
        ),
        // A reversed directrix runs `D(-u)`.
        (
            [-16.0, 16.0],
            Some([-16.0, 16.0]),
            true,
            Box::new(line([-16.0, 16.0], -1.0, 0.0)),
        ),
    ];
    for (interval, bounds, reversed, directrix) in cases {
        let (ir, surface) = source_extrusion_cube(interval, bounds, reversed, true, directrix);
        let checked = cadmpeg_ir::validate_neutral(&ir).unwrap();
        assert!(checked.is_ok(), "{:?}", checked.findings);
        assert!(write(&ir).0.contains("PCURVE("));
        let decoded = assert_written_sweep_matches(&ir, &surface, &[-7.0, 0.0, 2.5, 10.0]);
        let checked = cadmpeg_ir::validate_neutral(&decoded).unwrap();
        assert!(checked.is_ok(), "{:?}", checked.findings);
    }
}

/// A rational directrix and a cubic one with an interior knot keep their shape
/// and parameterization when mapped, reversed or unmoved.
#[test]
fn a_curved_source_directrix_is_written_in_the_chart_the_model_evaluates() {
    for (degree, inner, weights) in [
        (2, vec![0.25], Some(vec![1.0, 0.5, 2.0, 1.0])),
        (3, vec![0.375], None),
    ] {
        for (stored, interval, bounds, reversed) in [
            ([0.0, 64.0], [0.0, 64.0], Some([-16.0, 16.0]), false),
            ([-24.0, 16.0], [-16.0, 24.0], None, true),
            ([-16.0, 16.0], [-16.0, 16.0], Some([-16.0, 16.0]), false),
        ] {
            let order = usize::try_from(degree).unwrap() + 1;
            let knots = std::iter::repeat_n(stored[0], order)
                .chain(
                    inner
                        .iter()
                        .map(|&t| stored[0] + t * (stored[1] - stored[0])),
                )
                .chain(std::iter::repeat_n(stored[1], order))
                .collect();
            let (ir, surface) = source_extrusion_cube(
                interval,
                bounds,
                reversed,
                false,
                curved(degree, knots, weights.clone()),
            );
            assert_written_sweep_matches(&ir, &surface, &[-15.0, -9.0, -1.0, 6.0, 15.0]);
        }
    }
}

/// A directrix that runs along the sweep bounds no area, and an interval that
/// leaves the knot domain states no sweep, so the face stays out.
#[test]
fn a_source_extrusion_with_no_exact_sweep_is_not_written() {
    let along_the_sweep = |origin: Point3, _: Vector3, sweep: Vector3| Directrix {
        degree: 1,
        knots: vec![-16.0, -16.0, 16.0, 16.0],
        points: vec![offset(origin, sweep, -16.0), offset(origin, sweep, 16.0)],
        weights: None,
    };
    for (ir, _) in [
        source_extrusion_cube([-16.0, 16.0], None, false, false, along_the_sweep),
        source_extrusion_cube(
            [-32.0, 32.0],
            None,
            false,
            false,
            line([-16.0, 16.0], 1.0, 0.0),
        ),
    ] {
        let (text, report) = write(&ir);
        assert!(!text.contains("SURFACE_OF_LINEAR_EXTRUSION"));
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::UnknownSurfaceFaceOmitted.kind()));
    }
}

/// An interval that rounding put one ulp past the last knot still states a
/// sweep.
#[test]
fn a_source_interval_one_ulp_past_the_knot_domain_is_written() {
    let (ir, surface) = source_extrusion_cube(
        [-16.0, 16.0_f64.next_up()],
        None,
        false,
        true,
        line([-16.0, 16.0], 1.0, 0.0),
    );
    assert_written_sweep_matches(&ir, &surface, &[-7.0, 0.0, 10.0]);
}

/// The moved copy of a directrix does not stand for the curve of an edge that
/// was not written.
#[test]
fn a_moved_directrix_that_an_edge_owns_is_still_reported() {
    let (mut ir, _) = source_extrusion_cube(
        [0.0, 64.0],
        Some([-16.0, 16.0]),
        false,
        false,
        line([0.0, 64.0], 0.5, -16.0),
    );
    let directrix = CurveId::mint("test:model:curve#directrix").unwrap();
    let mut edge = ir.geometry.edges[0].clone();
    edge.id = EdgeId::mint("test:model:edge#on-directrix").unwrap();
    edge.carrier = EdgeCarrier::new(Some(directrix.clone()), Some([0.0, 64.0])).unwrap();
    ir.geometry.edges.push(edge);
    let (_, report) = write(&ir);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == crate::loss::StepLossCode::GeometryCarrierNotWritten.kind()
                && loss.message.contains(directrix.as_str())
        }),
        "{:?}",
        report.losses
    );
}

/// Record bounds narrower than the interval leave the written knots on the
/// directrix parameters, so each face pcurve still follows its 3D edge on the
/// written surface.
#[test]
fn narrowed_record_bounds_keep_the_written_surface_under_its_pcurves() {
    // The bounds cover the parameters of the face, inside the interval.
    let (ir, surface) = source_extrusion_cube(
        [-16.0, 16.0],
        Some([-10.0, 10.0]),
        false,
        true,
        line([-16.0, 16.0], 1.0, 0.0),
    );
    assert!(write(&ir).0.contains("PCURVE("));
    let decoded = assert_written_sweep_matches(&ir, &surface, &[-10.0, 0.0, 10.0]);
    let written = decoded
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.geometry.procedural_construction().is_some())
        .expect("written sweep");
    let index = ModelIndex::build(&decoded);
    let geometry = &ir.geometry;
    let position = |vertex: &VertexId| {
        let vertex = geometry.vertices.iter().find(|v| &v.id == vertex).unwrap();
        let point = geometry.points.iter().find(|p| p.id == vertex.point);
        point.unwrap().position().get()
    };
    let face = geometry.faces.iter().find(|face| face.surface == surface);
    let face = face.expect("face on the surface");
    let mut checked = 0;
    for coedge in &geometry.coedges {
        let owner = geometry.loops.iter().find(|l| l.id == coedge.owner_loop);
        if owner.is_none_or(|l| l.face != face.id) {
            continue;
        }
        let edge = geometry.edges.iter().find(|e| e.id == coedge.edge).unwrap();
        let ends = edge.ends.as_ref().unwrap();
        let [start, end] = [position(&ends.start), position(&ends.end)];
        let length = (end.x - start.x)
            .hypot(end.y - start.y)
            .hypot(end.z - start.z);
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
            .unwrap();
        for fraction in [0.0, 0.25, 1.0] {
            let uv = pcurve_uv(
                EvaluationAdmission::Standard,
                &pcurve.geometry,
                fraction * length,
            )
            .unwrap()
            .get();
            let point = model_surface_point_by_id(
                EvaluationAdmission::Standard,
                &index,
                &written.id,
                uv.u,
                uv.v,
            )
            .unwrap()
            .get();
            let distance = (point.x - (start.x + fraction * (end.x - start.x)))
                .hypot(point.y - (start.y + fraction * (end.y - start.y)))
                .hypot(point.z - (start.z + fraction * (end.z - start.z)));
            assert!(distance < 1e-9, "at {} {}: {distance}", uv.u, uv.v);
        }
        checked += 1;
    }
    assert_eq!(checked, 4);
}
