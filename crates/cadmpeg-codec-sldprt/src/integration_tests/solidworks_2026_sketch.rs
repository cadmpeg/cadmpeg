// SPDX-License-Identifier: Apache-2.0
//! A `SolidWorks` 2026 part: a 20 x 30 mm rectangle sketch, extruded 10 mm.
//!
//! The framed `sgSketch` of this part holds eight point records and four
//! 92-byte selector-4 line records on locus `05 00 01 00` whose endpoint
//! values index those point records by position.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation as DesignOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::loss::SldprtLossCode;
use crate::SldprtCodec;

/// The half width of the rectangle, in millimetres.
const HALF_WIDTH_MM: f64 = 10.0;
/// The half height of the rectangle, in millimetres.
const HALF_HEIGHT_MM: f64 = 15.0;
/// The tolerance on a corner coordinate, in millimetres.
const CORNER_TOLERANCE_MM: f64 = 1.0e-9;

fn decode_p01a() -> DecodeResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/sldprt/solidworks-2026_P01a.sldprt");
    let bytes =
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the SolidWorks 2026 P01a part decodes")
}

/// The endpoints of every planar line of the model, each pair in
/// lexicographic order.
fn sketch_lines(result: &DecodeResult) -> Vec<[(f64, f64); 2]> {
    let mut lines = Vec::new();
    for entity in &result.ir().design.sketch_entities {
        let EntityDefinition::Free(curve) = &entity.definition else {
            continue;
        };
        let PlanarCurve::Line { start, end } = curve else {
            continue;
        };
        let (start, end) = (start.get(), end.get());
        let mut ends = [(start.u, start.v), (end.u, end.v)];
        ends.sort_by(|a, b| a.partial_cmp(b).expect("finite coordinates"));
        lines.push(ends);
    }
    lines.sort_by(|a, b| a.partial_cmp(b).expect("finite coordinates"));
    lines
}

/// The four edges of the rectangle, each pair in lexicographic order and the
/// list in the order [`sketch_lines`] gives.
fn rectangle_edges() -> Vec<[(f64, f64); 2]> {
    let corner = |u: f64, v: f64| (u * HALF_WIDTH_MM, v * HALF_HEIGHT_MM);
    let mut edges = [
        [corner(-1.0, -1.0), corner(-1.0, 1.0)],
        [corner(-1.0, -1.0), corner(1.0, -1.0)],
        [corner(-1.0, 1.0), corner(1.0, 1.0)],
        [corner(1.0, -1.0), corner(1.0, 1.0)],
    ];
    edges.sort_by(|a, b| a.partial_cmp(b).expect("finite coordinates"));
    edges.to_vec()
}

#[test]
fn the_curve_records_of_p01a_close_the_rectangle() {
    let result = decode_p01a();
    let lines = sketch_lines(&result);
    let expected = rectangle_edges();
    assert_eq!(lines.len(), expected.len(), "the four edges: {lines:?}");
    for (line, edge) in lines.iter().zip(&expected) {
        for (end, want) in line.iter().zip(edge) {
            assert!(
                (end.0 - want.0).abs() < CORNER_TOLERANCE_MM
                    && (end.1 - want.1).abs() < CORNER_TOLERANCE_MM,
                "{end:?} is not the corner {want:?}"
            );
        }
    }
    let losses = &result.report().losses;
    for code in [
        SldprtLossCode::SketchHandleUnresolved,
        SldprtLossCode::DesignFeatureUnresolved,
    ] {
        assert!(
            losses.iter().all(|loss| loss.code != code.kind()),
            "{} is charged",
            code.kind().local_code()
        );
    }
}

#[test]
fn the_position_reading_of_p01a_states_its_assumption_once_per_line() {
    let result = decode_p01a();
    let charged = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::SketchPointRecordIndexBasisAssumed.kind())
        .count();
    assert_eq!(charged, 4, "one per line of the rectangle");
}

#[test]
fn the_extrusion_of_p01a_consumes_the_sketch_profile() {
    let result = decode_p01a();
    let design = &result.ir().design;
    let extrude = design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            DesignOperation::Extrude(extrude) => Some(extrude),
            _ => None,
        })
        .expect("one extrusion");
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("a named profile: {extrude:?}");
    };
    let [picked] = picks.as_slice() else {
        panic!("one profile: {picks:?}");
    };
    let PickTarget::Sketch(sketch) = &picked.target else {
        panic!("the profile is a sketch: {picked:?}");
    };
    let lines = design
        .sketch_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
        })
        .count();
    assert_eq!(
        lines, 4,
        "the profile lines of the sketch the extrusion names"
    );
}

#[test]
fn the_extrusion_of_p01a_joins_side_faces_and_leaves_duplicate_corners_unroled() {
    use cadmpeg_ir::design::names::{GenerationRole, Generator, TopoName};
    use cadmpeg_ir::design::ops::sketch::DefiningRole;

    let result = decode_p01a();
    let design = &result.ir().design;
    let side_generators = design
        .names
        .entries()
        .values()
        .filter_map(|row| match &row.name {
            Some(TopoName::Generated {
                role: Some(GenerationRole::Side),
                generator,
                ..
            }) => Some(generator.as_ref()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(side_generators.len(), 4);
    assert!(side_generators
        .iter()
        .all(|generator| matches!(generator, Some(Generator::SketchEntity(_)))));
    let points_with_roles = design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Point(_))
            ) && !entity.roles.is_empty()
        })
        .collect::<Vec<_>>();
    assert_eq!(points_with_roles.len(), 4);
    for point in points_with_roles {
        assert_eq!(point.roles.len(), 2);
        assert!(point
            .roles
            .iter()
            .all(|role| matches!(role.role, DefiningRole::Start | DefiningRole::End)));
    }
}

#[test]
fn sketch_arcs_cw_ccw_joins_all_planar_and_cylindrical_side_faces() {
    use cadmpeg_ir::design::names::{GenerationRole, Generator, TopoName};

    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/sldprt/Pair4/sketch_arcs_cw_ccw.SLDPRT");
    let bytes =
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let result = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("sketch_arcs_cw_ccw decodes");
    let design = &result.ir().design;
    let mut line_faces = 0usize;
    let mut arc_faces = 0usize;
    for row in design.names.entries().values() {
        let Some(TopoName::Generated {
            role: Some(GenerationRole::Side),
            generator,
            ..
        }) = &row.name
        else {
            continue;
        };
        let Some(Generator::SketchEntity(entity_id)) = generator else {
            panic!("missing side generator on sketch_arcs_cw_ccw face: {row:?}");
        };
        let entity = design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == *entity_id)
            .expect("generator references stated sketch entity");
        match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Line { .. }) => line_faces += 1,
            EntityDefinition::Free(PlanarCurve::Arc { .. }) => arc_faces += 1,
            other => panic!("unexpected generator entity kind: {other:?}"),
        }
    }
    assert_eq!(line_faces, 3);
    assert_eq!(arc_faces, 2);
}
