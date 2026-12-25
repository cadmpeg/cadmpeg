// SPDX-License-Identifier: Apache-2.0
//! Tests for line pcurves that tolerant coedges use past their knots.

use super::restate_line_pcurves;
use crate::brep::carriers::StreamCarriers;
use crate::brep::{
    decode_with_carriers, decode_with_purpose, id, inspect_with_header, AsmBrep, DecodePurpose,
};
use crate::ids::IdFormat;
use crate::nurbs::toks::SubtypeTable;
use crate::sab::{Record, Token};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{PcurveGeneralForm, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};

const FORMAT: IdFormat = crate::asm_format!("f3d");

/// The pcurve every face of [`line_pcurve_uses`] shares.
const LINE_PCURVE: i64 = 1;

/// One tolerant or ordinary coedge on a plane face. Its edge runs between the
/// points of the pcurve line at `vertices`, and states `edge` as its interval.
struct LineUseFixture {
    stated: Option<[f64; 2]>,
    edge: [f64; 2],
    vertices: [f64; 2],
}

/// Decode faces that share one line pcurve. The pcurve has poles (0, 0) and
/// (1, 0) on the plane z = 0, so its point at `t` is (t, 0, 0) in native units.
/// Return the pcurve knots and the range of each coedge use, in `uses` order.
fn line_pcurve_uses(
    knots: [f64; 2],
    reversed: bool,
    uses: &[LineUseFixture],
) -> (Vec<f64>, Vec<[f64; 2]>) {
    knots_and_ranges(&decoded_line_uses(knots, reversed, uses), uses.len())
}

/// The coedge of use `ordinal`.
fn coedge_id(ordinal: usize) -> CoedgeId {
    let index = 12 + 10 * i64::try_from(ordinal).expect("test value fits");
    CoedgeId::mint(id(FORMAT, index).as_str()).expect("identity grammar")
}

/// The knots of the shared pcurve and the range of each of `uses` coedges.
fn knots_and_ranges(brep: &AsmBrep, uses: usize) -> (Vec<f64>, Vec<[f64; 2]>) {
    let [pcurve] = brep.pcurves.as_slice() else {
        panic!("the faces share one pcurve");
    };
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("an inline pcurve is a NURBS");
    };
    let ranges = (0..uses)
        .map(|ordinal| {
            let coedge = coedge_id(ordinal);
            brep.coedges
                .iter()
                .find(|candidate| candidate.id == coedge)
                .expect("coedge record decodes")
                .pcurves[0]
                .parameter_range
                .expect("the use holds a range")
                .endpoints()
        })
        .collect();
    (nurbs.knots().to_vec(), ranges)
}

fn decoded_line_uses(knots: [f64; 2], reversed: bool, uses: &[LineUseFixture]) -> AsmBrep {
    let (records, bytes) = line_use_records(knots, reversed, uses);
    decoded(&records, &bytes)
}

fn decoded(records: &[Record], bytes: &[u8]) -> AsmBrep {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture is within the service input limit");
    decode_with_purpose(
        &ctx,
        records,
        bytes,
        "BREP.line-pcurve.smbh",
        FORMAT,
        DecodePurpose::Model,
    )
    .expect("the line pcurve fixture decodes")
}

/// The record table of [`line_pcurve_uses`] and the header bytes of its stream.
fn line_use_records(
    knots: [f64; 2],
    reversed: bool,
    uses: &[LineUseFixture],
) -> (Vec<Record>, Vec<u8>) {
    let record = |index: i64, name: &str, tokens: Vec<Token>| Record {
        index: usize::try_from(index).expect("test value fits"),
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let head = || vec![Token::Ref(-1), Token::Long(-1), Token::Ref(-1)];
    let then = |tail: Vec<Token>| {
        let mut tokens = head();
        tokens.extend(tail);
        tokens
    };
    // Knots are stored in order; the poles give (t, 0) at every knot.
    let mut pcurve = then(vec![
        Token::Long(0),
        if reversed { Token::True } else { Token::False },
        Token::SubtypeOpen,
        Token::Ident("exp_par_cur".into()),
        Token::Ident("nubs".into()),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
        Token::Double(knots[0]),
        Token::Long(1),
        Token::Double(knots[1]),
        Token::Long(1),
    ]);
    pcurve.extend([knots[0], 0.0, knots[1], 0.0].map(Token::Double));
    pcurve.push(Token::SubtypeClose);
    let mut records = vec![
        record(
            0,
            "plane-surface",
            then(vec![
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
                Token::False,
                Token::False,
                Token::False,
                Token::False,
                Token::False,
            ]),
        ),
        record(LINE_PCURVE, "pcurve", pcurve),
    ];
    for (ordinal, line_use) in uses.iter().enumerate() {
        let base = 10 + 10 * i64::try_from(ordinal).expect("test value fits");
        let [face, lp, coedge, edge, start, end, start_point, end_point, curve] =
            std::array::from_fn(|offset| base + i64::try_from(offset).expect("test value fits"));
        records.push(record(
            face,
            "face",
            then(vec![
                Token::Ref(-1),
                Token::Ref(lp),
                Token::Ref(999),
                Token::Ref(-1),
                Token::Ref(0),
                Token::False,
                Token::False,
            ]),
        ));
        records.push(record(
            lp,
            "loop",
            then(vec![Token::Ref(-1), Token::Ref(coedge), Token::Ref(face)]),
        ));
        let mut fields = then(vec![
            Token::Ref(coedge),
            Token::Ref(coedge),
            Token::Ref(-1),
            Token::Ref(edge),
            Token::False,
            Token::Ref(lp),
            Token::Ref(LINE_PCURVE),
        ]);
        if let Some(stated) = line_use.stated {
            fields.extend(stated.map(Token::Double));
        }
        records.push(record(
            coedge,
            if line_use.stated.is_some() {
                "tcoedge-coedge"
            } else {
                "coedge"
            },
            fields,
        ));
        records.push(record(
            edge,
            "edge",
            then(vec![
                Token::Ref(start),
                Token::Double(line_use.edge[0]),
                Token::Ref(end),
                Token::Double(line_use.edge[1]),
                Token::Ref(coedge),
                Token::Ref(curve),
                Token::False,
            ]),
        ));
        for (vertex, point, side) in [(start, start_point, 0), (end, end_point, 1)] {
            records.push(record(
                vertex,
                "vertex",
                then(vec![Token::Ref(edge), Token::Long(side), Token::Ref(point)]),
            ));
            let at = line_use.vertices[usize::try_from(side).expect("test value fits")];
            records.push(record(
                point,
                "point",
                then(vec![Token::Position([at, 0.0, 0.0])]),
            ));
        }
        records.push(record(
            curve,
            "straight-curve",
            then(vec![
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
            ]),
        ));
    }
    let mut bytes = Vec::from(&b"ASM BinaryFile4"[..]);
    for word in [22500u32, 0, 2, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    (records, bytes)
}

fn tolerant(stated: [f64; 2], vertices: [f64; 2]) -> LineUseFixture {
    LineUseFixture {
        stated: Some(stated),
        edge: vertices,
        vertices,
    }
}

#[test]
fn a_line_pcurve_reaches_the_vertices_past_its_knots() {
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[tolerant([2.0, 3.0], [2.0, 3.0])]);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0]]);
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], true, &[tolerant([2.0, 3.0], [-3.0, -2.0])]);
    assert_eq!(knots, [-3.0, -3.0, 1.0, 1.0]);
    assert_eq!(ranges, [[-3.0, -2.0]]);
}

#[test]
fn a_line_pcurve_stays_when_its_held_interval_meets_the_vertices() {
    // The vertices are at the poles; the stated interval is elsewhere.
    let fixture = LineUseFixture {
        stated: Some([2.0, 3.0]),
        edge: [2.0, 3.0],
        vertices: [0.0, 1.0],
    };
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[fixture]);
    assert_eq!(knots, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(ranges, [[0.0, 1.0]]);
    // The stated sign leaves the span and the negated one lies inside it.
    let fixture = LineUseFixture {
        stated: Some([2.0, 3.0]),
        edge: [2.0, 3.0],
        vertices: [-3.0, -2.0],
    };
    let (knots, ranges) = line_pcurve_uses([-3.0, -2.0], false, &[fixture]);
    assert_eq!(knots, [-3.0, -3.0, -2.0, -2.0]);
    // The negated edge interval, in the order of the edge ends.
    assert_eq!(ranges, [[-2.0, -3.0]]);
}

#[test]
fn a_symmetric_interval_takes_its_direction_from_the_vertices() {
    for vertices in [[-3.0, 3.0], [3.0, -3.0]] {
        let fixture = LineUseFixture {
            stated: Some([-3.0, 3.0]),
            edge: [-3.0, 3.0],
            vertices,
        };
        let (knots, ranges) = line_pcurve_uses([0.0, 1.0], true, &[fixture]);
        assert_eq!(knots, [-3.0, -3.0, 3.0, 3.0]);
        assert_eq!(ranges, [vertices]);
    }
}

#[test]
fn a_line_pcurve_of_a_reversed_coedge_runs_from_the_end_of_the_edge() {
    let (mut records, bytes) =
        line_use_records([0.0, 1.0], true, &[tolerant([-3.0, -2.0], [2.0, 3.0])]);
    let coedge = records
        .iter_mut()
        .find(|record| record.name == "tcoedge-coedge")
        .expect("the fixture has one coedge");
    let mut tokens = coedge.tokens.to_vec();
    tokens[7] = Token::True;
    coedge.tokens = tokens.into();
    let (knots, ranges) = knots_and_ranges(&decoded(&records, &bytes), 1);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[3.0, 2.0]]);
}

#[test]
fn a_shared_line_pcurve_spans_every_use_in_both_walk_orders() {
    let outside = || tolerant([2.0, 3.0], [2.0, 3.0]);
    let ordinary = || LineUseFixture {
        stated: None,
        edge: [0.0, 1.0],
        vertices: [0.0, 1.0],
    };
    let below = || tolerant([-2.0, -1.0], [-2.0, -1.0]);

    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[outside(), ordinary()]);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0], [0.0, 1.0]]);
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[ordinary(), outside()]);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[0.0, 1.0], [2.0, 3.0]]);

    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[outside(), below()]);
    assert_eq!(knots, [-2.0, -2.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0], [-2.0, -1.0]]);
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[below(), outside()]);
    assert_eq!(knots, [-2.0, -2.0, 3.0, 3.0]);
    assert_eq!(ranges, [[-2.0, -1.0], [2.0, 3.0]]);
}

#[test]
fn a_line_pcurve_stays_when_neither_interval_meets_the_vertices() {
    let fixture = LineUseFixture {
        stated: Some([2.0, 3.0]),
        edge: [2.0, 3.0],
        vertices: [5.0, 6.0],
    };
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[fixture]);
    assert_eq!(knots, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(ranges, [[0.0, 1.0]]);
}

#[test]
fn a_line_pcurve_stays_when_both_orders_meet_the_vertices() {
    // Both ends of the edge are at one point, and the stated interval is
    // shorter than the allowance, so no vertex gives its direction.
    let fixture = LineUseFixture {
        stated: Some([2.0, 2.0005]),
        edge: [2.0, 2.0005],
        vertices: [2.0, 2.0],
    };
    let (knots, ranges) = line_pcurve_uses([0.0, 1.0], false, &[fixture]);
    assert_eq!(knots, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(ranges, [[0.0, 1.0]]);
}

#[test]
fn a_shared_line_pcurve_keeps_its_span_for_a_use_without_a_range() {
    let moved = || LineUseFixture {
        stated: None,
        edge: [2.0, 3.0],
        vertices: [2.0, 3.0],
    };
    let ordinary = || LineUseFixture {
        stated: None,
        edge: [0.0, 1.0],
        vertices: [0.0, 1.0],
    };
    let stated = [(coedge_id(0), [2.0, 3.0])];
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test decode context");

    let mut brep = decoded_line_uses([0.0, 1.0], false, &[moved(), ordinary()]);
    let whole = brep
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id == coedge_id(1))
        .expect("coedge record decodes");
    whole.pcurves[0].parameter_range = None;
    let before = brep.pcurves.clone();
    restate_line_pcurves(&ctx, &mut brep, &stated, None).expect("the pass runs");
    assert_eq!(brep.pcurves, before);

    // With a range on the other use, the same interval applies.
    let mut brep = decoded_line_uses([0.0, 1.0], false, &[moved(), ordinary()]);
    restate_line_pcurves(&ctx, &mut brep, &stated, None).expect("the pass runs");
    let (knots, ranges) = knots_and_ranges(&brep, 2);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0], [0.0, 1.0]]);
}

/// A plain coedge whose edge and vertices lie at 2 and 3 on the line, past the
/// knots. The decode holds the whole domain for it.
fn moved_use() -> LineUseFixture {
    LineUseFixture {
        stated: None,
        edge: [2.0, 3.0],
        vertices: [2.0, 3.0],
    }
}

fn with_context<T>(work: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("test decode context");
    work(&ctx)
}

#[test]
fn an_inspection_decode_restates_the_line_pcurve() {
    let (records, bytes) = line_use_records([0.0, 1.0], false, &[tolerant([2.0, 3.0], [2.0, 3.0])]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture is within the service input limit");
    let brep = ctx
        .scratch(bytes.len(), |scratch| {
            inspect_with_header(scratch, &records, None, "stream", FORMAT)
        })
        .expect("the inspection decodes")
        .expect("the inspection is within its limits");
    let (knots, ranges) = knots_and_ranges(&brep, 1);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0]]);
}

#[test]
fn a_stored_state_decode_restates_the_line_pcurve() {
    let (records, bytes) = line_use_records([0.0, 1.0], false, &[tolerant([2.0, 3.0], [2.0, 3.0])]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture is within the service input limit");
    let table = SubtypeTable::from_records(&records);
    let carriers = StreamCarriers::new(&table);
    let brep = decode_with_carriers(&ctx, &records, &bytes, None, &carriers, "stream", FORMAT)
        .expect("the state decodes");
    let (knots, ranges) = knots_and_ranges(&brep, 1);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0]]);
}

#[test]
fn a_held_interval_within_the_fit_tolerances_stays() {
    // The vertices are 1.5 mm from the images of the held interval [0, 1].
    let near = || LineUseFixture {
        stated: None,
        edge: [0.15, 1.15],
        vertices: [0.15, 1.15],
    };
    let stated = [(coedge_id(0), [0.15, 1.15])];
    // A fit of 1 mm gives the held interval an allowance of 2 mm: the binding
    // allowance of 1 mm and the fit on top of it. A fit of 0.1 mm does not.
    for (fit, knots, range) in [
        (1.0, [0.0, 0.0, 1.0, 1.0], [0.0, 1.0]),
        (0.1, [0.0, 0.0, 1.15, 1.15], [0.15, 1.15]),
    ] {
        let mut brep = decoded_line_uses([0.0, 1.0], false, &[near()]);
        brep.pcurves[0].metadata = PcurveMetadata::General {
            form: PcurveGeneralForm::new(
                Some(false),
                None,
                Some(FitTolerance::try_new(fit).expect("a fit tolerance")),
            ),
        };
        with_context(|ctx| restate_line_pcurves(ctx, &mut brep, &stated, None))
            .expect("the pass runs");
        let (restated_knots, ranges) = knots_and_ranges(&brep, 1);
        assert_eq!(restated_knots, knots);
        assert_eq!(ranges, [range]);
    }
}

#[test]
fn a_surface_with_a_procedural_construction_keeps_its_line_pcurve() {
    let mut brep = decoded_line_uses([0.0, 1.0], false, &[moved_use()]);
    let cache = brep.surfaces[0].geometry.solved().cloned();
    brep.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: ProceduralSurfaceId::mint("generated:test:procedural-surface#0")
            .expect("identity grammar"),
        cache,
    };
    let stated = [(coedge_id(0), [2.0, 3.0])];
    with_context(|ctx| restate_line_pcurves(ctx, &mut brep, &stated, None)).expect("the pass runs");
    let (knots, ranges) = knots_and_ranges(&brep, 1);
    assert_eq!(knots, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(ranges, [[0.0, 1.0]]);
}

#[test]
fn a_line_pcurve_on_a_periodic_surface_is_restated() {
    // On a cylinder the pcurve parameter u = 10 t is an angle in radians.
    let mut brep = decoded_line_uses([0.0, 1.0], false, &[moved_use()]);
    brep.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .expect("a cylinder"),
    ));
    let surface = brep.surfaces[0].geometry.clone();
    with_context(|ctx| {
        for point in &mut brep.points {
            // The plane points lie at x = 10 t.
            let angle = point.position().get().x;
            let position = cadmpeg_ir::eval::decode::surface_point(ctx, &surface, angle, 0.0)
                .expect("the cylinder has a point at every angle");
            point.set_position(position);
        }
        restate_line_pcurves(ctx, &mut brep, &[(coedge_id(0), [2.0, 3.0])], None)
    })
    .expect("the pass runs");
    let (knots, ranges) = knots_and_ranges(&brep, 1);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0]]);
}

#[test]
fn a_line_pcurve_over_a_longer_span_takes_the_stated_interval() {
    // The stated interval lies inside the knots and the edge states [0, 1],
    // which the walk selects and which misses the vertices.
    let fixture = LineUseFixture {
        stated: Some([2.0, 3.0]),
        edge: [0.0, 1.0],
        vertices: [2.0, 3.0],
    };
    let (knots, ranges) = line_pcurve_uses([0.0, 3.0], false, &[fixture]);
    assert_eq!(knots, [0.0, 0.0, 3.0, 3.0]);
    assert_eq!(ranges, [[2.0, 3.0]]);
}
