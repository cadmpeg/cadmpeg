// SPDX-License-Identifier: Apache-2.0
//! Documents that IGES states through an exact equivalent are written and
//! read back.

use super::body_placement::{shared_cubes, TOPOLOGY_KINDS};
use super::covered_uses::{cube_with_pcurves, first_face_sheet};
use super::positions;
use super::written;
use crate::test_support::decode;
use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
use cadmpeg_ir::examples::{add_document_root, unit_cube};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    ExtrusionSurfaceConstruction, RevolutionSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::ProceduralSurfaceId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, UnitVector3};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, BodyKind, Face, LoopBoundary, LoopRing, PcurveUse, Sense,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::losses::charged;

use crate::test_support::decoded_with;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesVersion;

const OPEN_SHELL: &[u8] = include_bytes!("../../../tests/golden/fixtures/explicit_open_shell.igs");
const LINE: &[u8] = include_bytes!("../../../tests/golden/fixtures/line.igs");
const ELLIPSE: &[u8] = include_bytes!("../../../tests/golden/fixtures/conic_ellipse.igs");
const PARABOLA: &[u8] = include_bytes!("../../../tests/golden/fixtures/conic_parabola.igs");
const COMPOSITE: &[u8] = include_bytes!("../../../tests/golden/fixtures/composite_curve.igs");
const ON_CURVE: f64 = 1.0e-6;
const LOOPLESS_FACE: &[u8] =
    include_bytes!("../../../tests/golden/fixtures/parameter_domain_trimmed_surface.igs");

fn decoded(bytes: &[u8]) -> CadIr {
    decode(bytes.to_vec()).ir().clone()
}

fn directory(bytes: &[u8]) -> Vec<(i64, i64)> {
    let text = std::str::from_utf8(bytes).expect("IGES Fixed ASCII is UTF-8");
    let cards = text
        .lines()
        .filter(|card| card.as_bytes().get(72) == Some(&b'D'))
        .collect::<Vec<_>>();
    cards
        .chunks(2)
        .map(|pair| {
            let field = |card: &str, start: usize| {
                card[start..start + 8]
                    .trim()
                    .parse::<i64>()
                    .expect("a numeric Directory field")
            };
            (field(pair[0], 0), field(pair[1], 32))
        })
        .collect()
}

fn cube_with(rows: [[f64; 4]; 3]) -> CadIr {
    let mut ir = unit_cube().expect("the example cube builds");
    add_document_root(&mut ir);
    ir.geometry.bodies[0].transform = Transform::affine(rows);
    ir
}

fn assert_rows_eq(actual: Option<Transform>, expected: [[f64; 4]; 3]) {
    let actual = actual
        .expect("the body reads back with a transform")
        .affine_rows();
    for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (actual - expected).abs() <= 1.0e-12,
            "{actual} != {expected}"
        );
    }
}

fn transformed(rows: [[f64; 4]; 3], point: [f64; 3]) -> [f64; 3] {
    rows.map(|row| {
        row[0].mul_add(
            point[0],
            row[1].mul_add(point[1], row[2].mul_add(point[2], row[3])),
        )
    })
}

fn near(actual: [f64; 3], expected: [f64; 3]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() <= 1.0e-9)
}

fn assert_points_contain(actual: &[[f64; 3]], expected: &[[f64; 3]]) {
    for point in expected {
        assert!(
            actual.iter().any(|actual| near(*actual, *point)),
            "{point:?} is missing from {actual:?}"
        );
    }
}

fn support<'ir>(ir: &'ir CadIr, face: &Face) -> &'ir SolvedSurfaceGeometry {
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face support reads back");
    match &surface.geometry {
        SurfaceGeometry::Solved(solved) => solved,
        SurfaceGeometry::Procedural { cache, .. } => {
            cache.as_ref().expect("the support reads back solved")
        }
    }
}

fn boundary_pcurves<'ir>(ir: &'ir CadIr, face: &'ir Face) -> Vec<&'ir Pcurve> {
    let geometry = &ir.geometry;
    face.loops
        .stated()
        .filter_map(|loop_id| geometry.loops.iter().find(|loop_| loop_.id == *loop_id))
        .flat_map(cadmpeg_ir::topology::Loop::coedges)
        .filter_map(|coedge_id| {
            geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *coedge_id)
        })
        .flat_map(|coedge| coedge.pcurves.iter())
        .filter_map(|used| {
            geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == used.pcurve)
        })
        .collect()
}

fn boundary_samples(ir: &CadIr) -> Vec<[f64; 3]> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let mut points = Vec::new();
    for face in &ir.geometry.faces {
        let solved = support(ir, face);
        for pcurve in boundary_pcurves(ir, face) {
            let [start, end] = pcurve
                .parameter_range()
                .expect("a bounded parameter curve")
                .get();
            for step in 0..=16 {
                let parameter = (f64::from(step) / 16.0).mul_add(end - start, start);
                let uv = pcurve_uv(&ctx, &pcurve.geometry, parameter)
                    .expect("a parameter point")
                    .get();
                let point = surface_point(&ctx, solved, uv.u, uv.v)
                    .expect("a point on the support")
                    .get();
                points.push([point.x, point.y, point.z]);
            }
        }
    }
    points
}

fn oriented_normal(ir: &CadIr, face: &Face) -> ([f64; 3], [f64; 3]) {
    let solved = support(ir, face);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let uv = boundary_pcurves(ir, face)
        .first()
        .map_or(Point2::new(0.0, 0.0), |pcurve| {
            let [start, end] = pcurve
                .parameter_range()
                .expect("a bounded parameter curve")
                .get();
            pcurve_uv(&ctx, &pcurve.geometry, 0.5 * (start + end))
                .expect("a parameter point")
                .get()
        });
    let at = |u: f64, v: f64| {
        let point = surface_point(&ctx, solved, u, v)
            .expect("a point on the support")
            .get();
        [point.x, point.y, point.z]
    };
    let step = 1.0e-4;
    let difference = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let du = difference(at(uv.u + step, uv.v), at(uv.u - step, uv.v));
    let dv = difference(at(uv.u, uv.v + step), at(uv.u, uv.v - step));
    let normal = [
        du[1].mul_add(dv[2], -du[2] * dv[1]),
        du[2].mul_add(dv[0], -du[0] * dv[2]),
        du[0].mul_add(dv[1], -du[1] * dv[0]),
    ];
    let length = normal.iter().map(|value| value * value).sum::<f64>().sqrt();
    let normal_reversed =
        matches!(solved, SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed());
    let sign = if (face.sense == Sense::Reversed) == normal_reversed {
        1.0
    } else {
        -1.0
    };
    (at(uv.u, uv.v), normal.map(|value| sign * value / length))
}

#[test]
fn a_translated_solid_writes_a_type_124_form_0_and_reads_back_placed() {
    let rows = [
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 3.0],
    ];
    let (losses, bytes) = written(&cube_with(rows), IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.body-omitted").is_empty(),
        "{losses:#?}"
    );
    let entries = directory(&bytes);
    assert!(entries.contains(&(124, 0)), "{entries:?}");
    assert!(entries.contains(&(186, 0)), "{entries:?}");
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.bodies.len(), 1);
    assert_rows_eq(read.geometry.bodies[0].transform, rows);
}

#[test]
fn a_mirrored_solid_writes_a_type_124_form_1_and_reads_back_placed() {
    let rows = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 4.0],
    ];
    let (losses, bytes) = written(&cube_with(rows), IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.body-omitted").is_empty(),
        "{losses:#?}"
    );
    assert!(directory(&bytes).contains(&(124, 1)));
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.bodies.len(), 1);
    assert_rows_eq(read.geometry.bodies[0].transform, rows);
}

#[test]
fn a_sheet_body_transform_is_placed_into_its_geometry() {
    let rows = [
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 3.0],
    ];
    let original = decoded(OPEN_SHELL);
    let expected = positions(&original)
        .into_iter()
        .map(|point| transformed(rows, point))
        .collect::<Vec<_>>();
    let mut ir = original;
    ir.geometry
        .bodies
        .iter_mut()
        .find(|body| body.kind == BodyKind::Sheet)
        .expect("the fixture holds a sheet body")
        .transform = Transform::affine(rows);
    for version in [IgesVersion::V5_3, IgesVersion::V5_0] {
        let (losses, bytes) = written(&ir, version);
        assert!(
            charged(&losses, "iges/writer.body-omitted").is_empty(),
            "{losses:#?}"
        );
        assert!(
            charged(&losses, "iges/writer.face-omitted").is_empty(),
            "{losses:#?}"
        );
        let read = decoded_with(&bytes, &[]);
        assert_eq!(read.geometry.faces.len(), 1);
        assert!(read
            .geometry
            .bodies
            .iter()
            .all(|body| body.transform.is_none()));
        assert_points_contain(&boundary_samples(&read), &expected);
    }
}

#[test]
fn a_wire_body_transform_is_placed_into_its_geometry() {
    let rows = [
        [0.0, 0.0, 1.0, -1.0],
        [0.0, 1.0, 0.0, 4.0],
        [-1.0, 0.0, 0.0, 2.0],
    ];
    let mut ir = decoded(LINE);
    for body in &mut ir.geometry.bodies {
        body.transform = Transform::affine(rows);
    }
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.body-omitted").is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_points_contain(
        &positions(&read),
        &[
            transformed(rows, [1.0, 2.0, 3.0]),
            transformed(rows, [4.0, 6.0, 3.0]),
        ],
    );
}

#[test]
fn a_solid_under_a_non_uniform_scale_writes_its_scaled_geometry() {
    let rows = [
        [2.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 3.0, -1.0],
    ];
    let ir = cube_with(rows);
    let expected = positions(&unit_cube().expect("the example cube builds"))
        .into_iter()
        .map(|point| transformed(rows, point))
        .collect::<Vec<_>>();
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.body-omitted").is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    assert!(directory(&bytes).contains(&(186, 0)));
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.bodies.len(), 1);
    assert!(read.geometry.bodies[0].transform.is_none());
    let actual = positions(&read);
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    assert_points_contain(&actual, &expected);
}

#[test]
fn a_reversed_face_writes_its_support_with_exchanged_parameters() {
    let ir = decoded(OPEN_SHELL);
    let (_, forward) = {
        let (_, bytes) = written(&ir, IgesVersion::V5_0);
        let read = decoded_with(&bytes, &[]);
        oriented_normal(&read, &read.geometry.faces[0])
    };
    let mut reversed = ir;
    reversed.geometry.faces[0].sense = Sense::Reversed;
    let (losses, bytes) = written(&reversed, IgesVersion::V5_0);
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 1);
    let (_, normal) = oriented_normal(&read, &read.geometry.faces[0]);
    assert!(
        near(normal, forward.map(|value| -value)),
        "{normal:?} is not the reverse of {forward:?}"
    );
}

fn assert_faces_outward(ir: &CadIr, centre: [f64; 3]) {
    for face in &ir.geometry.faces {
        let (point, normal) = oriented_normal(ir, face);
        let outward = (0..3)
            .map(|axis| normal[axis] * (point[axis] - centre[axis]))
            .sum::<f64>();
        assert!(outward > 0.0, "{} faces inward: {normal:?}", face.id);
    }
}

fn cube_with_reversed_normal_top() -> CadIr {
    let mut ir = unit_cube().expect("the example cube builds");
    add_document_root(&mut ir);
    let top = ir.geometry.faces[1].surface.clone();
    let patch = NurbsSurface::from_checked_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            (0..2)
                .map(|y| {
                    (0..2)
                        .map(|x| Point3::new(f64::from(x), f64::from(y), 1.0))
                        .collect()
                })
                .collect(),
            None,
        ),
        true,
    )
    .expect("the patch builds");
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == top)
        .expect("the top support");
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch));
    assert_faces_outward(&ir, [0.5; 3]);
    ir
}

#[test]
fn a_solid_face_on_a_reversed_normal_b_spline_reads_back_outward() {
    let ir = cube_with_reversed_normal_top();
    for version in [IgesVersion::V5_3, IgesVersion::V5_0] {
        let (losses, bytes) = written(&ir, version);
        assert!(
            charged(&losses, "iges/writer.face-omitted").is_empty(),
            "{version:?}: {losses:#?}"
        );
        assert!(
            charged(&losses, "iges/writer.body-omitted").is_empty(),
            "{version:?}: {losses:#?}"
        );
        let read = decoded_with(&bytes, &[]);
        assert_eq!(read.geometry.faces.len(), 6, "{version:?}");
        if version == IgesVersion::V5_3 {
            assert_eq!(read.geometry.bodies.len(), 1);
            assert_eq!(read.geometry.bodies[0].kind, BodyKind::Solid);
        }
        assert_faces_outward(&read, [0.5; 3]);
    }
}

#[test]
fn a_solid_before_5_1_writes_the_trimmed_surfaces_of_its_faces() {
    let mut ir = unit_cube().expect("the example cube builds");
    add_document_root(&mut ir);
    let body = ir.geometry.bodies[0].id.to_string();
    let (losses, bytes) = written(&ir, IgesVersion::V5_0);
    let unjoined = charged(&losses, "iges/writer.solid-unjoined");
    assert_eq!(unjoined.len(), 1, "{losses:#?}");
    assert!(unjoined[0].contains(&body), "{unjoined:?}");
    assert!(
        charged(&losses, "iges/writer.body-omitted").is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    let entries = directory(&bytes);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| matches!(entry.0, 143 | 144))
            .count(),
        6,
        "{entries:?}"
    );
    assert!(!entries.contains(&(186, 0)), "{entries:?}");
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 6);
    assert_faces_outward(&read, [0.5; 3]);
}

#[test]
fn a_plane_face_without_parameter_curves_writes_computed_ones() {
    let ir = decoded(OPEN_SHELL);
    assert!(
        ir.geometry.pcurves.is_empty(),
        "the fixture states no pcurve"
    );
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    let entries = directory(&bytes);
    assert!(entries.iter().any(|entry| entry.0 == 144), "{entries:?}");
    assert!(entries.iter().any(|entry| entry.0 == 142), "{entries:?}");
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 1);
    assert!(!read.geometry.coedges.is_empty());
    assert!(read
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
}

#[test]
fn a_face_without_a_boundary_loop_writes_an_untrimmed_type_144() {
    let ir = decoded(LOOPLESS_FACE);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.faces[0].loops.stated().count(), 0);
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged(&losses, "export/output.empty").is_empty(),
        "{losses:#?}"
    );
    assert!(directory(&bytes).contains(&(144, 0)));
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 1);
    assert_eq!(read.geometry.faces[0].loops.stated().count(), 0);
}

#[test]
fn a_native_curve_without_a_directory_sequence_is_listed_with_that_cause() {
    let mut ir = CadIr::empty();
    let mut fields = serde_json::Map::new();
    fields.insert("entity_type".into(), 126.into());
    fields.insert("form".into(), 0.into());
    let record = NativeRecord::new(
        "iges:native:entity#unsequenced"
            .try_into()
            .expect("valid identity"),
        fields,
    )
    .expect("a flat record");
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("iges"))
        .set_arena_records("entities", vec![record])
        .expect("a valid arena name");
    let (losses, _) = written(&ir, IgesVersion::V5_3);
    assert_eq!(
        charged(&losses, "export/native.records-omitted"),
        [
            "the IGES write omits 1 native record(s) of `iges` arena `entities` whose record \
          states no Directory sequence that ties it to a neutral geometry record: \
          iges:native:entity#unsequenced"
        ]
    );
}

#[test]
fn a_solid_under_a_reflecting_non_uniform_map_reads_back_outward() {
    let rows = [
        [-2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let expected = positions(&unit_cube().expect("the example cube builds"))
        .into_iter()
        .map(|point| transformed(rows, point))
        .collect::<Vec<_>>();
    let (losses, bytes) = written(&cube_with(rows), IgesVersion::V5_3);
    for code in ["iges/writer.body-omitted", "iges/writer.face-omitted"] {
        assert!(charged(&losses, code).is_empty(), "{losses:#?}");
    }
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.bodies.len(), 1);
    assert_eq!(read.geometry.bodies[0].kind, BodyKind::Solid);
    assert!(read.geometry.bodies[0].transform.is_none());
    assert_eq!(read.geometry.faces.len(), 6);
    assert_points_contain(&positions(&read), &expected);
    assert_faces_outward(&read, [-1.0, 0.5, 0.5]);
}

fn hyperbola_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        104,
        2,
        "HYPERBOL",
        "00000000",
        "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
    )])
}

fn edge_curves(ir: &CadIr) -> Vec<(&SolvedCurveGeometry, [f64; 2])> {
    ir.geometry
        .edges
        .iter()
        .filter_map(|edge| {
            let curve = ir
                .geometry
                .curves
                .iter()
                .find(|curve| Some(&curve.id) == edge.carrier.curve())?;
            let [a, b] = edge.param_range().map(FiniteVector::get).or_else(|| {
                curve
                    .parameter_range
                    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
            })?;
            Some((
                curve.geometry.solved().expect("an evaluable edge carrier"),
                [a.min(b), a.max(b)],
            ))
        })
        .collect()
}

fn distance_to_curves(
    ctx: &DecodeContext<'_>,
    curves: &[(&SolvedCurveGeometry, [f64; 2])],
    point: [f64; 3],
) -> f64 {
    let distance = |geometry: &SolvedCurveGeometry, parameter: f64| {
        let at = curve_point(ctx, geometry, parameter)
            .expect("a point on the curve")
            .get();
        (at.x - point[0])
            .hypot(at.y - point[1])
            .hypot(at.z - point[2])
    };
    curves
        .iter()
        .map(|(geometry, [start, end])| {
            let step = (end - start) / 256.0;
            let nearest = (0..=256)
                .min_by(|a, b| {
                    let at =
                        |index: i32| distance(geometry, f64::from(index).mul_add(step, *start));
                    at(*a).total_cmp(&at(*b))
                })
                .expect("a sample");
            let (mut low, mut high) = (
                f64::from(nearest - 1).mul_add(step, *start).max(*start),
                f64::from(nearest + 1).mul_add(step, *start).min(*end),
            );
            for _ in 0..100 {
                let left = (high - low).mul_add(1.0 / 3.0, low);
                let right = (high - low).mul_add(2.0 / 3.0, low);
                if distance(geometry, left) <= distance(geometry, right) {
                    high = right;
                } else {
                    low = left;
                }
            }
            distance(geometry, 0.5 * (low + high))
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_conic_or_composite_under_a_shearing_map_writes_its_exact_image() {
    let rows = [
        [2.0, 0.5, 0.0, 1.0],
        [0.0, 1.0, 0.3, -2.0],
        [0.2, 0.0, 1.5, 0.5],
    ];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    for (label, fixture) in [
        ("ellipse", ELLIPSE.to_vec()),
        ("hyperbola", hyperbola_file()),
        ("parabola", PARABOLA.to_vec()),
        ("composite", COMPOSITE.to_vec()),
    ] {
        let mut ir = decoded(&fixture);
        assert!(!ir.geometry.bodies.is_empty(), "{label}");
        for body in &mut ir.geometry.bodies {
            body.transform = Transform::affine(rows);
        }
        let source = edge_curves(&ir);
        assert!(!source.is_empty(), "{label}");
        let (losses, bytes) = written(&ir, IgesVersion::V5_3);
        assert!(
            charged(&losses, "iges/writer.body-omitted").is_empty(),
            "{label}: {losses:#?}"
        );
        let read = decoded_with(&bytes, &[]);
        assert!(read
            .geometry
            .bodies
            .iter()
            .all(|body| body.transform.is_none()));
        let written_curves = edge_curves(&read);
        for (geometry, [start, end]) in source {
            for step in 0..=16 {
                let parameter = (f64::from(step) / 16.0).mul_add(end - start, start);
                let at = curve_point(&ctx, geometry, parameter)
                    .expect("a point on the source curve")
                    .get();
                let placed = transformed(rows, [at.x, at.y, at.z]);
                let distance = distance_to_curves(&ctx, &written_curves, placed);
                assert!(
                    distance <= ON_CURVE,
                    "{label}: {placed:?} lies {distance} from the written curves"
                );
            }
        }
    }
}

#[test]
fn a_forward_and_a_reversed_face_keep_the_parameter_curves_they_share() {
    let single = first_face_sheet(cube_with_pcurves(false));
    let expected = boundary_samples(&single);
    let mut ir = shared_cubes(single, None, None, &TOPOLOGY_KINDS);
    ir.geometry.faces[0].sense = Sense::Forward;
    ir.geometry.faces[1].sense = Sense::Reversed;
    let (losses, bytes) = written(&ir, IgesVersion::V5_1);
    assert!(
        charged(&losses, "iges/writer.face-omitted").is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 2);
    let samples = boundary_samples(&read);
    assert_eq!(samples.len(), 2 * expected.len());
    assert_points_contain(&samples, &expected);
    assert_points_contain(&expected, &samples);
}

#[test]
fn the_parameter_curves_of_a_solved_construction_stay_in_the_solved_chart() {
    let plain = first_face_sheet(cube_with_pcurves(false));
    let expected = boundary_samples(&plain);
    let directrix = plain
        .geometry
        .edges
        .iter()
        .find_map(|edge| edge.curve().cloned())
        .expect("an edge curve");
    let x = Vector3::new(1.0, 0.0, 0.0);
    let axis = (
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("a finite point"),
        UnitVector3::new(x).expect("a unit axis"),
    );
    let extrusion =
        ExtrusionSurfaceConstruction::try_new(directrix.clone(), Some([0.0, 10.0]), x, None, None)
            .expect("an extrusion");
    let revolution = |angles, transposed| {
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                directrix.clone(),
                axis,
                [0.0, 1.0],
                angles,
                Some([0.0, 10.0]),
                transposed,
                None,
            )
            .expect("a revolution"),
        )
    };
    for definition in [
        ProceduralSurfaceDefinition::Extrusion(extrusion),
        revolution(None, false),
        revolution(None, true),
        revolution(Some([0.0, 4.0]), false),
    ] {
        let mut ir = plain.clone();
        let construction = ProceduralSurfaceId::mint("test:model:procedural_surface#solved")
            .expect("identity grammar");
        let owner = ir.geometry.surfaces[0].id.clone();
        ir.geometry
            .add_procedural_surface(
                &owner,
                ProceduralSurface::new(construction, definition, None),
            )
            .expect("the construction defines the surface");
        let (losses, bytes) = written(&ir, IgesVersion::V5_1);
        assert!(
            charged(&losses, "iges/writer.face-omitted").is_empty(),
            "{losses:#?}"
        );
        let samples = boundary_samples(&decoded_with(&bytes, &[]));
        assert_points_contain(&samples, &expected);
        assert_points_contain(&expected, &samples);
    }
}

#[test]
fn faces_on_equal_planes_share_their_parameter_curves() {
    let doubled = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ]);
    assert!(doubled.is_some());
    for version in [IgesVersion::V5_1, IgesVersion::V5_3] {
        for transform in [None, doubled] {
            let single = first_face_sheet(cube_with_pcurves(false));
            let mut ir = shared_cubes(single, transform, transform, &TOPOLOGY_KINDS);
            let mut plane = ir.geometry.surfaces[0].clone();
            plane.id = "test:model:surface#second"
                .try_into()
                .expect("a surface id");
            ir.geometry.faces[1].surface = plane.id.clone();
            ir.geometry.surfaces.push(plane);
            ir.finalize();
            let (losses, bytes) = written(&ir, version);
            assert!(
                charged(&losses, "iges/writer.face-omitted").is_empty(),
                "{losses:#?}"
            );
            let curves = directory(&bytes)
                .into_iter()
                .filter(|(entity_type, _)| *entity_type == 126)
                .count();
            assert_eq!(curves, 4, "{version:?} {transform:?}");
            assert_eq!(decoded_with(&bytes, &[]).geometry.faces.len(), 2);
        }
    }
}

#[test]
fn a_face_that_shares_its_edges_with_a_refused_face_is_written() {
    for version in [IgesVersion::V5_1, IgesVersion::V5_3] {
        let single = first_face_sheet(cube_with_pcurves(false));
        let mut ir = shared_cubes(
            single,
            None,
            None,
            &["body", "region", "shell", "face", "loop", "coedge"],
        );
        let mut stray = ir.geometry.pcurves[0].clone();
        stray.id = "test:model:pcurve#stray".try_into().expect("a pcurve id");
        stray.geometry = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(40.0, 40.0), Point2::new(1.0, 0.0))
                .expect("a unit direction"),
        );
        stray.metadata = PcurveMetadata::general(None, FiniteVector::new([0.0, 1.0]), None);
        let vertex = ir.geometry.vertices[0].id.clone();
        let refused = ir.geometry.faces[0].id.clone();
        let loop_ = ir
            .geometry
            .loops
            .iter_mut()
            .find(|loop_| loop_.face == refused)
            .expect("a loop");
        let coedges = loop_.coedges().to_vec();
        let pole = AnchoredVertexUse {
            pcurves: vec![PcurveUse::new(stray.id.clone())],
            ..AnchoredVertexUse::new(vertex, coedges[0].clone())
        };
        loop_.boundary =
            LoopBoundary::Ring(LoopRing::new(coedges, vec![pole]).expect("a ring of coedges"));
        ir.geometry.pcurves.push(stray);
        ir.finalize();
        let (losses, bytes) = written(&ir, version);
        let charges = charged(&losses, "iges/writer.face-omitted");
        assert_eq!(charges.len(), 1, "{version:?} {losses:#?}");
        assert!(charges[0].starts_with(&format!("face {refused} ")));
        assert_eq!(decoded_with(&bytes, &[]).geometry.faces.len(), 1);
    }
}

#[test]
fn each_coordinate_of_an_edge_end_lies_within_the_tolerance_of_the_edge() {
    let written_at = |offset: [f64; 3]| {
        let mut ir = decoded(PARABOLA);
        let edge = &mut ir.geometry.edges[0];
        edge.tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.01);
        let start = edge.start().expect("a start vertex").clone();
        let vertices = &ir.geometry.vertices;
        let point = &vertices
            .iter()
            .find(|vertex| vertex.id == start)
            .expect("the start vertex")
            .point;
        let point = ir
            .geometry
            .points
            .iter_mut()
            .find(|record| record.id == *point)
            .expect("the start point");
        let at = point.position().get();
        point.set_position(
            FinitePoint3::new(Point3::new(
                at.x + offset[0],
                at.y + offset[1],
                at.z + offset[2],
            ))
            .expect("a finite point"),
        );
        let (losses, _) = written(&ir, IgesVersion::V5_3);
        charged(&losses, "iges/writer.free-geometry-omitted").is_empty()
    };
    assert!(written_at([0.0, 0.0, 0.0]));
    assert!(written_at([0.009, 0.009, 0.0]));
    assert!(!written_at([0.02, 0.0, 0.0]));
}

/// A receiver takes points within Global field 19 as one point, so one coarse
/// parameter curve must not raise it for the whole file.
#[test]
fn a_wide_face_or_fit_tolerance_leaves_the_resolution_of_the_file() {
    const WIDE: f64 = 10.0;
    for (version, solid) in [
        (IgesVersion::V5_1, false),
        (IgesVersion::V5_3, false),
        (IgesVersion::V5_3, true),
    ] {
        for on_face in [false, true] {
            for (shift, omitted) in [
                ([0.0, 0.0], false),
                ([0.005, 0.005], false),
                ([0.009, 0.009], true),
                ([0.5, 0.5], true),
            ] {
                let cube = cube_with_pcurves(false);
                let mut ir = if solid { cube } else { first_face_sheet(cube) };
                let faces = ir.geometry.faces.len();
                let pcurves = ir.geometry.pcurves.len();
                let coarse = &mut ir.geometry.pcurves[0];
                let PcurveGeometry::Line(line) = &coarse.geometry else {
                    panic!("a parameter line");
                };
                let origin = line.origin().get();
                coarse.geometry = PcurveGeometry::Line(
                    LinePcurve::try_new(
                        Point2::new(origin.u + shift[0], origin.v + shift[1]),
                        *line.direction().as_raw(),
                    )
                    .expect("a unit direction"),
                );
                let fit = (!on_face).then(|| FitTolerance::try_new(WIDE).expect("a tolerance"));
                coarse.metadata = PcurveMetadata::general(None, coarse.parameter_range(), fit);
                if on_face {
                    for face in &mut ir.geometry.faces {
                        face.tolerance = cadmpeg_ir::scalar::PositiveLength::new(WIDE);
                    }
                }
                ir.finalize();
                let case = format!("{version:?} {solid} {on_face} {shift:?}");
                let (losses, bytes) = written(&ir, version);
                assert!(
                    charged(&losses, "iges/writer.face-omitted").is_empty(),
                    "{case}: {losses:#?}"
                );
                let read = decoded_with(&bytes, &[]);
                assert_eq!(read.geometry.faces.len(), faces, "{case}");
                assert!(read.tolerances.linear.get() <= 0.01, "{case}");
                // The trimmed surface of the sheet gets a computed curve in its
                // place. A loop of a B-rep face has one curve less.
                let omitted = usize::from(omitted && solid);
                assert_eq!(read.geometry.pcurves.len(), pcurves - omitted, "{case}");
                assert_eq!(
                    charged(&losses, "iges/writer.pcurve-omitted").len(),
                    omitted,
                    "{case}: {losses:#?}"
                );
            }
        }
    }
}

#[test]
fn a_face_that_keeps_its_sense_keeps_the_curves_an_exchanged_face_shares() {
    let single = first_face_sheet(cube_with_pcurves(false));
    let mut ir = shared_cubes(single, None, None, &TOPOLOGY_KINDS);
    for face in &mut ir.geometry.faces {
        face.sense = Sense::Reversed;
    }
    // A shifted second curve keeps the second face from being exchanged.
    let kept_loops = ir.geometry.faces[1]
        .loops
        .stated()
        .cloned()
        .collect::<Vec<_>>();
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| kept_loops.contains(&coedge.owner_loop))
        .expect("a coedge of the second face");
    let mut shifted_use = coedge.pcurves[0].clone();
    let mut shifted = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == shifted_use.pcurve)
        .expect("the parameter curve")
        .clone();
    shifted.id = cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#shifted").expect("identity");
    let mut form =
        cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::new(None, shifted.parameter_range(), None);
    form.uv_offset = cadmpeg_ir::scalar::FiniteVector::new([1.0, 0.0]);
    shifted.metadata = PcurveMetadata::General { form };
    shifted_use.pcurve = shifted.id.clone();
    coedge.pcurves.push(shifted_use);
    ir.geometry.pcurves.push(shifted);

    let restated = crate::writer::exact::forward_supports(&ir);

    let geometry_of = |document: &CadIr, face: usize| {
        let loops = document.geometry.faces[face]
            .loops
            .stated()
            .cloned()
            .collect::<Vec<_>>();
        document
            .geometry
            .coedges
            .iter()
            .filter(|coedge| loops.contains(&coedge.owner_loop))
            .map(|coedge| {
                document
                    .geometry
                    .pcurves
                    .iter()
                    .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
                    .expect("the parameter curve")
                    .geometry
                    .clone()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(geometry_of(restated.as_ref(), 1), geometry_of(&ir, 1));
    assert_ne!(geometry_of(restated.as_ref(), 0), geometry_of(&ir, 0));
}
