// SPDX-License-Identifier: Apache-2.0
//! Solved subset curves that state no interval, as a STEP `TRIMMED_CURVE` of
//! a line or a circle decodes, written on their subset parameter.

use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralCurve,
    SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::{CadIr, Codec, SourceGeometryRole, SourceObjectAssociation};

use crate::{IgesCodec, IgesVersion};

/// The largest distance between a written trim end and the source point it
/// stands for, in model units.
const END_TOLERANCE: f64 = 1.0e-9;

fn curve_id(key: &str) -> CurveId {
    CurveId::try_from(format!("test:model:curve#{key}")).expect("identity grammar")
}

fn support() -> SourceObjectAssociation {
    SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("step"),
        geometry_role: Some(SourceGeometryRole::Support),
        object_id: cadmpeg_core::nonblank_literal!("support"),
        instance_path: Vec::new(),
    }
}

/// Adds the support curve `key.source` with `source`, and the curve `key`,
/// its subset over `range` with `sense`, carried by the subset's local cache
/// with no interval, as the STEP reader states a trimmed curve. With
/// `support_role`, the subset is a support record too, written only through
/// a composite that uses it.
fn add_subset(
    ir: &mut CadIr,
    key: &str,
    source: SolvedCurveGeometry,
    range: [f64; 2],
    sense: bool,
    support_role: bool,
) -> CurveId {
    let source_id = curve_id(&format!("{key}.source"));
    let subset = SubsetCurveConstruction::try_new(source_id.clone(), range, sense, None)
        .expect("a subset of the source");
    let cache = subset.local_cache(&source).expect("a local cache");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: source_id,
        geometry: CurveGeometry::Solved(source),
        source_object: Some(support()),
    });
    let id = curve_id(key);
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id.clone(),
        geometry: CurveGeometry::Solved(cache),
        source_object: support_role.then(support),
    });
    let construction = ProceduralCurveId::try_from(format!("test:model:construction#{key}"))
        .expect("identity grammar");
    ir.geometry
        .add_procedural_curve(
            &id,
            ProceduralCurve::new(construction, ProceduralCurveDefinition::Subset(subset)),
        )
        .expect("the construction defines the curve");
    id
}

fn line(origin: Point3, direction: Vector3) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Line(LineCurve::try_new(origin, direction).expect("a line"))
}

fn written(ir: &CadIr) -> (CadIr, Vec<String>) {
    let plan = IgesCodec
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                IgesVersion::V5_3.descriptor().id.as_str(),
            )),
        )
        .expect("the writer plans the document");
    let losses = plan
        .report()
        .losses
        .iter()
        .map(|loss| format!("{}: {}", loss.code, loss.message))
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("the writer writes");
    let decoded = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written file decodes");
    (decoded.ir().clone(), losses)
}

/// The ends of each curve of `ir` over its stated interval.
fn trims(ir: &CadIr) -> Vec<[Point3; 2]> {
    crate::test_support::with_service_context(&[], |ctx| {
        ir.geometry
            .curves
            .iter()
            .filter_map(|curve| {
                let [start, end] = curve.parameter_range?.endpoints();
                let at = |parameter| {
                    cadmpeg_ir::eval::decode::curve_point(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                        &curve.geometry,
                        parameter,
                    )
                    .ok()
                    .map(cadmpeg_ir::units::FinitePoint3::get)
                };
                Some([at(start)?, at(end)?])
            })
            .collect()
    })
}

fn assert_trim(trims: &[[Point3; 2]], from: Point3, to: Point3) {
    assert!(
        trims.iter().any(|[start, end]| {
            Point3::distance(*start, from) <= END_TOLERANCE
                && Point3::distance(*end, to) <= END_TOLERANCE
        }),
        "no written curve runs from {from:?} to {to:?}: {trims:?}"
    );
}

#[test]
fn a_face_edge_on_an_arc_keeps_its_arc() {
    for arc in cadmpeg_test_support::arcs::Arc::all() {
        let (decoded, losses) = written(&arc.segment());
        assert_eq!(decoded.geometry.faces.len(), 1, "{arc:?}: {losses:?}");
        cadmpeg_measure::test_support::round_trip::measures_agree(
            &format!("{arc:?}"),
            &arc.ranged().segment(),
            &decoded,
        )
        .expect("the written face lies between the arc and its chord");
    }
}

/// The writer restates a trimmed curve that has no solved form on the curve it
/// trims, with the edge on it.
#[test]
fn a_face_edge_on_an_arc_with_no_solved_form_keeps_its_arc() {
    use cadmpeg_test_support::arcs::{without_solved_forms, Arc, ArcCurve};

    for arc in Arc::all().filter(|arc| arc.curve == ArcCurve::Trimmed) {
        let (decoded, losses) = written(&without_solved_forms(arc.segment()));
        assert_eq!(decoded.geometry.faces.len(), 1, "{arc:?}: {losses:?}");
        cadmpeg_measure::test_support::round_trip::measures_agree(
            &format!("{arc:?}"),
            &arc.ranged().segment(),
            &decoded,
        )
        .expect("the written face lies between the arc and its chord");
    }
}

/// A sketch outline as a free composite of two trimmed lines: each piece is
/// written over its own trims, end to end.
#[test]
fn a_composite_of_trimmed_lines_keeps_its_trims() {
    let mut ir = CadIr::empty();
    let along = add_subset(
        &mut ir,
        "along",
        line(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        [2.0, 5.0],
        true,
        true,
    );
    let up = add_subset(
        &mut ir,
        "up",
        line(Point3::new(5.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        [0.0, 3.0],
        true,
        true,
    );
    let segments = [along, up]
        .into_iter()
        .map(|curve| CompositeCurveSegment {
            curve,
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        })
        .collect::<Vec<_>>()
        .try_into()
        .expect("two segments");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id("outline"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments,
            self_intersect: None,
        }),
        source_object: None,
    });
    ir.finalize();
    let (decoded, losses) = written(&ir);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.contains("requires a finite curve parameter range")),
        "{losses:#?}"
    );
    let trims = trims(&decoded);
    assert_trim(
        &trims,
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(5.0, 0.0, 0.0),
    );
    assert_trim(
        &trims,
        Point3::new(5.0, 0.0, 0.0),
        Point3::new(5.0, 3.0, 0.0),
    );
}

/// A free trimmed line run against its source, and free trimmed quarter
/// circles run along and against theirs, each written over its trims.
#[test]
fn free_trimmed_lines_and_arcs_keep_their_trims() {
    let mut ir = CadIr::empty();
    add_subset(
        &mut ir,
        "back",
        line(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        [1.0, 4.0],
        false,
        false,
    );
    add_subset(
        &mut ir,
        "arc",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("a circle"),
        ),
        [0.0, PI / 2.0],
        true,
        false,
    );
    add_subset(
        &mut ir,
        "back_arc",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
            )
            .expect("a circle"),
        ),
        [0.0, PI / 2.0],
        false,
        false,
    );
    ir.finalize();
    let (decoded, _) = written(&ir);
    let trims = trims(&decoded);
    assert_trim(
        &trims,
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
    );
    assert_trim(
        &trims,
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    );
    assert_trim(
        &trims,
        Point3::new(0.0, 3.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
    );
}
