// SPDX-License-Identifier: Apache-2.0
//! Codec-wide inspect and decode contracts over the committed Alibre specimens.
//!
//! The expected volumes and boxes follow from the design values below, which
//! are lengths in millimetres.

use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_test_support::decode::primary_dialect;
use cadmpeg_test_support::losses::loss_kinds;
use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_core::dialect::Admission;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions, DecodeResult};
use cadmpeg_ir::report::Severity;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{BoxValue, Quantity};
use cadmpeg_measure::SurfaceKind;

use crate::loss::AlibreLossCode;
use crate::AlibreCodec;

mod dimension_annotations;
mod history;
mod kernel_dialect;
mod radius_law;
mod robustness;
mod selections;
mod sketch_constraints;
mod step_twins;
mod stored_shape;

pub(crate) mod assembly;
mod corpus;
mod drawing;
mod freedom;
mod mate_operands;
mod mates;
mod nested_members;
mod synthetic;

const MEASURE_RELATIVE_FLOOR: f64 = 1.0e-9;

const BOX_HALF_X: f64 = 10.0;
const BOX_HALF_Y: f64 = 15.0;
const BOX_HEIGHT: f64 = 10.0;
const CYLINDER_RADIUS: f64 = 10.0;
const CYLINDER_HEIGHT: f64 = 15.0;
const FILLET_RADIUS: f64 = 2.0;
const HOLE_RADIUS: f64 = 3.0;
const CONE_INNER_RADIUS: f64 = 5.0;
const CONE_OUTER_RADIUS: f64 = 15.0;
const CONE_HEIGHT: f64 = 10.0;
const VARIABLE_FILLET_VOLUME: f64 = 5990.82;
const VARIABLE_FILLET_VOLUME_TOLERANCE: f64 = 0.02;
const LOFT_HALF_WIDTH: f64 = 10.0;
const LOFT_HEIGHT: f64 = 20.0;
const LOFT_TWIN_VOLUME: f64 = 5834.039;
const LOFT_RELATIVE_TOLERANCE: f64 = 1.0e-3;

const BOX: &[u8] = include_bytes!("../../../corpus/alibre/box.AD_PRT");
const BOX_HOLE: &[u8] = include_bytes!("../../../corpus/alibre/box_hole.AD_PRT");
const CONE: &[u8] = include_bytes!("../../../corpus/alibre/cone.AD_PRT");
const CYLINDER: &[u8] = include_bytes!("../../../corpus/alibre/cylinder.AD_PRT");
const CYLINDER_FILLET: &[u8] = include_bytes!("../../../corpus/alibre/cylinder_fillet.AD_PRT");
const P04D: &[u8] = include_bytes!("../../../corpus/alibre/P04d.AD_PRT");
const P04E: &[u8] = include_bytes!("../../../corpus/alibre/P04e.AD_PRT");
const LOFT: &[u8] = include_bytes!("../../../corpus/alibre/loft.AD_PRT");
const P10A: &[u8] = include_bytes!("../../../corpus/alibre/P10a.AD_PRT");
const P10B: &[u8] = include_bytes!("../../../corpus/alibre/P10b.AD_PRT");
const SMP_BOX: &[u8] = include_bytes!("../../../corpus/alibre/smp_box.AD_SMP");
const T01A: &[u8] = include_bytes!("../../../corpus/alibre/T01a.AD_PRT");
const T02A: &[u8] = include_bytes!("../../../corpus/alibre/T02a.AD_PRT");
const T03A: &[u8] = include_bytes!("../../../corpus/alibre/T03a.AD_PRT");
const T03B: &[u8] = include_bytes!("../../../corpus/alibre/T03b.AD_PRT");
const T04A: &[u8] = include_bytes!("../../../corpus/alibre/T04a.AD_PRT");
const T04B: &[u8] = include_bytes!("../../../corpus/alibre/T04b.AD_PRT");
const T05A: &[u8] = include_bytes!("../../../corpus/alibre/T05a.AD_PRT");
const T05B: &[u8] = include_bytes!("../../../corpus/alibre/T05b.AD_PRT");
const T05C: &[u8] = include_bytes!("../../../corpus/alibre/T05c.AD_PRT");
const LOFT_TWIN: &[u8] = include_bytes!("../../../corpus/alibre/loft.stp");

pub(crate) fn specimens() -> [(&'static str, &'static [u8]); 23] {
    [
        ("box", BOX),
        (
            "varfillet_forward",
            include_bytes!("../../../corpus/alibre/varfillet_forward.AD_PRT"),
        ),
        (
            "varfillet_reversed",
            include_bytes!("../../../corpus/alibre/varfillet_reversed.AD_PRT"),
        ),
        (
            "varfillet_revolve",
            include_bytes!("../../../corpus/alibre/varfillet_revolve.AD_PRT"),
        ),
        ("box_hole", BOX_HOLE),
        ("cone", CONE),
        ("cylinder", CYLINDER),
        ("cylinder_fillet", CYLINDER_FILLET),
        ("loft", LOFT),
        ("P04d", P04D),
        ("P04e", P04E),
        ("P10a", P10A),
        ("P10b", P10B),
        ("smp_box", SMP_BOX),
        ("T01a", T01A),
        ("T02a", T02A),
        ("T03a", T03A),
        ("T03b", T03B),
        ("T04a", T04A),
        ("T04b", T04B),
        ("T05a", T05A),
        ("T05b", T05B),
        ("T05c", T05C),
    ]
}

fn decode(bytes: &[u8]) -> DecodeResult {
    AlibreCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn measured_body(ir: &cadmpeg_ir::CadIr) -> BodyMeasures {
    let report = measured("one body", ir).unwrap();
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    body.clone()
}

fn assert_volume(body: &BodyMeasures, expected_mm3: f64) {
    let measured = body
        .volume()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("volume is measured");
    let (value, error) = (measured.value().value.get(), measured.numeric_error().get());
    let allowed = error + MEASURE_RELATIVE_FLOOR * expected_mm3.abs();
    assert!(
        (value - expected_mm3).abs() <= allowed,
        "volume: measured {value}, expected {expected_mm3}, allowed {allowed}"
    );
}

fn assert_box(body: &BodyMeasures, min: [f64; 3], max: [f64; 3]) {
    let measured: &BoxValue = body
        .bbox()
        .measured()
        .expect("bounding box is measured")
        .value();
    let allowed = MEASURE_RELATIVE_FLOOR * 10.0;
    for (corner, expected) in [(&measured.min, min), (&measured.max, max)] {
        for (actual, expected) in [corner.x, corner.y, corner.z].into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() <= allowed,
                "box coordinate {actual}, expected {expected}"
            );
        }
    }
}

fn face_total(body: &BodyMeasures) -> usize {
    body.surface_kinds().values().sum()
}

fn kind_count(body: &BodyMeasures, kind: SurfaceKind) -> usize {
    body.surface_kinds().get(&kind).copied().unwrap_or(0)
}

#[test]
fn inspect_lists_the_streams_and_both_dialect_layers() {
    let summary = AlibreCodec
        .inspect(&mut Cursor::new(BOX), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.format(), "alibre");
    assert_eq!(summary.container_kind.as_str(), "cfb");
    let dialects = summary.dialects().unwrap();
    assert_eq!(
        dialects.primary().dialect().as_str(),
        "alibre:cfb-acis-binary"
    );
    assert_eq!(dialects.primary().admission(), &Admission::Admitted);
    let sab = summary
        .entries
        .iter()
        .find(|entry| entry.name == "SAB_DATA")
        .unwrap();
    assert_eq!(sab.role.as_str(), "acis-binary");
    assert_eq!(sab.attributes["acis_save_format_version"], "3300");
    assert_eq!(sab.attributes["header_scale"], "10");
    let names: Vec<_> = summary
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    for stream in ["STEP_DATA", "PROP_DATA", "VERSION"] {
        assert!(names.contains(&stream), "{names:?}");
    }
}

#[test]
fn detection_claims_a_part_and_no_other_compound_file() {
    let detect = |bytes: &[u8]| {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
        let confidence = AlibreCodec.detect(&ctx, root).unwrap();
        ctx.finish_session().unwrap();
        confidence
    };
    assert_eq!(detect(BOX), Confidence::High);
    assert_eq!(
        detect(&cadmpeg_test_support::compound::compound_fixture()),
        Confidence::No
    );
    assert_eq!(detect(LOFT_TWIN), Confidence::No);
}

#[test]
fn every_specimen_decodes_to_a_checked_solid() {
    for (name, bytes) in specimens() {
        let result = decode(bytes);
        assert!(result.report().geometry_transferred(), "{name}");
        assert_eq!(primary_dialect(&result), "alibre:cfb-acis-binary", "{name}");
        let report = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.severity >= Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{name}: {errors:?}");
        assert_eq!(result.ir().geometry.bodies.len(), 1, "{name}");
        let kinds = loss_kinds(&result);
        assert!(!kinds.contains(&AlibreLossCode::SourceDialectUnverified.kind()));
        assert!(
            !kinds.contains(&AlibreLossCode::SourceStreamsUndecoded.kind()),
            "{name}"
        );
        // Every specimen is at save format 33.0, which stores the extended
        // entity base with the constants -1 and 0 (`alibre.md` §2.4): the
        // decoder drops no information.
        assert!(
            !kinds.contains(&AlibreLossCode::SourceRecordExtensionsUnprojected.kind()),
            "{name}"
        );
    }
}

#[test]
fn a_box_measures_its_extrusion() {
    let body = measured_body(decode(BOX).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 6);
    assert_volume(&body, 2.0 * BOX_HALF_X * 2.0 * BOX_HALF_Y * BOX_HEIGHT);
    assert_box(
        &body,
        [-BOX_HALF_X, -BOX_HALF_Y, 0.0],
        [BOX_HALF_X, BOX_HALF_Y, BOX_HEIGHT],
    );
}

#[test]
fn a_sheet_metal_part_measures_its_extrusion() {
    let body = measured_body(decode(SMP_BOX).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 6);
    assert_volume(&body, 20.0 * 30.0 * 1.5);
}

#[test]
fn cutting_extrusions_remove_a_full_solid() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::BodyForm;
    let boss = PI * 3.0 * 3.0 * 5.0;
    let corner = (1.0 - PI / 4.0) * 2.0 * 2.0;
    for (bytes, cut_width, corner_height) in [(T04A, 4.0, 6.0), (T04B, 3.0, 10.0)] {
        let result = decode(bytes);
        let expected = 20.0 * 30.0 * 10.0 + boss - cut_width * 30.0 * 4.0 - corner * corner_height;
        assert_volume(&measured_body(result.ir()), expected);
        let mut extrusions = 0;
        for feature in &result.ir().design.features {
            if let FeatureOperation::Extrude(extrude) = &feature.definition.operation {
                assert_eq!(extrude.output.body, Some(BodyForm::Solid));
                extrusions += 1;
            }
        }
        assert_eq!(extrusions, 3);
    }
}

#[test]
fn a_through_hole_removes_its_cylinder() {
    let body = measured_body(decode(BOX_HOLE).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 6);
    assert_eq!(kind_count(&body, SurfaceKind::Cylinder), 1);
    let block = (2.0 * BOX_HALF_X) * (2.0 * BOX_HALF_Y) * BOX_HEIGHT;
    let hole = PI * HOLE_RADIUS * HOLE_RADIUS * BOX_HEIGHT;
    assert_volume(&body, block - hole);
}

#[test]
fn a_cylinder_measures_its_extrusion() {
    let body = measured_body(decode(CYLINDER).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 2);
    assert_eq!(kind_count(&body, SurfaceKind::Cylinder), 1);
    assert_volume(
        &body,
        PI * CYLINDER_RADIUS * CYLINDER_RADIUS * CYLINDER_HEIGHT,
    );
    assert_box(
        &body,
        [-CYLINDER_RADIUS, -CYLINDER_RADIUS, 0.0],
        [CYLINDER_RADIUS, CYLINDER_RADIUS, CYLINDER_HEIGHT],
    );
}

#[test]
fn a_top_edge_fillet_is_a_torus_that_removes_its_corner_ring() {
    let body = measured_body(decode(CYLINDER_FILLET).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Torus), 1);
    assert_eq!(face_total(&body), 4);
    let rf = FILLET_RADIUS;
    let section = rf * rf * (1.0 - PI / 4.0);
    let inward =
        (rf * rf * rf / 2.0 - (PI * rf * rf / 4.0) * (rf - 4.0 * rf / (3.0 * PI))) / section;
    let removed = 2.0 * PI * (CYLINDER_RADIUS - inward) * section;
    let cylinder = PI * CYLINDER_RADIUS * CYLINDER_RADIUS * CYLINDER_HEIGHT;
    assert_volume(&body, cylinder - removed);
}

#[test]
fn a_variable_radius_fillet_is_one_cone_face_that_removes_its_corner() {
    for (name, bytes) in [("P04d", P04D), ("P04e", P04E)] {
        let result = decode(bytes);
        assert_eq!(result.ir().geometry.faces.len(), 7, "{name}");
        let body = measured_body(result.ir());
        assert_eq!(kind_count(&body, SurfaceKind::Cone), 1, "{name}");
        assert_eq!(kind_count(&body, SurfaceKind::Plane), 6, "{name}");
        let volume = body
            .volume()
            .as_ref()
            .and_then(Quantity::measured)
            .expect("volume is measured")
            .value()
            .value
            .get();
        assert!(
            (volume - VARIABLE_FILLET_VOLUME).abs() <= VARIABLE_FILLET_VOLUME_TOLERANCE,
            "{name}: volume {volume}"
        );
        assert_box(
            &body,
            [-BOX_HALF_X, -BOX_HALF_Y, 0.0],
            [BOX_HALF_X, BOX_HALF_Y, BOX_HEIGHT],
        );
    }
}

#[test]
fn a_revolved_triangle_is_a_cone_frustum_ring() {
    let body = measured_body(decode(CONE).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Cone), 1);
    assert_eq!(kind_count(&body, SurfaceKind::Cylinder), 1);
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 1);
    let area = 0.5 * (CONE_OUTER_RADIUS - CONE_INNER_RADIUS) * CONE_HEIGHT;
    let centroid = (2.0 * CONE_INNER_RADIUS + CONE_OUTER_RADIUS) / 3.0;
    assert_volume(&body, 2.0 * PI * centroid * area);
    assert_box(
        &body,
        [-CONE_OUTER_RADIUS, -CONE_OUTER_RADIUS, 0.0],
        [CONE_OUTER_RADIUS, CONE_OUTER_RADIUS, CONE_HEIGHT],
    );
}

#[test]
fn a_loft_keeps_its_spline_faces_as_cached_ruled_surfaces() {
    let result = decode(LOFT);
    assert_eq!(result.ir().geometry.faces.len(), 6);
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 4);
    assert!(!loss_kinds(&result)
        .contains(&AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected.kind()));
    assert!(!loss_kinds(&result).contains(&AlibreLossCode::GeometryProceduralSurfaceUntyped.kind()));
    assert!(!result.ir().geometry.pcurves.is_empty());
    assert_eq!(
        result
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.pcurves.len() == 1)
            .count(),
        16
    );
    assert!(!loss_kinds(&result).contains(&AlibreLossCode::GeometryPcurveUndecoded.kind()));
    let nurbs = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(_))
            )
        })
        .count();
    assert_eq!(nurbs, 4);
}

#[test]
fn a_loft_ruled_surface_reproduces_its_solved_surface() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::{curve_point, surface_point};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    const SAMPLES: u32 = 24;
    let result = decode(LOFT);
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.procedural_surfaces.len(), 4);
    for procedural in &geometry.procedural_surfaces {
        let ProceduralSurfaceDefinition::Ruled { first, second, .. } = procedural.definition()
        else {
            panic!("loft construction is a ruled surface");
        };
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.geometry.procedural_construction() == Some(&procedural.id))
            .unwrap();
        let cache = surface.geometry.solved().unwrap();
        let SolvedSurfaceGeometry::Nurbs(nurbs) = cache else {
            panic!("loft cache is a NURBS surface");
        };
        let fit = procedural.cache_fit_tolerance().unwrap().get();
        let [first, second] = [first, second].map(|id| {
            &geometry
                .curves
                .iter()
                .find(|curve| &curve.id == id)
                .unwrap()
                .geometry
        });
        let u_knots = nurbs.u_knots().as_slice();
        let (low, high) = (u_knots[0], u_knots[u_knots.len() - 1]);
        for i in 0..=SAMPLES {
            let u = low + (high - low) * f64::from(i) / f64::from(SAMPLES);
            let start = curve_point(EvaluationAdmission::Standard, first, u)
                .unwrap()
                .get();
            let end = curve_point(EvaluationAdmission::Standard, second, u)
                .unwrap()
                .get();
            for j in 0..=SAMPLES {
                let v = f64::from(j) / f64::from(SAMPLES);
                let solved = surface_point(EvaluationAdmission::Standard, cache, u, v)
                    .unwrap()
                    .get();
                let off = (start.x + (end.x - start.x) * v - solved.x)
                    .hypot(start.y + (end.y - start.y) * v - solved.y)
                    .hypot(start.z + (end.z - start.z) * v - solved.z);
                assert!(off <= fit, "{off} exceeds {fit} at ({u}, {v})");
            }
        }
    }
}

#[test]
fn variable_fillet_pcurves_follow_their_edges_on_the_step_twin_face() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    const ON_EDGE_MM: f64 = 0.01;
    const EDGE_SAMPLES: u32 = 4000;

    let result = decode(include_bytes!(
        "../../../corpus/alibre/varfillet_revolve.AD_PRT"
    ));
    assert!(loss_kinds(&result)
        .contains(&AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected.kind()));
    assert!(!loss_kinds(&result).contains(&AlibreLossCode::GeometryPcurveUndecoded.kind()));
    let twin = cadmpeg_codec_step::StepCodec::default()
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../corpus/alibre/varfillet_revolve.stp"
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let blend = twin
        .ir()
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry.solved() {
            Some(solved @ SolvedSurfaceGeometry::Nurbs(_)) => Some(solved),
            _ => None,
        })
        .unwrap();
    let geometry = &result.ir().geometry;
    let mut uses = 0;
    for coedge in &geometry.coedges {
        let owner = geometry
            .loops
            .iter()
            .find(|owner| owner.id == coedge.owner_loop)
            .unwrap();
        let face = geometry
            .faces
            .iter()
            .find(|face| face.id == owner.face)
            .unwrap();
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .unwrap();
        if !matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Nurbs(_))
        ) {
            continue;
        }
        let [use_] = coedge.pcurves.as_slice() else {
            panic!("each fillet coedge has one pcurve");
        };
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == use_.pcurve)
            .unwrap();
        let edge = geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        let curve_id = edge.carrier.curve().unwrap();
        let curve = &geometry
            .curves
            .iter()
            .find(|curve| &curve.id == curve_id)
            .unwrap()
            .geometry;
        let [from, to] = edge.carrier.param_range().unwrap().get();
        let on_edge = (0..=EDGE_SAMPLES)
            .map(|i| {
                let t = (from + (to - from) * f64::from(i) / f64::from(EDGE_SAMPLES)).min(to);
                curve_point(EvaluationAdmission::Standard, curve, t)
                    .unwrap()
                    .get()
            })
            .collect::<Vec<_>>();
        let [start, end] = use_.parameter_range.unwrap().endpoints();
        for i in 0..=32 {
            let t =
                (start + (end - start) * f64::from(i) / 32.0).clamp(start.min(end), start.max(end));
            let uv = pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, t)
                .unwrap()
                .get();
            let across = uv.u.clamp(0.0, 1.0);
            let at = surface_point(EvaluationAdmission::Standard, blend, across, uv.v)
                .unwrap()
                .get();
            let off = on_edge
                .windows(2)
                .map(|ends| at.segment_distance(ends[0], ends[1]))
                .fold(f64::INFINITY, f64::min);
            assert!(off <= ON_EDGE_MM, "{off} at {t}");
        }
        uses += 1;
    }
    assert_eq!(uses, 4);
}

fn corner_points(ir: &cadmpeg_ir::CadIr) -> Vec<[f64; 3]> {
    let mut corners: Vec<[f64; 3]> = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| {
            let point = ir
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
                .expect("vertex point");
            let at = point.position();
            [at.x, at.y, at.z].map(|coordinate| (coordinate * 1.0e6).round())
        })
        .collect();
    corners.sort_by(|a, b| {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.total_cmp(b))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    corners.dedup();
    corners
}

#[test]
fn loft_pcurve_images_follow_their_edges_within_the_cache_fit() {
    use cadmpeg_ir::eval::{
        model_curve_parameter_near_point_in_index_with_tolerance, model_curve_point_by_id,
        nurbs_pcurve_uv, nurbs_surface_partials,
    };
    use cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let result = decode(LOFT);
    let ir = result.ir();
    let geometry = &ir.geometry;
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    let tolerance = ir.tolerances.linear.get();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let mut excess = f64::NEG_INFINITY;
    let mut uses = 0;
    for coedge in &geometry.coedges {
        let owner = geometry
            .loops
            .iter()
            .find(|owner| owner.id == coedge.owner_loop)
            .unwrap();
        let face = geometry
            .faces
            .iter()
            .find(|face| face.id == owner.face)
            .unwrap();
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .unwrap();
        let fit = surface
            .geometry
            .procedural_construction()
            .and_then(|construction| {
                geometry
                    .procedural_surfaces
                    .iter()
                    .find(|procedural| &procedural.id == construction)
            })
            .and_then(cadmpeg_ir::geometry::ProceduralSurface::cache_fit_tolerance)
            .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
        let bound = tolerance + fit;
        for use_ in &coedge.pcurves {
            let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
                panic!("loft pcurve support is a NURBS surface");
            };
            let pcurve = geometry
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == use_.pcurve)
                .unwrap();
            let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
                panic!("loft pcurve is a NURBS curve");
            };
            let edge = geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .unwrap();
            let curve_id = edge.carrier.curve().unwrap();
            let points = nurbs
                .control_points()
                .into_iter()
                .map(cadmpeg_ir::scalar::FinitePoint2::get)
                .collect::<Vec<_>>();
            let weights = nurbs.weights().map(|weights| {
                weights
                    .into_iter()
                    .map(cadmpeg_ir::scalar::NonZeroReal::get)
                    .collect::<Vec<_>>()
            });
            let domain =
                nurbs_pcurve_parameter_domain(nurbs.degree(), nurbs.knots(), points.len()).unwrap();
            let [start, end] = match use_.parameter_range {
                Some(range) => range.endpoints(),
                None => [domain.lower(), domain.upper()],
            };
            let mut seed = match edge.carrier.param_range() {
                Some(range) => {
                    let [lower, upper] = range.get();
                    lower.midpoint(upper)
                }
                None => 0.0,
            };
            for sample in 0..=32 {
                let parameter = start + (end - start) * f64::from(sample) / 32.0;
                let uv = nurbs_pcurve_uv(
                    &ctx,
                    nurbs.degree(),
                    nurbs.knots(),
                    &points,
                    weights.as_deref(),
                    parameter,
                )
                .unwrap()
                .get();
                let point = nurbs_surface_partials(&ctx, surface, uv.u, uv.v, None)
                    .unwrap()
                    .point
                    .get();
                let at = model_curve_parameter_near_point_in_index_with_tolerance(
                    &ctx, &index, curve_id, point, seed, bound,
                )
                .unwrap()
                .unwrap_or_else(|| {
                    panic!(
                        "pcurve witness missing: coedge={} curve={} sample={} use=[{},{}] domain=[{},{}] tolerance={} seed={}",
                        coedge.id,
                        curve_id,
                        sample,
                        start,
                        end,
                        domain.lower(),
                        domain.upper(),
                        tolerance,
                        seed
                    )
                });
                seed = at.get();
                let edge_point = model_curve_point_by_id((&ctx).into(), &index, curve_id, seed)
                    .unwrap()
                    .get();
                excess = excess.max(point.distance(edge_point) - bound);
            }
            uses += 1;
        }
    }
    assert_eq!(uses, 16);
    assert!(
        excess <= 0.0,
        "a pcurve image stands {excess} beyond its cache fit and the model tolerance"
    );
    ctx.finish_session().unwrap();
}

#[test]
fn the_loft_is_the_solid_its_step_twin_is() {
    let twin = cadmpeg_codec_step::StepCodec::default()
        .decode(&mut Cursor::new(LOFT_TWIN), &DecodeOptions::default())
        .unwrap();
    let part = decode(LOFT);
    let twin_body = measured_body(twin.ir());
    assert_box(
        &twin_body,
        [-LOFT_HALF_WIDTH, -LOFT_HALF_WIDTH, 0.0],
        [LOFT_HALF_WIDTH, LOFT_HALF_WIDTH, LOFT_HEIGHT],
    );
    let (part_corners, twin_corners) = (corner_points(part.ir()), corner_points(twin.ir()));
    assert_eq!(part_corners.len(), 8);
    assert_eq!(part_corners, twin_corners);
    assert_eq!(
        part.ir().geometry.faces.len(),
        twin.ir().geometry.faces.len()
    );
    assert_eq!(
        part.ir().geometry.edges.len(),
        twin.ir().geometry.edges.len()
    );
    let planes = |ir: &cadmpeg_ir::CadIr| {
        ir.geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry.solved(),
                    Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(_))
                )
            })
            .count()
    };
    assert_eq!(planes(part.ir()), 2);
    assert_eq!(planes(twin.ir()), 2);
}

#[test]
fn every_loft_edge_has_a_three_dimensional_carrier() {
    let result = decode(LOFT);
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.edges.len(), 12);
    assert_eq!(geometry.curves.len(), 20);
    assert!(geometry
        .edges
        .iter()
        .all(|edge| edge.carrier.curve().is_some()));
    let nurbs = geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(_))
            )
        })
        .count();
    assert_eq!(nurbs, 12);
}

#[test]
fn a_loft_exports_a_closed_step_shell_with_every_face() {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(LOFT, &arena, &policy).unwrap();
    let decoded = AlibreCodec.decode_with_context(
        &ctx,
        root,
        &cadmpeg_ir::report::strictness::Strictness::default(),
        cadmpeg_ir::codec::ContentDigest::Record,
    );
    ctx.finish_session().unwrap();
    let (ir, _, fidelity) = decoded.unwrap().into_parts();
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap();
    let mut step = Vec::new();
    plan.write_to(&mut step).unwrap();
    let reread = cadmpeg_codec_step::StepCodec::default()
        .decode(&mut Cursor::new(step), &DecodeOptions::default())
        .unwrap();
    let body = measured_body(reread.ir());
    assert_eq!(*body.faces(), 6);
    assert_eq!(kind_count(&body, SurfaceKind::Nurbs), 4);
    let [shell] = body.shells().as_slice() else {
        panic!("one shell");
    };
    assert!(*shell.closed());
    assert_box(
        &body,
        [-LOFT_HALF_WIDTH, -LOFT_HALF_WIDTH, 0.0],
        [LOFT_HALF_WIDTH, LOFT_HALF_WIDTH, LOFT_HEIGHT],
    );
}

/// Overwrites the ACIS magic of the `SAB_DATA` stream in place.
fn without_acis_magic(bytes: &[u8]) -> Vec<u8> {
    let magic = b"ACIS BinaryFile";
    let at = bytes
        .windows(magic.len())
        .position(|window| window == magic)
        .unwrap();
    let mut patched = bytes.to_vec();
    patched[at] = b'X';
    patched
}

#[test]
fn a_stream_without_the_acis_magic_is_inspected_as_unknown_and_refused() {
    let patched = without_acis_magic(BOX);
    let summary = AlibreCodec
        .inspect(&mut Cursor::new(&patched), &InspectOptions::default())
        .unwrap();
    let primary = summary.dialects().unwrap().primary();
    assert_eq!(primary.dialect().as_str(), "alibre:unknown");
    assert_eq!(primary.admission(), &Admission::Refused);
    let failure = AlibreCodec
        .decode(&mut Cursor::new(&patched), &DecodeOptions::default())
        .unwrap_err();
    assert!(
        matches!(
            failure,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::UnsupportedDialect { .. })
        ),
        "{failure:?}"
    );
}

#[test]
fn a_stream_with_a_damaged_acis_header_gives_up_the_body_and_keeps_the_design() {
    let magic = b"ACIS BinaryFile";
    let at = BOX
        .windows(magic.len())
        .position(|window| window == magic)
        .unwrap();
    let header = at + magic.len() + 16;
    let mut patched = BOX.to_vec();
    patched[header..header + 32].fill(0xff);
    let decoded = AlibreCodec
        .decode(&mut Cursor::new(&patched), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.ir().design.features.is_empty());
    assert!(decoded.ir().geometry.bodies.is_empty());
}

const FREE_SECTOR: u32 = 0xffff_ffff;

struct SabSectors {
    offsets: Vec<usize>,
    length: usize,
    first_fat_entry: usize,
    last_fat_entry: usize,
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn sab_sectors(bytes: &[u8]) -> SabSectors {
    let sector = 1_usize << u16::from_le_bytes([bytes[30], bytes[31]]);
    let sector_at = |id: u32| sector * (usize::try_from(id).unwrap() + 1);
    let fat = sector_at(u32_at(bytes, 76));
    let fat_next = |id: u32| u32_at(bytes, fat + 4 * usize::try_from(id).unwrap());
    let mut found = None;
    let mut directory = u32_at(bytes, 48);
    while directory < 0xffff_fff0 {
        for entry in 0..sector / 128 {
            let at = sector_at(directory) + entry * 128;
            let name_len = usize::from(u16::from_le_bytes([bytes[at + 64], bytes[at + 65]]));
            let name: Vec<u16> = bytes[at..at + name_len.saturating_sub(2)]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            if String::from_utf16_lossy(&name) == "SAB_DATA" {
                let length = usize::try_from(u32_at(bytes, at + 120)).unwrap();
                found = Some((u32_at(bytes, at + 116), length));
            }
        }
        directory = fat_next(directory);
    }
    let (mut id, length) = found.expect("SAB_DATA entry");
    let first_fat_entry = fat + 4 * usize::try_from(id).unwrap();
    let mut offsets = Vec::new();
    let mut last_fat_entry = 0;
    while id < 0xffff_fff0 {
        offsets.push(sector_at(id));
        last_fat_entry = fat + 4 * usize::try_from(id).unwrap();
        id = u32_at(bytes, last_fat_entry);
    }
    SabSectors {
        offsets,
        length,
        first_fat_entry,
        last_fat_entry,
    }
}

fn with_sab(bytes: &[u8], edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let sectors = sab_sectors(bytes);
    let sector = 1_usize << u16::from_le_bytes([bytes[30], bytes[31]]);
    let mut stream: Vec<u8> = sectors
        .offsets
        .iter()
        .flat_map(|&at| bytes[at..at + sector].iter().copied())
        .take(sectors.length)
        .collect();
    edit(&mut stream);
    assert_eq!(stream.len(), sectors.length);
    let mut patched = bytes.to_vec();
    for (chunk, &at) in stream.chunks(sector).zip(&sectors.offsets) {
        patched[at..at + chunk.len()].copy_from_slice(chunk);
    }
    patched
}

fn position(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
        .unwrap()
}

fn first_token_of(stream: &[u8], head: &str, token: usize) -> usize {
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_asm::sab;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(stream, &arena, &policy).unwrap();
    let kernel = crate::dialect::kernel_stream(stream).unwrap();
    let records = sab::frame_solved(&ctx, stream, kernel.records_at, &kernel.header)
        .unwrap()
        .records;
    let record = records
        .iter()
        .find(|record| record.head() == head)
        .expect("a record of the class");
    let (at, value) = sab::payload_token(stream, record, RefWidth::Four, token).unwrap();
    assert!(matches!(value, sab::Token::Long(_)), "an integer token");
    assert_eq!(stream[at], 0x04, "a four-byte integer tag");
    at
}

#[test]
fn an_extended_base_integer_other_than_the_constant_is_charged_once() {
    for (head, token, count) in [("face", 2, 1), ("body", 2, 1), ("body", 4, 1)] {
        let patched = with_sab(BOX, |stream| {
            let at = first_token_of(stream, head, token);
            stream[at + 1..at + 5].copy_from_slice(&7_i32.to_le_bytes());
        });
        let result = decode(&patched);
        let charged = loss_kinds(&result)
            .into_iter()
            .filter(|kind| *kind == AlibreLossCode::SourceRecordExtensionsUnprojected.kind())
            .count();
        assert_eq!(charged, count, "{head} token {token}");
        assert!(
            result.report().geometry_transferred(),
            "{head} token {token}"
        );
    }
}

#[test]
fn an_unterminated_stream_chain_is_charged_as_noncanonical() {
    let sectors = sab_sectors(BOX);
    let mut patched = BOX.to_vec();
    patched[sectors.last_fat_entry..sectors.last_fat_entry + 4]
        .copy_from_slice(&FREE_SECTOR.to_le_bytes());
    let result = decode(&patched);
    assert!(result.report().geometry_transferred());
    assert!(loss_kinds(&result).contains(&AlibreLossCode::ContainerNoncanonical.kind()));
    assert!(!loss_kinds(&decode(BOX)).contains(&AlibreLossCode::ContainerNoncanonical.kind()));

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    match AlibreCodec.decode(&mut Cursor::new(&patched), &options) {
        Err(cadmpeg_ir::DecodeFailure::StrictRejected { rejection }) => {
            assert_eq!(
                rejection.loss().code,
                AlibreLossCode::ContainerNoncanonical.kind()
            );
        }
        other => panic!("a pinned decode refuses the deviation: {:?}", other.err()),
    }
}

#[test]
fn a_header_scale_other_than_the_centimetre_is_charged() {
    let patched = with_sab(BOX, |stream| {
        let scale = position(stream, &[0x06, 0, 0, 0, 0, 0, 0, 0x24, 0x40]);
        stream[scale + 1..scale + 9].copy_from_slice(&1.0_f64.to_le_bytes());
    });
    assert!(loss_kinds(&decode(&patched)).contains(&AlibreLossCode::HeaderScaleUnverified.kind()));
    assert!(!loss_kinds(&decode(BOX)).contains(&AlibreLossCode::HeaderScaleUnverified.kind()));
}

#[test]
fn a_header_tolerance_that_is_not_positive_is_charged_and_left_at_its_default() {
    let patched = with_sab(BOX, |stream| {
        let scale = position(stream, &[0x06, 0, 0, 0, 0, 0, 0, 0x24, 0x40]);
        for at in [scale + 9, scale + 18] {
            stream[at + 1..at + 9].copy_from_slice(&0.0_f64.to_le_bytes());
        }
    });
    let result = decode(&patched);
    let unresolved = loss_kinds(&result)
        .into_iter()
        .filter(|kind| *kind == AlibreLossCode::HeaderToleranceUnresolved.kind())
        .count();
    assert_eq!(
        unresolved, 2,
        "one note each for the linear and angular tolerance"
    );
    assert_eq!(
        result.ir().tolerances,
        cadmpeg_ir::units::Tolerances::default()
    );
}

#[test]
fn unreadable_sab_header_product_fields_charge_metadata_loss() {
    let unresolved = AlibreLossCode::HeaderMetadataUnresolved.kind();
    assert!(!loss_kinds(&decode(BOX)).contains(&unresolved));
    let mut cursor = 31; // ACIS BinaryFile fixed words; docs/layouts/asm.toml.
    for field in 0..3 {
        let mut field_len = 0usize;
        let patched = with_sab(BOX, |stream| {
            assert_eq!(stream[cursor], 0x07, "string tag for field {field}");
            field_len = usize::from(stream[cursor + 1]);
            assert!(field_len > 0, "non-empty product field {field}");
            stream[cursor + 2] = 0xff;
        });
        let result = decode(&patched);
        assert!(result.report().geometry_transferred());
        assert!(loss_kinds(&result).contains(&unresolved), "field {field}");
        cursor += 2 + field_len;
    }
}

#[test]
fn a_stream_whose_geometry_classes_are_unknown_decodes_no_carriers() {
    let patched = with_sab(BOX, |stream| {
        for name in ["face", "plane", "point"] {
            let first_use = format!("{name}%");
            let at = position(stream, first_use.as_bytes());
            stream[at + name.len() - 1] = b'z';
        }
    });
    let result = decode(&patched);
    assert!(!result.report().geometry_transferred());
    assert!(loss_kinds(&result).contains(&AlibreLossCode::GeometryFramedWithoutCarriers.kind()));
}

struct ShellFace {
    face: String,
    surface_reference: usize,
    offset: usize,
    loops_and_coedges: Vec<String>,
    shell: String,
}

fn face_surface_reference(stream: &[u8]) -> ShellFace {
    use cadmpeg_asm::kernel_header::RefWidth;
    use cadmpeg_asm::sab;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(stream, &arena, &policy).unwrap();
    let kernel = crate::dialect::kernel_stream(stream).unwrap();
    let records = sab::frame_solved(&ctx, stream, kernel.records_at, &kernel.header)
        .unwrap()
        .records;
    let (face, surface) = records
        .iter()
        .filter(|record| record.head() == "face" && record.ref_at(5).is_some())
        .find_map(|record| record.ref_at(7).map(|surface| (record, surface)))
        .expect("a face record on a shell");
    let at: Vec<usize> = (0..)
        .map_while(|token| sab::payload_token(stream, face, RefWidth::Four, token))
        .filter(|(_, token)| *token == sab::Token::Ref(surface))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(at.len(), 1, "one reference names the surface");
    assert_eq!(stream[at[0]], 0x0c, "a reference token");
    let id = |index: i64| format!("alibre:brep:entity#{index}");
    let record = |index: i64| {
        records
            .iter()
            .find(|record| i64::try_from(record.index) == Ok(index))
            .expect("a reference names a record")
    };
    let mut loops_and_coedges = Vec::new();
    let mut next_loop = face.ref_at(4);
    while let Some(lp) = next_loop {
        loops_and_coedges.push(id(lp));
        let first = record(lp).ref_at(4).expect("a loop names a coedge");
        let mut coedge = first;
        loop {
            loops_and_coedges.push(id(coedge));
            coedge = record(coedge).ref_at(3).expect("a coedge names the next");
            if coedge == first {
                break;
            }
        }
        next_loop = record(lp).ref_at(3);
    }
    ShellFace {
        face: id(i64::try_from(face.index).expect("a record index")),
        surface_reference: at[0],
        offset: face.offset,
        loops_and_coedges,
        shell: id(face.ref_at(5).expect("a face on a shell")),
    }
}

#[test]
fn a_face_whose_surface_names_no_record_is_given_up_in_the_sab_data_stream() {
    let mut face = None;
    let patched = with_sab(BOX, |stream| {
        let found = face_surface_reference(stream);
        let at = found.surface_reference;
        stream[at + 1..at + 5].copy_from_slice(&i32::MAX.to_le_bytes());
        face = Some(found);
    });
    let face = face.unwrap();
    let face_offset = face.offset;
    let whole = decode(BOX);
    let result = decode(&patched);
    let charges: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .collect();
    assert_eq!(charges.len(), 1, "{charges:#?}");
    let charge = charges[0];
    assert_eq!(charge.severity, Severity::Error);
    assert!(
        charge.message.starts_with(&format!(
            "part face stream=\"alibre:SAB_DATA\" offset={face_offset} "
        )),
        "{}",
        charge.message
    );
    assert!(
        charge
            .message
            .contains("the face record's surface reference names no record"),
        "{}",
        charge.message
    );
    let (_, tail) = charge
        .message
        .rsplit_once("; dropped=[")
        .expect("the charge names what it drops");
    let (dropped, marked) = tail
        .split_once("]; marked=[")
        .expect("the charge names what it marks");
    let dropped: Vec<&str> = dropped.split(", ").collect();
    assert!(dropped.contains(&face.face.as_str()), "{dropped:?}");
    assert!(!face.loops_and_coedges.is_empty());
    for child in &face.loops_and_coedges {
        assert!(dropped.contains(&child.as_str()), "{child} in {dropped:?}");
    }
    let geometry = &whole.ir().geometry;
    let kept = geometry
        .faces
        .iter()
        .map(|candidate| candidate.id.as_str())
        .filter(|id| *id != face.face)
        .chain(geometry.edges.iter().map(|edge| edge.id.as_str()))
        .chain(geometry.vertices.iter().map(|vertex| vertex.id.as_str()));
    for id in kept {
        assert!(!dropped.contains(&id), "{id} in {dropped:?}");
    }
    assert_eq!(marked, format!("{}]", face.shell));
    let shell = result
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id.as_str() == face.shell)
        .expect("the face's shell is kept");
    assert_eq!(
        shell.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies.len(),
        whole.ir().geometry.bodies.len()
    );
    let edited = &result.ir().geometry;
    assert_eq!(edited.faces.len() + 1, geometry.faces.len());
    assert_eq!(edited.edges.len(), geometry.edges.len());
    assert_eq!(edited.vertices.len(), geometry.vertices.len());
    assert_eq!(
        edited
            .faces
            .iter()
            .map(|candidate| &candidate.id)
            .collect::<BTreeSet<_>>(),
        geometry
            .faces
            .iter()
            .filter(|candidate| candidate.id.as_str() != face.face)
            .map(|candidate| &candidate.id)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        edited
            .edges
            .iter()
            .map(|edge| &edge.id)
            .collect::<BTreeSet<_>>(),
        geometry
            .edges
            .iter()
            .map(|edge| &edge.id)
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        edited
            .vertices
            .iter()
            .map(|vertex| &vertex.id)
            .collect::<BTreeSet<_>>(),
        geometry
            .vertices
            .iter()
            .map(|vertex| &vertex.id)
            .collect::<BTreeSet<_>>()
    );
}

#[test]
fn a_loft_measures_the_volume_of_its_step_twin() {
    let body = measured_body(decode(LOFT).ir());
    assert_eq!(kind_count(&body, SurfaceKind::Plane), 2);
    assert_eq!(kind_count(&body, SurfaceKind::Procedural), 4);
    let measured = body
        .volume()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("volume is measured");
    let value = measured.value().value.get();
    assert!(
        (value - LOFT_TWIN_VOLUME).abs() <= LOFT_RELATIVE_TOLERANCE * LOFT_TWIN_VOLUME,
        "volume {value}"
    );
    assert_box(
        &body,
        [-LOFT_HALF_WIDTH, -LOFT_HALF_WIDTH, 0.0],
        [LOFT_HALF_WIDTH, LOFT_HALF_WIDTH, LOFT_HEIGHT],
    );
}

#[test]
fn damaged_sab_stream_preserves_step_history_and_records_given_up_part() {
    let patched = with_sab(BOX, |stream| {
        let kernel = crate::dialect::kernel_stream(stream).expect("valid ACIS header");
        for byte in &mut stream[kernel.records_at..] {
            *byte = 0xff;
        }
    });
    let result = decode(&patched);
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(
        !result.ir().design.features.is_empty(),
        "STEP_DATA history should survive a damaged SAB_DATA record stream"
    );
    let unreadable = cadmpeg_ir::unknown::part::Cause::Unreadable.kind();
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == unreadable && loss.message.contains("alibre:SAB_DATA") }),
        "expected unreadable given-up part for alibre:SAB_DATA: {:?}",
        result.report().losses
    );
    assert!(
        !loss_kinds(&result).contains(&AlibreLossCode::GeometryFramedWithoutCarriers.kind()),
        "given-up SAB_DATA should not also report framed-without-carriers"
    );
    let unknowns = result
        .ir()
        .native
        .own(cadmpeg_ir::codec::Codec::native_token(&AlibreCodec))
        .and_then(|ns| ns.arenas().get("unknowns"))
        .expect("unknowns arena");
    assert!(
        unknowns
            .iter()
            .any(|record| record.id().starts_with("alibre:source:part#")),
        "expected given-up part stub in unknowns arena"
    );
}

#[test]
fn unreadable_sab_and_step_streams_both_give_up_cleanly() {
    let patched = with_sab(BOX, |stream| {
        let kernel = crate::dialect::kernel_stream(stream).expect("valid ACIS header");
        for byte in &mut stream[kernel.records_at..] {
            *byte = 0xff;
        }
    });
    let keyword = b"\nDATA;";
    let at = patched
        .windows(keyword.len())
        .position(|window| window == keyword)
        .unwrap();
    let mut both_bad = patched;
    both_bad[at + 4] = b'X';
    let result = decode(&both_bad);
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().design.features.is_empty());
    let unreadable = cadmpeg_ir::unknown::part::Cause::Unreadable.kind();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == unreadable && loss.message.contains("alibre:SAB_DATA")));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == unreadable && loss.message.contains("alibre:STEP_DATA")));
    assert!(loss_kinds(&result).contains(&AlibreLossCode::HistoryStreamUnread.kind()));
}

#[test]
fn corrupt_sab_fat_chain_preserves_step_history() {
    let sectors = sab_sectors(BOX);
    let mut patched = BOX.to_vec();
    // Corrupt the first FAT entry of SAB_DATA so its sector chain leaves the
    // allocation table and opening the stream fails.
    patched[sectors.first_fat_entry..sectors.first_fat_entry + 4]
        .copy_from_slice(&0xffff_fff0_u32.to_le_bytes());
    let result = decode(&patched);
    assert!(!result.report().geometry_transferred());
    assert!(
        !result.ir().design.features.is_empty(),
        "STEP_DATA history should survive an unreadable SAB_DATA stream"
    );
    let unreadable = cadmpeg_ir::unknown::part::Cause::Unreadable.kind();
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unreadable && loss.message.contains("alibre:SAB_DATA")),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn readable_part_recovers_part_scope_and_propagates_session_scope() {
    use cadmpeg_core::decode::{LimitScope, ResourceLimit};

    let arena = DecodeArena::new();
    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &part_policy).unwrap();

    let recovered = crate::container::readable_part(&ctx, || {
        let _depth = ctx.enter_nested("synthetic part nesting")?;
        Ok(())
    });
    assert_eq!(recovered.unwrap(), None);
    assert!(
        ctx.resource_refusal().is_none(),
        "part-scoped refusal must not fuse the session"
    );

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &session_policy).unwrap();
    let fatal = crate::container::readable_part(&ctx, || {
        ctx.charge_entities(1, "synthetic session cap")?;
        Ok(())
    });
    assert!(matches!(
        fatal,
        Err(cadmpeg_core::CodecError::ResourceLimit(ResourceLimit {
            scope: LimitScope::Session,
            ..
        }))
    ));
}
