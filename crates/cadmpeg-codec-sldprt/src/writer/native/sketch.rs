// SPDX-License-Identifier: Apache-2.0
//! A user sketch as native objects: `moProfileFeature_c` and its `sgSketch`
//! (`docs/formats/sldprt.md` §2.3 "Sketch objects"), lying on a default
//! reference plane.
//!
//! The sketch writes its point records, then its lines and its arcs and
//! circles as curve records, its dimensions and relations, no display or
//! region objects, the settings block, a `moSketchChain_c` per profile chain,
//! and the tail with the plane. A sketch of one circle
//! about the origin also holds the origin point's projection, as native ones
//! do. Byte runs `sldprt.md` gives as lengths only are zero.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::archive::Archive;
use super::block::{block, named, Schema, Tail, TAIL};
use super::tree::{unit_component, ORIGIN_PLANE_REFERENCE};
use super::TIME_STAMP;
use crate::carchive::rules::feature::GROUP_ID_BASE;
use crate::classification::PrincipalPlane;
use crate::records::SketchRelationKind;

/// The block tail of a user feature: created in the part's version, kind `3`,
/// the block word of its class, +56 `320108` and +64 `0`.
const fn feature_tail(block_word: u32) -> Tail {
    Tail {
        block_word,
        kind: 3,
        word56: 320_108,
        created: true,
        word64: 0,
        ..TAIL
    }
}

const PROFILE_BLOCK_WORD: u32 = 103;

/// The attribute record a current sketch record opens with: `ff ff`, schema
/// `1f 00`, slot `3`, eight `ff` bytes and f32 `-1` (17 bytes).
const RECORD_ATTRIBUTE: [u8; 17] = [
    0xff, 0xff, 0x1f, 0x00, 0x03, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x80,
    0xbf,
];

/// A geometry locus at record +23: `05 00 01 00`.
const GEOMETRY_LOCUS: [u16; 2] = [5, 1];

/// The locus at record +23 of the centre, the circle and the projected
/// origin in a native sketch of one circle about the origin: `04 00 02 00`.
const CENTRE_LOCUS: [u16; 2] = [4, 2];

/// The u32 at +15 of the `moUnitComponent_c` of a top-level native sketch's
/// projection of the origin point (EV-16).
const PROJECTION_COMPONENT_WORD: u32 = 10_001;

const ORIGIN_POINT_NAME: &str = "Point1@Origin";

/// The selector at record +37 of a record whose indices are positions.
const SELECTOR: u16 = 4;

const TWO_COORDINATES: u16 = 0x1e;

/// The byte runs of native sketches and extrusions written as zero bytes,
/// whose fields `sldprt.md` does not lay out.
pub(in crate::writer) const FEATURE_ZERO_RUNS: &str = "each native sketch's 76-byte and \
     42-byte settings runs; each extrusion's display dimension (151, 261 and 132 bytes), its \
     dimension handle (42, 20 and 14 bytes), its depth parameter's placement block (84, 262 and \
     40 bytes) and its favourite handle (206, 92, 12, 40 and 50 bytes)";

pub(super) fn take_id(archive: &mut Archive, next_id: &mut u32) -> u32 {
    let id = *next_id;
    *next_id = match id.checked_add(1) {
        Some(next) => next,
        None => archive.count(usize::MAX, "object identifier"),
    };
    id
}

const PLACEHOLDER_SLOT: u16 = 0x777f;

/// The 34 bytes an `sgCircleDim` writes after its parameter: f64 `1` at +10.
const CIRCLE_DIMENSION_TAIL: [u8; 34] = {
    let mut tail = [0; 34];
    let one = 1.0_f64.to_le_bytes();
    let mut index = 0;
    while index < one.len() {
        tail[10 + index] = one[index];
        index += 1;
    }
    tail
};

/// The 34 bytes a distance dimension writes after its parameter: u16 `1`
/// three times and zero bytes.
const DISTANCE_DIMENSION_TAIL: [u8; 34] = {
    let mut tail = [0; 34];
    tail[0] = 1;
    tail[2] = 1;
    tail[4] = 1;
    tail
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::writer) enum DimensionClass {
    Circle,
    PointPoint,
    PointLine,
    LineLine,
    Horizontal,
}

impl DimensionClass {
    fn name(self) -> &'static str {
        match self {
            Self::Circle => "sgCircleDim",
            Self::PointPoint => "sgPntPntDist",
            Self::PointLine => "sgPntLineDist",
            Self::LineLine => "sgLLDist",
            Self::Horizontal => "sgPntPntHorDist",
        }
    }

    fn tail(self) -> [u8; 34] {
        match self {
            Self::Circle => CIRCLE_DIMENSION_TAIL,
            Self::PointPoint | Self::PointLine | Self::LineLine | Self::Horizontal => {
                DISTANCE_DIMENSION_TAIL
            }
        }
    }
}

/// The marker in a sketch's tail: u32 `3`.
const PROFILE_MARKER: u32 = 3;

const POINT_ORIGIN_TOLERANCE_M: f64 = 1.0e-9;

const CHAIN_LIST_ZEROS: usize = 30;

/// The six u32 every native `moSketchChain_c` of `swVersion` 14000 holds
/// after its chain index.
const CHAIN_WORDS: [u32; 6] = [6, u32::MAX, 0, 0, 5, 5];

#[derive(Debug, Clone, PartialEq)]
pub(in crate::writer) struct Sketch {
    pub(in crate::writer) name: String,
    pub(in crate::writer) feature_id: u32,
    pub(in crate::writer) plane: PrincipalPlane,
    pub(in crate::writer) points: Vec<Point>,
    pub(in crate::writer) curves: Vec<Curve>,
    pub(in crate::writer) relations: Vec<Relation>,
    pub(in crate::writer) dimensions: Vec<Dimension>,
    pub(in crate::writer) chains: Vec<Vec<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::writer) enum Operand {
    Point(usize),
    Line(usize),
    Arc(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::writer) struct Relation {
    pub(in crate::writer) code: u32,
    pub(in crate::writer) operands: Vec<Operand>,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::writer) struct Dimension {
    pub(in crate::writer) class: DimensionClass,
    pub(in crate::writer) name: String,
    pub(in crate::writer) value: f64,
    pub(in crate::writer) code: u32,
    pub(in crate::writer) operands: Vec<Operand>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::writer) struct Point {
    pub(in crate::writer) at: [f64; 2],
    /// The kind at record +17: `0` a point, `1` a line or circle locus, `2`
    /// an arc locus.
    pub(in crate::writer) kind: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::writer) enum Curve {
    Line {
        start: usize,
        end: usize,
    },
    /// A counterclockwise arc from `start` to `end` about `centre`.
    Arc {
        start: usize,
        end: usize,
        centre: usize,
    },
    Circle {
        on: usize,
        centre: usize,
    },
}

impl Curve {
    fn operand(curves: &[Self], index: usize) -> Operand {
        let rank = |line: bool| {
            curves[..index]
                .iter()
                .filter(|curve| matches!(curve, Self::Line { .. }) == line)
                .count()
        };
        match curves[index] {
            Self::Line { .. } => Operand::Line(rank(true)),
            Self::Arc { .. } | Self::Circle { .. } => Operand::Arc(rank(false)),
        }
    }

    fn ends(self) -> [usize; 2] {
        match self {
            Self::Line { start, end } | Self::Arc { start, end, .. } => [start, end],
            Self::Circle { on, .. } => [on, on],
        }
    }
}

pub(super) fn profile_feature(
    archive: &mut Archive,
    sketch: &Sketch,
    next_id: &mut u32,
    reference: u32,
) -> u32 {
    let index = archive.object("moProfileFeature_c");
    named(
        archive,
        Some(&sketch.name),
        Schema::Plain,
        sketch.feature_id,
    );
    block(archive, feature_tail(PROFILE_BLOCK_WORD));
    archive.zeros(10);
    archive.object("sgSketch");
    let about_origin = one_circle_about_origin(sketch);
    let points = if let Some(total) = sketch.points.len().checked_add(usize::from(about_origin)) {
        archive.count(total, "sketch point count")
    } else {
        archive.record_overflow("sketch point count");
        0
    };
    archive.u32(points);
    archive.u16(0);
    archive.u16(0);
    archive.u16(0);
    let curve_head = if about_origin {
        one_circle_records(archive, sketch, reference);
        (1, CENTRE_LOCUS)
    } else {
        archive.u32(1);
        for (index, point) in sketch.points.iter().enumerate() {
            point_record(archive, sketch, index, point);
        }
        (0, GEOMETRY_LOCUS)
    };
    curve_lists(archive, sketch, curve_head);
    dimension_groups(archive, sketch, next_id);
    relation_groups(archive, sketch, about_origin);
    archive.object("suObList");
    archive.u16(0);
    archive.zeros(12);
    settings(archive, 4, 1);
    archive.object("suObList");
    archive.u16(0);
    archive.zeros(CHAIN_LIST_ZEROS);
    chain_list(archive, &sketch.chains);
    sketch_end(archive, sketch.plane, PlaneUse::User(reference));
    index
}

/// The 64-byte head of a sketch record of `kind` at `locus`. The object
/// pointer at +35 is null, or, when `projection` holds the sketch's
/// plane-reference identifier, the `sgExtEnt_c` of the origin point's
/// projection.
fn record_head(
    archive: &mut Archive,
    kind: u32,
    locus: [u16; 2],
    state: u16,
    projection: Option<u32>,
) {
    archive.bytes(&RECORD_ATTRIBUTE);
    archive.u32(kind);
    archive.u16(0);
    archive.u16(locus[0]);
    archive.u16(locus[1]);
    archive.u16(1);
    archive.u16(state);
    archive.f32(-1.0);
    match projection {
        Some(reference) => origin_projection(archive, reference),
        None => archive.null(),
    }
    archive.u16(SELECTOR);
    archive.zeros(9);
    archive.f64(1.0);
    archive.zeros(8);
}

/// A point record: the head, the mask and coordinates, the count of curve
/// ends at the point, the handles of the curves that meet there (at most
/// three, then null pointers), i32 `-2`, 36 zero bytes, u32 `0`, u16 `0` and
/// the identifier of the next point record (its position plus two; the
/// sketch's u32 before the first record is that record's identifier, `1`).
/// The last point record writes the line count in place of its u32 `0`, and
/// the first line's chain identifier, or `0` when the sketch holds no line,
/// in place of the identifier.
fn point_record(archive: &mut Archive, sketch: &Sketch, index: usize, point: &Point) {
    record_head(archive, point.kind, GEOMETRY_LOCUS, 0, None);
    archive.u16(TWO_COORDINATES);
    archive.f64(point.at[0]);
    archive.f64(point.at[1]);
    let ends = sketch
        .curves
        .iter()
        .flat_map(|curve| curve.ends())
        .filter(|&end| end == index)
        .count();
    archive.u16(0);
    let ends = archive.count(ends, "point incidence count");
    archive.u16(ends);
    let meeting = sketch
        .curves
        .iter()
        .enumerate()
        .filter(|(_, curve)| curve.ends().contains(&index))
        .take(3)
        .collect::<Vec<_>>();
    for &(curve_index, _) in &meeting {
        handle(archive, Curve::operand(&sketch.curves, curve_index));
    }
    for _ in meeting.len()..3 {
        archive.null();
    }
    archive.u32(0xffff_fffe);
    archive.zeros(36);
    let last = index.checked_add(1) == Some(sketch.points.len());
    let lines = lines(sketch);
    let next_array = archive.count(if last { lines } else { 0 }, "line count");
    archive.u32(next_array);
    archive.u16(0);
    let id = match (last, lines) {
        (false, _) => index.checked_add(2),
        (true, 0) => Some(0),
        (true, _) => chain_identifier(0),
    };
    let id = if let Some(id) = id {
        archive.count(id, "point identifier")
    } else {
        archive.record_overflow("point identifier");
        0
    };
    archive.u32(id);
}

pub(in crate::writer) fn one_circle_about_origin(sketch: &Sketch) -> bool {
    matches!(
        sketch.curves.as_slice(),
        [Curve::Circle { on: 1, centre: 0 }]
    ) && sketch.points.len() == 2
        && sketch.points[0]
            .at
            .iter()
            .all(|coordinate| coordinate.abs() <= POINT_ORIGIN_TOLERANCE_M)
}

struct CircleRecord {
    kind: u32,
    locus: [u16; 2],
    projection: Option<u32>,
    at: [f64; 2],
    word: u16,
    uses: u16,
    curve: Option<Operand>,
    next_array: u32,
    next_id: u32,
}

/// The identifier before the records and the three point records of a
/// sketch of one circle about the origin, as native ones hold them
/// (sldprt.md §2.3): identifier `2`; the centre (kind `1`, locus `04 00 02
/// 00`, one curve use, no handle, next identifier `1`); the circle's point
/// (kind `0`, locus `05 00 01 00`, u16 `2`, two curve uses and the circle's
/// handle, u32 `1` and next identifier `3`); the origin point's projection
/// (kind `1`, locus `04 00 02 00`, the `sgExtEnt_c`, u16 `6`, no curve, the
/// line count `0` and identifier `0`).
fn one_circle_records(archive: &mut Archive, sketch: &Sketch, reference: u32) {
    archive.u32(2);
    let records = [
        CircleRecord {
            kind: 1,
            locus: CENTRE_LOCUS,
            projection: None,
            at: sketch.points[0].at,
            word: 0,
            uses: 1,
            curve: None,
            next_array: 0,
            next_id: 1,
        },
        CircleRecord {
            kind: 0,
            locus: GEOMETRY_LOCUS,
            projection: None,
            at: sketch.points[1].at,
            word: 2,
            uses: 2,
            curve: Some(Operand::Arc(0)),
            next_array: 1,
            next_id: 3,
        },
        CircleRecord {
            kind: 1,
            locus: CENTRE_LOCUS,
            projection: Some(reference),
            at: [0.0, 0.0],
            word: 6,
            uses: 0,
            curve: None,
            next_array: 0,
            next_id: 0,
        },
    ];
    for record in records {
        record_head(archive, record.kind, record.locus, 0, record.projection);
        archive.u16(TWO_COORDINATES);
        archive.f64(record.at[0]);
        archive.f64(record.at[1]);
        archive.u16(record.word);
        archive.u16(record.uses);
        match record.curve {
            Some(curve) => handle(archive, curve),
            None => archive.null(),
        }
        archive.null();
        archive.null();
        archive.u32(0xffff_fffe);
        archive.zeros(36);
        archive.u32(record.next_array);
        archive.u16(0);
        archive.u32(record.next_id);
    }
}

/// The origin point's projection into a sketch: an `sgExtEnt_c` naming a
/// `moSketchExtRef_w` naming a `moCompSketchEntHandle_c`, whose component
/// is a `moUnitComponent_c` with [`PROJECTION_COMPONENT_WORD`] at +15, whose
/// feature is the origin sketch with its time stamp and whose handle is the
/// origin sketch's point; then u32 `1`, u16 `0`, a null component, the
/// 54-byte block (u32 `0`, the sketch's plane-reference identifier,
/// twelve zero bytes, three i32 `-12345`, u32 `0`, the version and fourteen
/// zero bytes), a `moPointBackedUpData_c` at the origin, six zero bytes and
/// the name, as the native one-circle sketch whose block holds version
/// `14000` holds it (sldprt.md §2.3).
fn origin_projection(archive: &mut Archive, reference: u32) {
    archive.object("sgExtEnt_c");
    archive.object("moSketchExtRef_w");
    archive.object("moCompSketchEntHandle_c");
    archive.object("moUnitComponent_c");
    archive.u16(2);
    archive.u16(0);
    archive.zeros(11);
    archive.u32(PROJECTION_COMPONENT_WORD);
    archive.zeros(24);
    archive.bytes(&[0xff; 16]);
    archive.zeros(20);
    archive.u32(super::nodes::ORIGIN.id);
    archive.u32(TIME_STAMP);
    handle(archive, Operand::Point(0));
    archive.u32(1);
    archive.u16(0);
    archive.null();
    archive.u32(0);
    archive.u32(reference);
    archive.zeros(12);
    for _ in 0..3 {
        archive.i32(-12_345);
    }
    archive.u32(0);
    archive.u32(super::VERSION);
    archive.zeros(14);
    archive.object("moPointBackedUpData_c");
    archive.f64s(&[0.0; 3]);
    archive.zeros(6);
    archive.cstring(ORIGIN_POINT_NAME);
}

fn chain_identifier(position: usize) -> Option<usize> {
    position.checked_add(1)
}

/// An operand handle: its position among the records of its kind, i32 `-1`
/// and u32 `0`.
fn handle(archive: &mut Archive, operand: Operand) {
    let (class, position) = match operand {
        Operand::Point(position) => ("sgPointHandle", position),
        Operand::Line(position) => ("sgLineHandle", position),
        Operand::Arc(position) => ("sgArcHandle", position),
    };
    archive.object(class);
    let slot = archive.count(position, "handle slot");
    archive.u16(slot);
    archive.u32(u32::MAX);
    archive.u32(0);
}

fn dimension_groups(archive: &mut Archive, sketch: &Sketch, next_id: &mut u32) {
    let count = archive.count(sketch.dimensions.len(), "dimension count");
    archive.u16(count);
    for dimension in &sketch.dimensions {
        archive.object(dimension.class.name());
        archive.u32(0);
        archive.object("moLengthParameter_c");
        named(archive, Some(&dimension.name), Schema::Plain, u32::MAX);
        archive.u16(0);
        archive.f64(dimension.value);
        archive.u8(0);
        archive.null();
        let id = take_id(archive, next_id);
        archive.u32(id);
        archive.zeros(16);
        archive.u32(dimension.code);
        let placeholder = dimension.operands.len() == 1;
        let operands = if let Some(total) = dimension
            .operands
            .len()
            .checked_add(usize::from(placeholder))
        {
            archive.count(total, "dimension operand count")
        } else {
            archive.record_overflow("dimension operand count");
            0
        };
        archive.u16(operands);
        archive.u32(1);
        archive.u16(0);
        for &operand in &dimension.operands {
            handle(archive, operand);
        }
        if placeholder {
            archive.object("sgEntHandle");
            archive.u16(PLACEHOLDER_SLOT);
            archive.u32(0xffff_fffe);
            archive.u32(u32::MAX);
            archive.u16(0);
        }
        archive.bytes(&dimension.class.tail());
    }
    archive.u16(0);
    archive.u16(0);
}

/// The eight relation groups and a u16 `0`: relations on one operand in the
/// first group, tangent relations in the third and the others in the second,
/// where native sketches hold them (EV-16); a sketch of one circle about the
/// origin opens the third with the centre's coincidence with the origin
/// point's projection. A relation writes eight zero
/// bytes, i32 `-1`, sixteen zero bytes, its code, u32 `2`, u16 `0`, u32
/// `0xfffe` and its operand handles; one with two operands then writes six
/// zero bytes, u16 `0`, eight `ff` bytes and 24 zero bytes.
fn relation_groups(archive: &mut Archive, sketch: &Sketch, about_origin: bool) {
    let projection = about_origin.then(|| Relation {
        code: SketchRelationKind::Coincident.native_code(),
        operands: vec![Operand::Point(2), Operand::Point(0)],
    });
    let group_of = |relation: &Relation| {
        if relation.operands.len() == 1 {
            0
        } else if relation.code == SketchRelationKind::Tangent.native_code() {
            2
        } else {
            1
        }
    };
    for written in 0..RELATION_GROUPS_WRITTEN {
        let group = projection
            .iter()
            .filter(|_| written == 2)
            .chain(
                sketch
                    .relations
                    .iter()
                    .filter(|relation| group_of(relation) == written),
            )
            .collect::<Vec<_>>();
        let count = archive.count(group.len(), "relation count");
        archive.u16(count);
        for relation in group {
            self::relation(archive, relation.code, &relation.operands);
            if relation.operands.len() == 2 {
                archive.zeros(6);
                archive.u16(0);
                archive.bytes(&[0xff; 8]);
                archive.zeros(24);
            }
        }
    }
    archive.zeros(RELATION_TRAILER_ZEROS);
}

/// A relation up to its operand handles.
pub(super) fn relation(archive: &mut Archive, code: u32, operands: &[Operand]) {
    archive.zeros(8);
    archive.i32(-1);
    archive.zeros(16);
    archive.u32(code);
    archive.u32(2);
    archive.u16(0);
    archive.u32(0xfffe);
    for &operand in operands {
        handle(archive, operand);
    }
}

const RELATION_GROUPS: usize = 8;

const RELATION_GROUPS_WRITTEN: usize = 3;

const RELATION_TRAILER_ZEROS: usize = 2 * (RELATION_GROUPS - RELATION_GROUPS_WRITTEN + 1);

/// The curve lists: the lead word and the lines, then, when arcs follow, the
/// 12-byte list header and the arcs and circles. The ten bytes before each
/// curve record end with its chain identifier and its record identifier, and
/// the record identifiers of each kind count from `1`: the lead word is the
/// first line's record identifier, `1`; a sketch with arcs only opens with
/// the arc count in the high half of its lead word; the list header is u32
/// `0`, the first arc's chain identifier and its record identifier `1`. An
/// array's count stands 14 bytes before its first record: the arc count is
/// the high half of the last line's last word. The list trailer is 36 zero
/// bytes after a line and 22 after an arc.
fn curve_lists(archive: &mut Archive, sketch: &Sketch, head: (u32, [u16; 2])) {
    let lines = lines(sketch);
    let Some(arcs) = sketch.curves.len().checked_sub(lines) else {
        archive.record_overflow("arc count");
        return;
    };
    let arc_count: u16 = archive.count(arcs, "arc count");
    let arc_count_high = u32::from(arc_count) << 16;
    archive.u32(match (lines, arcs) {
        (0, 0) => u32::MAX,
        (0, _) => arc_count_high,
        _ => 1,
    });
    for (index, curve) in sketch.curves.iter().enumerate() {
        if index == lines {
            archive.u32(0);
            let chain = if let Some(chain) = chain_identifier(index) {
                archive.count(chain, "chain identifier")
            } else {
                archive.record_overflow("chain identifier");
                0
            };
            archive.u32(chain);
            archive.u32(1);
        }
        let (kind_index, kind_count) = if index < lines {
            (index, lines)
        } else {
            let Some(arc_index) = index.checked_sub(lines) else {
                archive.record_overflow("curve index");
                return;
            };
            (arc_index, arcs)
        };
        let next = if kind_index
            .checked_add(1)
            .is_some_and(|next| next < kind_count)
        {
            let chain = if let Some(chain) = index.checked_add(1).and_then(chain_identifier) {
                archive.count(chain, "chain identifier")
            } else {
                archive.record_overflow("chain identifier");
                0
            };
            let record = if let Some(record) = kind_index.checked_add(2) {
                archive.count(record, "curve identifier")
            } else {
                archive.record_overflow("curve identifier");
                0
            };
            (chain, record)
        } else if index < lines {
            (0, arc_count_high)
        } else {
            (0, 0)
        };
        curve_record(archive, *curve, next, head);
    }
    archive.zeros(if arcs == 0 { 36 } else { 22 });
}

/// A curve record: the head, the two endpoint positions, u32 `1`, f64 `-1`,
/// the curve type (`0` a line; `1` and u16 `0`, the sense `+1`, for an arc),
/// for an arc its centre's position and four i32 `-2`, then u16 `0` and
/// `next`: the chain and record identifiers of the next record of its kind,
/// or `0` and the next array's count in the high half of a u32 after the
/// last.
fn curve_record(archive: &mut Archive, curve: Curve, next: (u32, u32), head: (u32, [u16; 2])) {
    record_head(archive, head.0, head.1, 1, None);
    let [start, end] = curve.ends();
    let start = archive.count(start, "curve endpoint");
    let end = archive.count(end, "curve endpoint");
    archive.u16(start);
    archive.u16(end);
    archive.u32(1);
    archive.f64(-1.0);
    match curve {
        Curve::Line { .. } => archive.u16(0),
        Curve::Arc { centre, .. } | Curve::Circle { centre, .. } => {
            archive.u16(1);
            archive.u16(0);
            let centre = archive.count(centre, "arc centre");
            archive.u16(centre);
            archive.u32s(&[0xffff_fffe; 4]);
        }
    }
    archive.u16(0);
    archive.u32(next.0);
    archive.u32(next.1);
}

fn lines(sketch: &Sketch) -> usize {
    sketch
        .curves
        .iter()
        .take_while(|curve| matches!(curve, Curve::Line { .. }))
        .count()
}

/// The chain list: the chain count twice, then per chain a
/// `moSketchChain_c`: a u16 count and the chain identifiers of its curves,
/// u16 `1` and the chain's position, [`CHAIN_WORDS`], an empty `CString`, u16
/// `0` (no handles), i32 `-1` and twenty zero bytes.
fn chain_list(archive: &mut Archive, chains: &[Vec<usize>]) {
    let count = archive.count(chains.len(), "chain count");
    archive.u32(count);
    archive.u32(count);
    for (position, chain) in chains.iter().enumerate() {
        archive.object("moSketchChain_c");
        let curves = archive.count(chain.len(), "chain curve count");
        archive.u16(curves);
        for &curve in chain {
            let id = if let Some(id) = chain_identifier(curve) {
                archive.count(id, "chain identifier")
            } else {
                archive.record_overflow("chain identifier");
                0
            };
            archive.u32(id);
        }
        archive.u16(1);
        let position = archive.count(position, "chain position");
        archive.u32(position);
        archive.u32s(&CHAIN_WORDS);
        archive.cstring("");
        archive.u16(0);
        archive.i32(-1);
        archive.zeros(20);
    }
}

/// The settings block: 76 bytes, an empty `CString`, 42 bytes, two u32 (`4`
/// and `1` in a user sketch, `1` and `0` in the origin sketch), no
/// extension-line indicators and 24 zero bytes (EV-11, EV-16).
pub(super) fn settings(archive: &mut Archive, first: u32, second: u32) {
    archive.zeros(76);
    archive.cstring("");
    archive.zeros(42);
    archive.u32(first);
    archive.u32(second);
    archive.u32(0);
    archive.zeros(24);
}

/// The sketch that names a plane.
#[derive(Debug, Clone, Copy)]
pub(super) enum PlaneUse {
    Origin,
    /// A user sketch, by its plane-reference identifier.
    User(u32),
}

/// The end of a sketch: its marker, no contour groups and its plane.
pub(super) fn sketch_end(archive: &mut Archive, plane: PrincipalPlane, of: PlaneUse) {
    archive.u32(PROFILE_MARKER);
    archive.u8(1);
    archive.u32(0);
    archive.u16(0);
    archive.u32(0);
    archive.u32(GROUP_ID_BASE);
    archive.u16(0);
    archive.null();
    reference_plane(archive, plane, of);
}

/// A `moCompRefPlane_c` naming the default plane by its feature number and
/// its u16 word, with its frame (flag `0` and three zero f64 for Front; flag
/// `1`, the rotation and a zero translation for Top and Right), f64 `1` and
/// the trailer: three zero bytes, u32 `4`, i32 `-7` in the origin sketch and
/// `-1` in a user sketch, u32 `0`, the plane-reference identifier, u32 `0`
/// or `1` and no hops.
fn reference_plane(archive: &mut Archive, plane: PrincipalPlane, of: PlaneUse) {
    archive.object("moCompRefPlane_c");
    unit_component(archive, 0);
    archive.u32(plane.node().id);
    archive.u32(TIME_STAMP);
    archive.u16(0);
    archive.u16(plane.reference_word());
    archive.u16(0);
    match plane.reference_rotation() {
        Some(rotation) => {
            archive.u8(1);
            archive.f64s(&rotation);
        }
        None => archive.u8(0),
    }
    archive.f64s(&[0.0, 0.0, 0.0, 1.0]);
    archive.zeros(3);
    archive.u32(4);
    let (word, reference, user) = match of {
        PlaneUse::Origin => (-7, ORIGIN_PLANE_REFERENCE, 0),
        PlaneUse::User(reference) => (-1, reference, 1),
    };
    archive.i32(word);
    archive.u32(0);
    archive.u32(reference);
    archive.u32(user);
    archive.u16(0);
    archive.u16(0);
    archive.zeros(4);
}
