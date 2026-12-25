//! The point and curve record lists of `sgSketch` objects
//! (`docs/formats/sldprt.md`, "Sketch objects").
//!
//! An `sgSketch` object writes a 14-byte header (a little-endian u32 point
//! count *N*, u16 `0` or `1`, a u16, u16 `0` and a little-endian u32), *N* point
//! records, a little-endian u32 and its curve lists. In a curve record whose
//! selector has bit 0 clear, on either locus, the endpoint and
//! centre fields are zero-based indices into the point records of its own
//! sketch, and the sense word selects a line, a counterclockwise arc or a
//! clockwise arc. A curve record of state `0` stands outside the sketch's
//! profile. A marker whose record is one of these records takes its geometry
//! from the record (`docs/formats/sldprt.md` §2, "A marker whose record is a
//! point record or a curve record"). A curve record of curve type `2` states a
//! spline by its knot vector and control points.

use super::lane_cache::LaneScanCache;
use super::SKETCH_ANGLE_TOLERANCE;
use crate::design_read::sketches::{Helper, SketchGeometry, SketchGeometryDefinition};
use crate::layout::{
    profile_line_side_words as side_words, sketch_arc_record as arc,
    sketch_arc_record_legacy as legacy_arc, sketch_line_record as line,
    sketch_line_record_42 as line42, sketch_record_head as head, sketch_record_head_42 as head42,
    sketch_record_head_48 as head48,
};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputLane, SketchInputEntity};
use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::planar::ccw_range;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

/// The largest difference, in metres, between an arc's two endpoint radii.
const EPS_ARC_RADIUS_M: f64 = 1.0e-9;
/// The largest distance, in metres, of a three-coordinate point record from
/// the sketch plane that still reads as a planar point.
const EPS_PLANE_OFFSET_M: f64 = 1.0e-9;

/// The f32 `-1` at +13 and +31 of every record head.
const F32_MINUS_ONE: [u8; 4] = [0x00, 0x00, 0x80, 0xbf];
/// The f64 `-1` that follows a curve record's endpoint fields.
const F64_MINUS_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf];
/// The i32 `-2` that follows an arc's centre index.
const I32_MINUS_TWO: [u8; 4] = [0xfe, 0xff, 0xff, 0xff];
/// The length of the `sgSketch` header before the first point record.
const SKETCH_HEADER_LEN: usize = 14;
/// Where the u16 external flag of a record stands, before its head.
const EXTERNAL_FLAG_BEFORE: usize = 10;
/// The largest point count read as an `sgSketch` header.
// resource-cap: MAX_SKETCH_POINTS = 2
const MAX_SKETCH_POINTS: usize = 4096;
/// Where a record's fields start after a head with its eight zero bytes.
const CURRENT_FIELDS: usize = arc::START;
/// Where a record's fields start in files before `swVersion` 11000.
const LEGACY_FIELDS: usize = legacy_arc::START;
/// Where a record's u16 selector stands.
const SELECTOR: usize = head::SELECTOR;
/// The selector bit of a helper record. What the indices of a curve record
/// with this bit set select is open item EV-27.
const SELECTOR_OPEN_BIT: u16 = 1;
/// The selector bits a helper line, arc or circle record can set: bit 0,
/// bit 2 and the construction bit 3 (`1`, `5`, `13`).
const HELPER_CURVE_SELECTOR_BITS: u16 = 0b1101;
/// The selector bit of a construction curve.
const SELECTOR_CONSTRUCTION_BIT: u16 = 8;
/// Where a record's u16 state stands.
const STATE: usize = head::STATE;
/// The state of a curve record outside the sketch's profile.
const STATE_OUTSIDE_PROFILE: u16 = 0;
/// The selectors of the curve records whose kind [`framed_curve`] and
/// [`SketchRecordLists::listed_curve`] decide.
const ROSTER_SELECTORS: [u16; 2] = [4, 12];
/// The head words a curve record of a sketch's profile can hold in place of
/// the schema version, which no reader reads (open item EV-16).
const UNREAD_HEAD_WORDS: [u16; 3] = [0x0018, 0x0019, 0x001b];
/// The locus of a geometry curve record.
const OBJECT_INDEX_LOCUS: [u8; 4] = [0x05, 0x00, 0x01, 0x00];
/// The locus of a profile record.
const PROFILE_LOCUS: [u8; 4] = [0x04, 0x00, 0x02, 0x00];
/// Where a curve record's f64 `-1` stands after its fields start.
const MINUS_ONE: usize = arc::MINUS_ONE - arc::START;
/// Where a curve record's sense word stands after its fields start.
const SENSE: usize = arc::SENSE - arc::START;
/// Where a line record's next-side word stands after its fields start.
const LINE_NEXT_SIDE: usize = line::TRAILER - CURRENT_FIELDS;
/// Where a line record's identity word stands after its fields start.
const LINE_IDENTITY: usize = line::RECORD_ID - CURRENT_FIELDS;
/// Length past a line's fields to its 2-byte zero terminator before a curve-list header.
const LINE_SHORT_LEN: usize = LINE_IDENTITY + 2;
/// Length past a line's fields to the end of its full 92- or 84-byte record.
const LINE_FULL_LEN: usize = side_words::LEN - CURRENT_FIELDS;
/// Where an arc record's centre index stands after its fields start.
const CENTER: usize = arc::CENTER - arc::START;
/// Where an arc record's four i32 `-2` start after its fields start.
const MINUS_TWO: usize = arc::MINUS_TWO - arc::START;
/// Where an arc record's next-side word stands after its fields start: past the
/// four `i32(-2)` words and the 2-byte tail word.
const ARC_NEXT_SIDE: usize = MINUS_TWO + 4 * I32_MINUS_TWO.len() + 2;
/// Where an arc record's identity word stands after its fields start.
const ARC_IDENTITY: usize = ARC_NEXT_SIDE + 4;
/// Length past an arc's fields to the end of its 112- or 104-byte record.
const ARC_FULL_LEN: usize = ARC_IDENTITY + 4;
/// The sense word of a counterclockwise arc.
const COUNTERCLOCKWISE: i32 = 1;
/// The sense word of a clockwise arc.
const CLOCKWISE: i32 = -1;
/// The low half of a line's sense word.
const LINE_TYPE_MASK: i32 = 0xffff;
/// A point record's coordinate masks: bit 4 set writes two coordinates.
const PLANAR_POINT_MASKS: [u16; 6] = [0x12, 0x13, 0x16, 0x1a, 0x1e, 0x1f];
/// A point record's coordinate masks that write three coordinates.
pub(super) const SPATIAL_POINT_MASKS: [u16; 3] = [0x06, 0x0e, 0x0f];
/// Where the u16 point type follows the two coordinates of a point record.
const PLANAR_POINT_TYPE: usize = 18;
/// Where the u16 point type follows the three coordinates of a point record.
const SPATIAL_POINT_TYPE: usize = 26;
/// The sense word of a spline: curve type `2` in its low half.
const SPLINE_SENSE: i32 = 2;
/// Where the u16 after a spline record's sense word stands after its fields
/// start: u16 `4` in a spline of curve type `2`, `0xffff` in a spline of
/// curve type `1`.
const SPLINE_LIST_MARK: usize = SENSE + 4;
/// The u16 after the sense word of a spline of curve type `1`.
const TYPE_ONE_SPLINE_MARK: u16 = 0xffff;
/// Where a spline record's fit-point list object starts after its fields
/// start: past the sense word and the u16 after it.
const SPLINE_POINT_LIST: usize = SENSE + 6;
/// The class declaration mark before a fit-point list's class name.
const CLASS_DECLARATION: [u8; 2] = [0xff, 0xff];
/// The bit of a u16 that marks a class reference or a handle reference.
const REFERENCE_BIT: u16 = 0x8000;
/// The length of one handle reference of a fit-point list.
const FIT_POINT_HANDLE_LEN: usize = 12;
/// The two u16 flags and the u32 after a fit-point list.
const FIT_POINT_LIST_TAIL: usize = 8;
/// The two f64 `-1000` after a fit-point list.
const F64_MINUS_THOUSAND: [u8; 8] = [0, 0, 0, 0, 0, 0x40, 0x8f, 0xc0];
/// Where a spline's u32 knot count stands after its second f64 `-1000`.
const SPLINE_KNOT_COUNT: usize = 62;
/// The eight zero bytes and u32 `9` after a spline's second f64 `-1000`.
const KNOT_PREFIX: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0];
/// The length of one control point: f64 x, y and z in metres.
const CONTROL_POINT_LEN: usize = 24;

/// The head form of a sketch record (`docs/formats/sldprt.md`, "Sketch
/// objects").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadForm {
    /// The 64-byte head, or 56 bytes without its eight zero bytes.
    Head64,
    /// The 48-byte head: schema `07 00` without the two f32 `-1`.
    Head48,
    /// The 42-byte head, whose lines write no curve type.
    Head42,
}

/// Where the fields of one record head stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RecordHead {
    form: HeadForm,
    kind: usize,
    locus: usize,
    role: usize,
    state: usize,
    pointer: usize,
    selector: usize,
}

impl RecordHead {
    const HEAD64: Self = Self {
        form: HeadForm::Head64,
        kind: head::KIND,
        locus: head::LOCUS,
        role: head::ROLE,
        state: STATE,
        pointer: head::OBJECT_POINTER,
        selector: SELECTOR,
    };

    /// The head of the record at `offset`: the 48-byte or the 42-byte head
    /// where [`Self::shorter`] finds one, the 64-byte head otherwise.
    fn at(payload: &[u8], offset: usize) -> Self {
        Self::shorter(payload, offset).unwrap_or(Self::HEAD64)
    }

    /// The 48-byte or 42-byte head of the record at `offset`: `ff ff`, schema
    /// `07 00`, i32 `-1` at +5, no f32 `-1` at +13, u16 `0` at +17 and a locus
    /// at +19. The 48-byte head holds f64 `1` at +40 or an object written at
    /// +27.
    fn shorter(payload: &[u8], offset: usize) -> Option<Self> {
        let at = |start: usize, len: usize| {
            let start = offset.checked_add(start)?;
            payload.get(start..start.checked_add(len)?)
        };
        let u16_at = |field: usize| View::u16_le_at(payload, offset.checked_add(field)?);
        if at(head48::TAG, 2)? != head48::TAG_VALUE
            || u16_at(head48::SCHEMA)? != head48::SCHEMA_VALUE
            || View::i32_le_at(payload, offset.checked_add(head48::ATTRIBUTE_WORD)?)?
                != head48::ATTRIBUTE_WORD_VALUE
            || at(head48::KIND, 4)? == F32_MINUS_ONE
            || u16_at(head48::ZERO_WORD)? != head48::ZERO_WORD_VALUE
            || ![PROFILE_LOCUS, OBJECT_INDEX_LOCUS]
                .iter()
                .any(|locus| at(head48::LOCUS, 4) == Some(&locus[..]))
        {
            return None;
        }
        let unit = at(head48::UNIT, 8) == Some(&head48::UNIT_VALUE.to_le_bytes()[..]);
        let object = at(head48::OBJECT_POINTER, 2).is_some_and(|pointer| pointer != [0, 0]);
        Some(if unit || object {
            Self {
                form: HeadForm::Head48,
                kind: head48::KIND,
                locus: head48::LOCUS,
                role: head48::ROLE,
                state: head48::STATE,
                pointer: head48::OBJECT_POINTER,
                selector: head48::SELECTOR,
            }
        } else {
            Self {
                form: HeadForm::Head42,
                kind: head42::KIND,
                locus: head42::LOCUS,
                role: head42::ROLE,
                state: head42::STATE,
                pointer: head42::OBJECT_POINTER,
                selector: head42::SELECTOR,
            }
        })
    }

    fn selector(self, payload: &[u8], offset: usize) -> Option<u16> {
        View::u16_le_at(payload, offset.checked_add(self.selector)?)
    }

    fn state(self, payload: &[u8], offset: usize) -> Option<u16> {
        View::u16_le_at(payload, offset.checked_add(self.state)?)
    }

    /// Whether the record writes an object (an `sgExtEnt_c`) at its object
    /// pointer.
    fn external(self, payload: &[u8], offset: usize) -> bool {
        offset
            .checked_add(self.pointer)
            .and_then(|at| View::u16_le_at(payload, at))
            .is_some_and(|pointer| pointer != 0)
    }
}

/// Whether the record at `offset` opens with a 48-byte or a 42-byte head.
pub(super) fn shorter_head_record(payload: &[u8], offset: usize) -> bool {
    RecordHead::shorter(payload, offset).is_some()
}

/// Whether the record at `offset` opens with a 48-byte or a 42-byte head,
/// writes no object, and is a point record with planar coordinates or a
/// curve record whose selector has bit 0 clear. Such a record is a sketch
/// marker; a point record whose selector has bit 0 set is a helper
/// ([`helper_record`]).
pub(super) fn shorter_head_marker(payload: &[u8], offset: usize) -> bool {
    let Some(record_head) = RecordHead::shorter(payload, offset) else {
        return false;
    };
    if record_head.external(payload, offset) {
        return false;
    }
    if curve_record(payload, offset) {
        record_head
            .selector(payload, offset)
            .is_some_and(|selector| selector & SELECTOR_OPEN_BIT == 0)
    } else {
        point_coordinates(payload, offset).is_some()
    }
}

/// Whether the record at `offset` is a point record after a 48-byte or 42-byte
/// head whose selector has bit 0 set: a helper.
pub(super) fn shorter_head_helper_point(payload: &[u8], offset: usize) -> bool {
    shorter_head_record(payload, offset)
        && point_record(payload, offset)
        && record_selector(payload, offset)
            .is_some_and(|selector| selector & SELECTOR_OPEN_BIT != 0)
}

/// Where the record at `offset` writes its u32 kind: +13 after a 48-byte or
/// 42-byte head, +17 after a 64-byte head.
pub(super) fn kind_offset(payload: &[u8], offset: usize) -> usize {
    RecordHead::at(payload, offset).kind
}

/// The u16 role of the record at `offset`.
pub(super) fn record_role(payload: &[u8], offset: usize) -> Option<u16> {
    View::u16_le_at(
        payload,
        offset.checked_add(RecordHead::at(payload, offset).role)?,
    )
}

/// Where the three coordinates of the spatial point record at `offset` start:
/// after its mask `06 00`, `0e 00` or `0f 00` at +64 past the eight zero bytes of a
/// 64-byte head, or at +48 or +42 after a shorter head.
pub(super) fn spatial_coordinates_at(payload: &[u8], offset: usize) -> Option<usize> {
    let fields = field_starts(payload, offset)[0]?;
    SPATIAL_POINT_MASKS
        .contains(&View::u16_le_at(payload, fields)?)
        .then(|| fields.checked_add(2))
        .flatten()
}

/// A curve record's sense word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CurveForm {
    /// Low half `0`: the segment from the first endpoint to the second.
    Line { start: usize, end: usize },
    /// `1` or `-1`: the arc about `center` from `start` to `end`, swept
    /// counterclockwise for `1`; a full circle through `start` when the two
    /// endpoint indices are equal.
    Arc {
        start: usize,
        end: usize,
        center: usize,
        counterclockwise: bool,
    },
}

/// One sketch's point records and curve records, by stream offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SketchRecordList {
    points: Vec<usize>,
    curves: Vec<usize>,
}

impl SketchRecordList {
    /// The stream offset of point record `index`.
    pub(super) fn point(&self, index: usize) -> Option<usize> {
        self.points.get(index).copied()
    }
}

/// The record a stream offset starts, located in its sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListedRecord<'a> {
    /// A point record.
    Point,
    /// A curve record of `sketch`; `later` when it follows the first curve
    /// list.
    Curve {
        sketch: &'a SketchRecordList,
        later: bool,
    },
}

/// Where a record stands in its sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordPlace {
    Point,
    FirstCurveList,
    LaterCurveList,
}

/// Every `sgSketch` record list of one stream.
#[derive(Debug, Clone, Default)]
pub(crate) struct SketchRecordLists {
    lists: Vec<SketchRecordList>,
    /// Record offset to list index and place.
    records: BTreeMap<usize, (usize, RecordPlace)>,
    /// The outcome of [`fit_point_records`] for each spline record offset,
    /// computed once.
    fit_checks: RefCell<HashMap<usize, Result<[usize; 2], &'static str>>>,
    /// The curve records whose head word no reader reads, with that word.
    unread_heads: Vec<(usize, u16)>,
}

impl SketchRecordLists {
    /// The outcome of `check` for the spline record at `offset`, run once
    /// per record.
    fn fit_checked(
        &self,
        offset: usize,
        check: impl FnOnce() -> Result<[usize; 2], &'static str>,
    ) -> Result<[usize; 2], &'static str> {
        if let Some(&known) = self.fit_checks.borrow().get(&offset) {
            return known;
        }
        let outcome = check();
        self.fit_checks.borrow_mut().insert(offset, outcome);
        outcome
    }

    /// Find the `sgSketch` record lists of `payload`. A curve record after
    /// the first curve list belongs to the nearest sketch whose point records
    /// precede it.
    pub(crate) fn new(payload: &[u8]) -> Self {
        let heads = record_heads(payload);
        let mut lists: Vec<SketchRecordList> = Vec::new();
        let mut later_curves = Vec::new();
        let mut index = 0;
        while index < heads.len() {
            let Some(list) = sketch_at(payload, &heads, index) else {
                if curve_record(payload, heads[index]) {
                    later_curves.push(heads[index]);
                }
                index += 1;
                continue;
            };
            index += list.points.len() + list.curves.len();
            lists.push(list);
        }
        let mut records = BTreeMap::new();
        for (list_index, list) in lists.iter().enumerate() {
            for &point in &list.points {
                records.insert(point, (list_index, RecordPlace::Point));
            }
            for &curve in &list.curves {
                records.insert(curve, (list_index, RecordPlace::FirstCurveList));
            }
        }
        let mut owner = None;
        let mut next = 0;
        for curve in later_curves {
            while lists
                .get(next)
                .and_then(|list| list.points.last())
                .is_some_and(|&last| last < curve)
            {
                owner = Some(next);
                next += 1;
            }
            if let Some(owner) = owner {
                records.insert(curve, (owner, RecordPlace::LaterCurveList));
            }
        }
        Self {
            lists,
            records,
            fit_checks: RefCell::default(),
            unread_heads: unread_head_records(payload),
        }
    }

    /// The curve records of the payload whose head word no reader reads, with
    /// that word.
    pub(crate) fn unread_heads(&self) -> &[(usize, u16)] {
        &self.unread_heads
    }

    /// The offsets of the curve records that start in `range`.
    pub(super) fn curves_in(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> + '_ {
        self.records
            .range(range)
            .filter(|(_, (_, place))| *place != RecordPlace::Point)
            .map(|(&offset, _)| offset)
    }

    /// Whether a curve record starts at `offset`.
    pub(crate) fn is_curve(&self, payload: &[u8], offset: usize) -> bool {
        matches!(
            self.records.get(&offset),
            Some((_, RecordPlace::FirstCurveList | RecordPlace::LaterCurveList))
        ) && curve_record(payload, offset)
    }

    /// Whether a curve record or a point record of a sketch's own starts at
    /// `offset`.
    pub(crate) fn is_entity(&self, payload: &[u8], offset: usize) -> bool {
        self.is_curve(payload, offset)
            || (matches!(self.records.get(&offset), Some((_, RecordPlace::Point)))
                && (point_record(payload, offset) || opaque_point_record(payload, offset))
                && !external_record(payload, offset))
    }

    /// The form of the curve record of a sketch's first curve list that
    /// starts at `offset`, when it is in the current layout with selector `4`
    /// or `12` and [`curve_form`] reads it as a line or an arc.
    pub(super) fn listed_curve(&self, payload: &[u8], offset: usize) -> Option<CurveForm> {
        let &(_, RecordPlace::FirstCurveList) = self.records.get(&offset)? else {
            return None;
        };
        let selector = record_selector(payload, offset)?;
        if !kind_layout(payload, offset, curve_fields(payload, offset)?)
            || !ROSTER_SELECTORS.contains(&selector)
        {
            return None;
        }
        curve_form(payload, offset)
    }

    /// The kind of the curve record of a list that starts at `offset`,
    /// decided from the record's own shape ([`framed_curve`]).
    pub(super) fn listed_curve_kind(&self, payload: &[u8], offset: usize) -> Option<FramedCurve> {
        match self.record(offset)? {
            ListedRecord::Curve { .. } => framed_curve(payload, offset).map(|(_, kind)| kind),
            ListedRecord::Point => None,
        }
    }

    /// The listed record that starts at `offset`.
    pub(super) fn record(&self, offset: usize) -> Option<ListedRecord<'_>> {
        let &(list, place) = self.records.get(&offset)?;
        let sketch = self.lists.get(list)?;
        Some(match place {
            RecordPlace::Point => ListedRecord::Point,
            RecordPlace::FirstCurveList => ListedRecord::Curve {
                sketch,
                later: false,
            },
            RecordPlace::LaterCurveList => ListedRecord::Curve {
                sketch,
                later: true,
            },
        })
    }

    /// The owning sketch list index of `offset`.
    pub(super) fn list_of(&self, offset: usize) -> Option<usize> {
        self.records.get(&offset).map(|&(list, _)| list)
    }

    /// All curve offsets belonging to `list_index` in ascending byte order.
    pub(super) fn curves_of(&self, list_index: usize) -> Vec<usize> {
        self.records
            .iter()
            .filter(|(_, &(list, place))| list == list_index && place != RecordPlace::Point)
            .map(|(&offset, _)| offset)
            .collect()
    }
}

/// The raw side-face words and extent of a line or arc/circle record in an `sgSketch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CurveSideTail {
    /// `0` when active (the u32 at `+80`/`+72` on a line, or `0` on an arc).
    pub(super) state: u32,
    /// Raw `next_side` word (`+84`/`+76` on a line, `+104`/`+96` on an arc).
    pub(super) next_side: u32,
    /// Raw `identity` word (`+88`/`+80` on a line, `+108`/`+100` on an arc).
    pub(super) identity: u32,
    /// Byte offset where the full record ends (`+92`/`+84` line, `+112`/`+104` arc).
    pub(super) full_end: usize,
    /// Byte offset immediately after a terminal 2-byte zero before a 14-byte
    /// curve-list header (`+90`/`+82` on a line, `None` on an arc).
    pub(super) short_end: Option<usize>,
}

/// Reads the raw side-face words of the line, arc, or circle record at
/// `offset` in either the current (`+64`) or legacy (`+56`) layout of the
/// 64-byte head.
pub(super) fn curve_side_tail(payload: &[u8], offset: usize) -> Option<CurveSideTail> {
    if RecordHead::at(payload, offset).form != HeadForm::Head64 {
        return None;
    }
    let fields = curve_fields(payload, offset)?;
    let sense_at = fields.checked_add(SENSE)?;
    let sense = View::i32_le_at(payload, sense_at)?;
    if sense & LINE_TYPE_MASK == 0 {
        return Some(CurveSideTail {
            state: View::u32_le_at(payload, sense_at)?,
            next_side: View::u32_le_at(payload, fields.checked_add(LINE_NEXT_SIDE)?)?,
            identity: View::u32_le_at(payload, fields.checked_add(LINE_IDENTITY)?)?,
            full_end: fields.checked_add(LINE_FULL_LEN)?,
            short_end: Some(fields.checked_add(LINE_SHORT_LEN)?),
        });
    }
    if sense == COUNTERCLOCKWISE || sense == CLOCKWISE {
        if !arc_tail(payload, fields) {
            return None;
        }
        return Some(CurveSideTail {
            state: 0,
            next_side: View::u32_le_at(payload, fields.checked_add(ARC_NEXT_SIDE)?)?,
            identity: View::u32_le_at(payload, fields.checked_add(ARC_IDENTITY)?)?,
            full_end: fields.checked_add(ARC_FULL_LEN)?,
            short_end: None,
        });
    }
    None
}

/// Reads the 14-byte curve-list header (`[u32 count, u16 0, u32 first_side, u32 first_id]`)
/// immediately before a curve list at `offset`, returning `(first_side, first_id)`.
pub(super) fn curve_list_header(payload: &[u8], offset: usize) -> Option<(u32, u32)> {
    let header = offset.checked_sub(SKETCH_HEADER_LEN)?;
    let count = usize::try_from(View::u32_le_at(payload, header)?).ok()?;
    if !(1..=MAX_SKETCH_POINTS).contains(&count)
        || View::u16_le_at(payload, header.checked_add(4)?)? != 0
    {
        return None;
    }
    Some((
        View::u32_le_at(payload, header.checked_add(6)?)?,
        View::u32_le_at(payload, header.checked_add(10)?)?,
    ))
}

/// The ids of the markers of `lane` whose record is a curve record or a
/// point record of an `sgSketch` object ([`SketchRecordLists::is_entity`]).
/// Such a marker is a curve or a point of its sketch, whatever its u32 kind,
/// and states no relation.
pub(crate) fn record_markers(lane: &FeatureInputLane) -> HashSet<&str> {
    entity_markers(lane, &SketchRecordLists::new(&lane.native_payload))
}

/// The ids of the markers of `lane` that `lists` holds as entities.
pub(crate) fn entity_markers<'a>(
    lane: &'a FeatureInputLane,
    lists: &SketchRecordLists,
) -> HashSet<&'a str> {
    lane.sketch_entities
        .iter()
        .filter(|marker| {
            usize::try_from(marker.offset())
                .is_ok_and(|offset| lists.is_entity(&lane.native_payload, offset))
        })
        .map(SketchInputEntity::id)
        .collect()
}

/// The sketch whose first point record is `heads[first]`: the 14-byte header
/// before it states *N*, and the *N* heads from there are point records (or
/// records projected from outside the sketch). The curve list is the run of
/// curve records and projected records after them, up to its last curve
/// record. A sketch of points alone has no curve record: at least one of its
/// *N* records is a point record of its own, and the next record is a
/// projected record, whose external flag ten bytes before it is `1`, or the
/// first point record of the next sketch.
fn sketch_at(payload: &[u8], heads: &[usize], first: usize) -> Option<SketchRecordList> {
    let head = *heads.get(first)?;
    let count = list_count(payload, head)?;
    let end = first.checked_add(count)?;
    let points = heads.get(first..end)?;
    if !points.iter().all(|&point| {
        point_record(payload, point)
            || opaque_point_record(payload, point)
            || external_record(payload, point)
    }) {
        return None;
    }
    let run = heads
        .get(end..)?
        .iter()
        .copied()
        .take_while(|&curve| curve_record(payload, curve) || external_record(payload, curve))
        .collect::<Vec<_>>();
    // Projected records stand among the curve records; the list ends at its
    // last curve record.
    let curves = match run.iter().rposition(|&curve| curve_record(payload, curve)) {
        Some(last) => run.get(..=last)?.to_vec(),
        None => {
            let own = points.iter().any(|&point| !external_record(payload, point));
            let next = *heads.get(end)?;
            let closed = (external_record(payload, next)
                && next
                    .checked_sub(EXTERNAL_FLAG_BEFORE)
                    .and_then(|at| View::u16_le_at(payload, at))
                    == Some(1))
                || (point_record(payload, next) && list_count(payload, next).is_some());
            if !(own && closed) {
                return None;
            }
            Vec::new()
        }
    };
    Some(SketchRecordList {
        points: points.to_vec(),
        curves,
    })
}

/// The record count *N* that the 14-byte header before the record at `head`
/// states, where the header is a sketch's: *N* from 1 to the cap, a u16 flag
/// `0` or `1`, and u16 `0` at +8.
fn list_count(payload: &[u8], head: usize) -> Option<usize> {
    let header = head.checked_sub(SKETCH_HEADER_LEN)?;
    let count = usize::try_from(View::u32_le_at(payload, header)?).ok()?;
    (count != 0
        && count <= MAX_SKETCH_POINTS
        && matches!(View::u16_le_at(payload, header.checked_add(4)?)?, 0 | 1)
        && View::u16_le_at(payload, header.checked_add(8)?)? == 0)
        .then_some(count)
}

/// The offsets of every record head: `ff ff`, the schema version `1f 00` or
/// `07 00`, and f32 `-1` at +13 and at +31; or a 48-byte or 42-byte head.
fn record_heads(payload: &[u8]) -> Vec<usize> {
    let Some(end) = payload.len().checked_sub(1) else {
        return Vec::new();
    };
    memchr::memchr_iter(0xff, &payload[..end])
        .filter(|&offset| payload[offset + 1] == 0xff && record_head(payload, offset))
        .collect()
}

fn record_head(payload: &[u8], offset: usize) -> bool {
    let at = |start: usize, len: usize| {
        let start = offset.checked_add(start)?;
        payload.get(start..start.checked_add(len)?)
    };
    let full = matches!(at(head::SCHEMA, 2), Some([0x1f | 0x07, 0x00]))
        && at(head::ATTRIBUTE_MINUS_ONE, 4) == Some(&F32_MINUS_ONE[..])
        && at(head::MINUS_ONE, 4) == Some(&F32_MINUS_ONE[..]);
    full || shorter_head_record(payload, offset)
}

/// The sketch curve records of `payload` whose head word no reader reads
/// ([`UNREAD_HEAD_WORDS`]), with that word.
fn unread_head_records(payload: &[u8]) -> Vec<(usize, u16)> {
    let Some(end) = payload.len().checked_sub(arc::MINUS_ONE + 8) else {
        return Vec::new();
    };
    memchr::memchr_iter(0xff, &payload[..end])
        .filter(|&offset| payload[offset + 1] == 0xff)
        .filter_map(|offset| Some((offset, unread_head_record(payload, offset)?)))
        .collect()
}

/// The head word of the record at `offset` when no reader reads it
/// ([`UNREAD_HEAD_WORDS`]) on a curve record of a sketch's profile: f32 `-1`
/// at +13 and +31, a sketch locus at +23 and f64 `-1` at +72.
fn unread_head_record(payload: &[u8], offset: usize) -> Option<u16> {
    let at = |start: usize, len: usize| {
        let start = offset.checked_add(start)?;
        payload.get(start..start.checked_add(len)?)
    };
    let word = View::u16_le_at(payload, offset.checked_add(head::SCHEMA)?)
        .filter(|word| UNREAD_HEAD_WORDS.contains(word))?;
    (at(head::ATTRIBUTE_MINUS_ONE, 4) == Some(&F32_MINUS_ONE[..])
        && at(head::MINUS_ONE, 4) == Some(&F32_MINUS_ONE[..])
        && matches!(at(head::LOCUS, 4), Some(locus) if locus == PROFILE_LOCUS || locus == OBJECT_INDEX_LOCUS)
        && at(arc::MINUS_ONE, 8) == Some(&F64_MINUS_ONE[..]))
    .then_some(word)
}

/// Whether the record at `offset` writes an `sgExtEnt_c` object at its object
/// pointer: a record projected from outside the sketch.
pub(super) fn external_record(payload: &[u8], offset: usize) -> bool {
    RecordHead::at(payload, offset).external(payload, offset)
}

/// Where the fields of the record at `offset` can start, in the order they
/// are tried: after a 64-byte head +64, past the eight zero bytes at +56, and
/// +56 where they are absent; +48 after a 48-byte head; +42 after a 42-byte
/// head. None for a record that writes an object.
fn field_starts(payload: &[u8], offset: usize) -> [Option<usize>; 2] {
    let record_head = RecordHead::at(payload, offset);
    if record_head.external(payload, offset) {
        return [None, None];
    }
    match record_head.form {
        HeadForm::Head64 => {
            let current = offset.checked_add(head::ZERO_PAD).and_then(|zeros| {
                (payload.get(zeros..zeros.checked_add(8)?)? == [0; 8])
                    .then(|| offset.checked_add(CURRENT_FIELDS))
                    .flatten()
            });
            [current, offset.checked_add(LEGACY_FIELDS)]
        }
        HeadForm::Head48 => [offset.checked_add(head48::LEN), None],
        HeadForm::Head42 => [offset.checked_add(head42::LEN), None],
    }
}

/// The fields of a point record: its coordinate mask stands first.
fn point_fields(payload: &[u8], offset: usize) -> Option<(usize, u16)> {
    field_starts(payload, offset)
        .into_iter()
        .flatten()
        .find_map(|fields| {
            let mask = View::u16_le_at(payload, fields)?;
            (PLANAR_POINT_MASKS.contains(&mask) || SPATIAL_POINT_MASKS.contains(&mask))
                .then_some((fields, mask))
        })
}

/// The fields of a curve record: two u16 endpoint indices, a u32, f64 `-1`
/// and the u16 curve type.
fn curve_fields(payload: &[u8], offset: usize) -> Option<usize> {
    field_starts(payload, offset)
        .into_iter()
        .flatten()
        .find(|&fields| {
            fields
                .checked_add(MINUS_ONE)
                .and_then(|minus_one| payload.get(minus_one..minus_one.checked_add(8)?))
                == Some(&F64_MINUS_ONE[..])
        })
}

fn point_record(payload: &[u8], offset: usize) -> bool {
    point_fields(payload, offset).is_some() && curve_fields(payload, offset).is_none()
}

fn opaque_point_record(payload: &[u8], offset: usize) -> bool {
    field_starts(payload, offset)
        .into_iter()
        .flatten()
        .any(|fields| View::u16_le_at(payload, fields) == Some(0x5e))
        && !curve_record(payload, offset)
}

fn curve_record(payload: &[u8], offset: usize) -> bool {
    curve_fields(payload, offset).is_some()
}

/// Whether four i32 `-2` follow the centre index of the arc fields that start
/// at `fields`.
fn arc_tail(payload: &[u8], fields: usize) -> bool {
    fields
        .checked_add(MINUS_TWO)
        .and_then(|tail| payload.get(tail..tail.checked_add(4 * I32_MINUS_TWO.len())?))
        .is_some_and(|words| words.chunks_exact(4).all(|word| word == I32_MINUS_TWO))
}

/// The sense word of the curve record at `offset` whose fields start at
/// `fields`: the i32 after its f64 `-1`. After a 42-byte head a curve record
/// is an arc when that i32 is `1` or `-1` and four i32 `-2` follow its centre
/// index, and a text record when a class declaration or reference stands
/// there; both keep the i32. Any other curve record of that head is a line,
/// which writes no curve type: its sense word is `0` where its 68 bytes end
/// at a record head (`ff ff`), at a curve list header or the zero bytes that
/// close the list (`00 00`), or at a u32 count of the records of a list and
/// u16 `0`, and `None` elsewhere.
fn sense_word(payload: &[u8], offset: usize, fields: usize) -> Option<i32> {
    let sense = View::i32_le_at(payload, fields.checked_add(SENSE)?)?;
    let class = View::u16_le_at(payload, fields.checked_add(SENSE)?)?;
    if RecordHead::at(payload, offset).form != HeadForm::Head42
        || (matches!(sense, COUNTERCLOCKWISE | CLOCKWISE) && arc_tail(payload, fields))
        || class & REFERENCE_BIT != 0
    {
        return Some(sense);
    }
    let next = offset.checked_add(line42::LEN)?;
    let list_count = View::u32_le_at(payload, next)
        .and_then(|count| usize::try_from(count).ok())
        .is_some_and(|count| (1..=MAX_SKETCH_POINTS).contains(&count))
        && View::u16_le_at(payload, next.checked_add(4)?) == Some(0);
    (matches!(
        payload.get(next..next.checked_add(2)?)?,
        [0xff, 0xff] | [0, 0]
    ) || list_count)
        .then_some(0)
}

/// Whether the curve record at `offset` with fields at `fields` takes its
/// entity kind from its curve type: the 64-byte head with its eight zero
/// bytes, a 48-byte head or a 42-byte head.
fn kind_layout(payload: &[u8], offset: usize, fields: usize) -> bool {
    Some(fields) == offset.checked_add(CURRENT_FIELDS)
        || RecordHead::at(payload, offset).form != HeadForm::Head64
}

/// The planar coordinates of the point record at `offset`, in metres.
pub(super) fn point_coordinates(payload: &[u8], offset: usize) -> Option<[f64; 2]> {
    if curve_fields(payload, offset).is_some() {
        return None;
    }
    let (fields, mask) = point_fields(payload, offset)?;
    let u = View::f64_le_at(payload, fields.checked_add(2)?)?;
    let v = View::f64_le_at(payload, fields.checked_add(10)?)?;
    if SPATIAL_POINT_MASKS.contains(&mask)
        && View::f64_le_at(payload, fields.checked_add(18)?)?.abs() > EPS_PLANE_OFFSET_M
    {
        return None;
    }
    (u.is_finite() && v.is_finite()).then_some([u, v])
}

/// The kind of a curve record from its own shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FramedCurve {
    /// Type `0`.
    Line,
    /// Sense `1` or `-1` in its arc layout with equal endpoint indices.
    Circle,
    /// Sense `1` or `-1` in its arc layout with distinct endpoint indices.
    Arc,
}

/// The kind of the curve record at `offset` in a layout of [`kind_layout`]
/// with a roster selector: a low sense half of `0` is a line; sense `1` or
/// `-1` is an arc when four i32 `-2` follow the centre index.
fn framed_curve(payload: &[u8], offset: usize) -> Option<(usize, FramedCurve)> {
    let fields = curve_fields(payload, offset)?;
    if !kind_layout(payload, offset, fields)
        || !ROSTER_SELECTORS.contains(&record_selector(payload, offset)?)
    {
        return None;
    }
    match sense_word(payload, offset, fields)? {
        sense if sense & LINE_TYPE_MASK == 0 => Some((fields, FramedCurve::Line)),
        COUNTERCLOCKWISE | CLOCKWISE => {
            if !arc_tail(payload, fields) {
                return None;
            }
            let start = View::u16_le_at(payload, fields)?;
            let end = View::u16_le_at(payload, fields.checked_add(2)?)?;
            Some((
                fields,
                if start == end {
                    FramedCurve::Circle
                } else {
                    FramedCurve::Arc
                },
            ))
        }
        _ => None,
    }
}

/// The form of the curve record at `offset`, in either head layout, when its
/// selector has bit 0 clear: a line when the low half of its sense word is
/// `0` and its endpoint indices differ, and an arc when the word is `1` or `-1`
/// and the centre index is followed by i32 `-2`.
pub(super) fn curve_form(payload: &[u8], offset: usize) -> Option<CurveForm> {
    let fields = curve_fields(payload, offset)?;
    if record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0 {
        return None;
    }
    let start = usize::from(View::u16_le_at(payload, fields)?);
    let end = usize::from(View::u16_le_at(payload, fields.checked_add(2)?)?);
    let sense = sense_word(payload, offset, fields)?;
    if sense == COUNTERCLOCKWISE || sense == CLOCKWISE {
        let center_at = fields.checked_add(CENTER)?;
        let tail = fields.checked_add(MINUS_TWO)?;
        if payload.get(tail..tail.checked_add(4)?)? != I32_MINUS_TWO {
            return None;
        }
        let center = usize::from(View::u16_le_at(payload, center_at)?);
        return Some(CurveForm::Arc {
            start,
            end,
            center,
            counterclockwise: sense == COUNTERCLOCKWISE,
        });
    }
    (sense & LINE_TYPE_MASK == 0 && start != end).then_some(CurveForm::Line { start, end })
}

/// Where a curve record's chain identifier stands before its head.
const CHAIN_IDENTIFIER: usize = 8;

/// The chain identifier of the curve record at `offset`, by which a
/// `moSketchChain_c` names it. `None` for a record that is no curve.
pub(crate) fn chain_identifier(payload: &[u8], offset: u64) -> Option<u32> {
    let offset = usize::try_from(offset).ok()?;
    curve_fields(payload, offset)?;
    View::u32_le_at(payload, offset.checked_sub(CHAIN_IDENTIFIER)?)
}

/// The point records that an arc record of a spatial sketch names: its start,
/// its end, its center and the point one radius from the center along its
/// normal, and whether it turns clockwise about that normal. The last index
/// stands in place of the i32 `-2` of a planar arc.
pub(super) fn spatial_arc(payload: &[u8], offset: usize) -> Option<([usize; 4], bool)> {
    let fields = curve_fields(payload, offset)?;
    if record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0 {
        return None;
    }
    let sense = sense_word(payload, offset, fields)?;
    if sense != COUNTERCLOCKWISE && sense != CLOCKWISE {
        return None;
    }
    let index = |at: usize| {
        Some(usize::from(View::u16_le_at(
            payload,
            fields.checked_add(at)?,
        )?))
    };
    let points = [index(0)?, index(2)?, index(CENTER)?, index(CENTER + 2)?];
    Some((points, sense == CLOCKWISE))
}

/// Why a curve handle states no curve: its slot holds no curve record.
pub(super) const CURVE_RECORD_NOT_LISTED: &str = "sketch-curve-record-not-listed";

/// Why a curve handle states no curve although a curve record stands at its
/// slot: no curve list of its sketch holds that record.
pub(super) const CURVE_RECORD_OUTSIDE_ITS_LIST: &str = "sketch-curve-record-outside-its-list";

/// Why a curve handle states no curve although its record is listed: the
/// points of the record define no minor arc.
pub(super) const ARC_POINTS_DO_NOT_DEFINE_CIRCLE: &str = "arc-points-do-not-define-circle";

pub(super) fn unresolved_handle_reason(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> &'static str {
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        return if curve_record(payload, offset) {
            CURVE_RECORD_OUTSIDE_ITS_LIST
        } else {
            CURVE_RECORD_NOT_LISTED
        };
    };
    if !external_record(payload, offset)
        && record_selector(payload, offset)
            .is_some_and(|selector| selector & SELECTOR_OPEN_BIT != 0)
    {
        return "curve-index-selector-bit-0-unresolved";
    }
    let indices = match curve_form(payload, offset) {
        Some(CurveForm::Line { start, end }) => [start, end, end],
        Some(CurveForm::Arc {
            start, end, center, ..
        }) => [start, end, center],
        None => return "curve-form-unread",
    };
    for index in indices {
        let Some(point) = sketch.point(index) else {
            return "point-record-index-out-of-range";
        };
        if point_coordinates(payload, point).is_none() {
            return "point-record-coordinates-unread";
        }
    }
    match listed_entity(
        payload,
        lists,
        offset,
        &|_| true,
        &|[u, v]| Some(Point2::new(u, v)),
        classes,
    ) {
        Some(Err(ChordConflict::NoArc)) => ARC_POINTS_DO_NOT_DEFINE_CIRCLE,
        Some(Err(_)) => "curve-record-conflict",
        Some(Ok(_)) => "sketch-coordinate-projection-unread",
        None => "curve-geometry-degenerate",
    }
}

/// Whether the record at `offset` is a current-layout line that [`curve_form`]
/// reads and that has an identifier trailer: u32 `1` at +84, or u32 `0` at
/// +84 and an identity other than `0` and null at +88 (§2.3).
pub(super) fn identifier_trailer_line(payload: &[u8], offset: usize) -> bool {
    let word = |at: usize| View::u32_le_at(payload, offset.checked_add(at)?);
    curve_fields(payload, offset) == offset.checked_add(CURRENT_FIELDS)
        && matches!(curve_form(payload, offset), Some(CurveForm::Line { .. }))
        && match (word(line::TRAILER), word(line::RECORD_ID)) {
            (Some(1), Some(_)) => true,
            (Some(0), Some(identity)) => identity != 0 && identity != u32::MAX,
            _ => false,
        }
}

/// Whether bit 3 of the selector of the record at `offset` is set: the
/// record is construction geometry.
pub(super) fn construction_record(payload: &[u8], offset: usize) -> bool {
    !external_record(payload, offset)
        && record_selector(payload, offset)
            .is_some_and(|selector| selector & SELECTOR_CONSTRUCTION_BIT != 0)
}

/// The selector of the record at `offset`.
pub(super) fn record_selector(payload: &[u8], offset: usize) -> Option<u16> {
    RecordHead::at(payload, offset).selector(payload, offset)
}

/// Why the record at `offset` is no entity of its sketch: a text's record;
/// a point record whose selector has bit 0 set, listed or after a 48-byte or
/// 42-byte head, where every such record is a marker; a line, arc or circle
/// record ([`line_or_arc_record`]), listed or after those heads, whose
/// selector has bit 0 set and no bit but 0, 2 and 3, or whose selector is the
/// construction bit alone, listed or not; or a listed point record of type 2
/// or 19, or of type 6 or 8 under [`Helper::PointType`], or of selector 0 and
/// point type 0 under [`Helper::SelectorZero`]. Another curve record, such as a spline, is
/// none. An external record (an `sgExtEnt_c` at its object pointer) is none.
/// `classes` names the classes of the lane's archive by index.
pub(crate) fn helper_record(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<Helper> {
    if external_record(payload, offset) {
        return None;
    }
    if text_record(payload, offset, classes) {
        return Some(Helper::Stated);
    }
    let selector = record_selector(payload, offset)?;
    let open = selector & SELECTOR_OPEN_BIT != 0;
    if curve_fields(payload, offset).is_some() {
        let listed = shorter_head_record(payload, offset) || lists.record(offset).is_some();
        let open_helper = open
            && selector & !HELPER_CURVE_SELECTOR_BITS == 0
            && line_or_arc_record(payload, offset)
            && listed;
        let construction_helper =
            selector == SELECTOR_CONSTRUCTION_BIT && line_or_arc_record(payload, offset);
        return (open_helper || construction_helper).then_some(Helper::Stated);
    }
    if open && point_fields(payload, offset).is_some() && shorter_head_record(payload, offset) {
        return Some(Helper::Stated);
    }
    lists.record(offset)?;
    if open && point_fields(payload, offset).is_some() {
        return Some(Helper::Stated);
    }
    match point_type(payload, offset)? {
        2 | 19 => Some(Helper::Stated),
        kind @ (6 | 8) => Some(Helper::PointType(kind)),
        0 if selector == 0 => Some(Helper::SelectorZero),
        _ => None,
    }
}

/// Whether the curve record at `offset` is a line or an arc or a full circle:
/// the low half of its sense word is `0`, or the word is `1` or `-1` and four
/// i32 `-2` follow its centre index.
fn line_or_arc_record(payload: &[u8], offset: usize) -> bool {
    curve_fields(payload, offset)
        .and_then(|fields| Some((fields, sense_word(payload, offset, fields)?)))
        .is_some_and(|(fields, sense)| {
            sense & LINE_TYPE_MASK == 0
                || (matches!(sense, COUNTERCLOCKWISE | CLOCKWISE) && arc_tail(payload, fields))
        })
}

/// Whether the curve record at `offset` is a text's record: in place of its
/// curve type stands a class declaration of `moDimText_c`, or a class
/// reference that `classes` resolves to it, and the text object follows.
fn text_record(payload: &[u8], offset: usize, classes: Option<&HashMap<u16, String>>) -> bool {
    let text = || -> Option<bool> {
        let at = curve_fields(payload, offset)?.checked_add(SENSE)?;
        if payload.get(at..at.checked_add(2)?)? == CLASS_DECLARATION {
            let length = usize::from(View::u16_le_at(payload, at.checked_add(4)?)?);
            let name = at.checked_add(6)?;
            return Some(payload.get(name..name.checked_add(length)?)? == TEXT_CLASS);
        }
        let tag = View::u16_le_at(payload, at)?;
        Some(
            tag & REFERENCE_BIT != 0
                && classes?.get(&(tag & !REFERENCE_BIT))?.as_bytes() == TEXT_CLASS,
        )
    };
    text().unwrap_or(false)
}

/// The class name of a sketch text object.
const TEXT_CLASS: &[u8] = b"moDimText_c";

/// The u16 point type of the point record at `offset`, after its coordinates.
fn point_type(payload: &[u8], offset: usize) -> Option<u16> {
    if curve_fields(payload, offset).is_some() {
        return None;
    }
    let (fields, mask) = point_fields(payload, offset)?;
    let after = if SPATIAL_POINT_MASKS.contains(&mask) {
        SPATIAL_POINT_TYPE
    } else {
        PLANAR_POINT_TYPE
    };
    View::u16_le_at(payload, fields.checked_add(after)?)
}

/// The knot vector, control points and fit points of a spline record.
#[derive(Debug, Clone, PartialEq)]
struct SplineRecord {
    degree: u32,
    knots: Vec<f64>,
    /// In metres in the sketch plane.
    poles: Vec<[f64; 2]>,
    /// The point record index of each fit point, in order.
    fit: Vec<u16>,
}

/// The spline of the curve record at `offset` when its sense word is `2`,
/// or `1` with a type-one spline list ([`type_one_spline`]): the fit-point
/// list object (a class declaration or a class reference, a u16 count and
/// that many 12-byte handle references, each a u16 class tag, the u16 point
/// record index, i32 `-1` and a u32), two u16 flags and a u32, two f64
/// `-1000`, eight zero bytes and a u32 `9`, and 50 bytes later a u32 knot
/// count, the knots, a u32 control point count, the control points (f64 x,
/// y and z in metres) and a u32 weight count. The degree is the knot count
/// less the control point count less one. `None` when the record states no
/// spline; the reason when its spline does not read: a layout mismatch, no
/// fit-point list, a control point off the sketch plane, a weight, or an
/// empty domain.
fn spline_record(
    payload: &[u8],
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<Result<SplineRecord, &'static str>> {
    let fields = curve_fields(payload, offset)?;
    let spline = match sense_word(payload, offset, fields)? {
        SPLINE_SENSE => true,
        COUNTERCLOCKWISE => type_one_spline(payload, fields, classes),
        _ => false,
    };
    spline.then(|| read_spline(payload, fields))
}

/// Whether the curve record of curve type `1` whose fields start at
/// `fields` is a spline: u16 `0xffff` follows its u16 `0`, and a null
/// pointer, a class declaration of `cptsSplineList_c` or
/// `modifSplineList_c`, or a class reference that `classes` resolves to
/// one of those names follows that, or a class reference that `classes`
/// does not resolve ([`TypeOneList::Unresolved`]).
fn type_one_spline(payload: &[u8], fields: usize, classes: Option<&HashMap<u16, String>>) -> bool {
    matches!(
        type_one_list(payload, fields, classes),
        TypeOneList::Spline | TypeOneList::Unresolved
    )
}

/// What the point list object of a curve record of curve type `1` states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeOneList {
    /// A null pointer, a class declaration of `cptsSplineList_c` or
    /// `modifSplineList_c`, or a class reference that resolves to one of
    /// those names.
    Spline,
    /// A class reference that the lane's class map does not resolve: read as
    /// a spline list, the assumed reading ([`report_assumed_spline_lists`]).
    Unresolved,
    /// A class reference that resolves to another class, a mark that is not
    /// `0xffff`, or a point list the record does not lay out.
    Other,
}

/// What the point list of the curve record whose fields start at `fields`
/// states ([`TypeOneList`]).
fn type_one_list(
    payload: &[u8],
    fields: usize,
    classes: Option<&HashMap<u16, String>>,
) -> TypeOneList {
    let state = || -> Option<TypeOneList> {
        if View::u16_le_at(payload, fields.checked_add(SPLINE_LIST_MARK)?)? != TYPE_ONE_SPLINE_MARK
        {
            return Some(TypeOneList::Other);
        }
        let list = fields.checked_add(SPLINE_POINT_LIST)?;
        if payload.get(list..list.checked_add(2)?)? == CLASS_DECLARATION {
            let length = usize::from(View::u16_le_at(payload, list.checked_add(4)?)?);
            let name = list.checked_add(6)?;
            let name = payload.get(name..name.checked_add(length)?)?;
            return Some(if SPLINE_LIST_CLASSES.contains(&name) {
                TypeOneList::Spline
            } else {
                TypeOneList::Other
            });
        }
        let tag = View::u16_le_at(payload, list)?;
        if tag == 0 {
            return Some(TypeOneList::Spline);
        }
        if tag & REFERENCE_BIT == 0 {
            return Some(TypeOneList::Other);
        }
        Some(
            match classes.and_then(|classes| classes.get(&(tag & !REFERENCE_BIT))) {
                Some(name) if SPLINE_LIST_CLASSES.contains(&name.as_bytes()) => TypeOneList::Spline,
                Some(_) => TypeOneList::Other,
                None => TypeOneList::Unresolved,
            },
        )
    };
    state().unwrap_or(TypeOneList::Other)
}

/// Whether the listed curve record at `offset` states a spline whose point
/// list is a class reference that the lane's class map does not resolve
/// ([`TypeOneList::Unresolved`]).
fn assumed_spline_list(
    payload: &[u8],
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> bool {
    let Some(fields) = curve_fields(payload, offset) else {
        return false;
    };
    sense_word(payload, offset, fields) == Some(COUNTERCLOCKWISE)
        && type_one_list(payload, fields, classes) == TypeOneList::Unresolved
}

/// The class names of a spline's fit-point list object.
const SPLINE_LIST_CLASSES: [&[u8]; 2] = [b"cptsSplineList_c", b"modifSplineList_c"];

fn read_spline(payload: &[u8], fields: usize) -> Result<SplineRecord, &'static str> {
    const TRUNCATED: &str = "the record ends inside its spline";
    let u16_at = |at: usize| View::u16_le_at(payload, at).ok_or(TRUNCATED);
    let u32_at = |at: usize| {
        View::u32_le_at(payload, at)
            .and_then(|count| usize::try_from(count).ok())
            .ok_or(TRUNCATED)
    };
    let f64_at = |at: usize| View::f64_le_at(payload, at).ok_or(TRUNCATED);
    let add = |at: usize, len: usize| at.checked_add(len).ok_or(TRUNCATED);
    let bytes = |at: usize, len: usize| payload.get(at..add(at, len)?).ok_or(TRUNCATED);
    let mut at = add(fields, SPLINE_POINT_LIST)?;
    if bytes(at, 2)? == CLASS_DECLARATION {
        let name = usize::from(u16_at(add(at, 4)?)?);
        at = add(add(at, 6)?, name)?;
    } else if u16_at(at)? & REFERENCE_BIT != 0 {
        at = add(at, 2)?;
    } else {
        return Err("no fit-point list object follows the curve type");
    }
    let fit_points = usize::from(u16_at(at)?);
    at = add(at, 2)?;
    let mut fit = Vec::new();
    for _ in 0..fit_points {
        if u16_at(at)? & REFERENCE_BIT == 0 || View::i32_le_at(payload, add(at, 4)?) != Some(-1) {
            return Err("a fit point is no handle reference");
        }
        fit.push(u16_at(add(at, 2)?)?);
        at = add(at, FIT_POINT_HANDLE_LEN)?;
    }
    at = add(at, FIT_POINT_LIST_TAIL)?;
    for _ in 0..2 {
        if bytes(at, 8)? != F64_MINUS_THOUSAND {
            return Err("no two f64 -1000 follow the fit-point list");
        }
        at = add(at, 8)?;
    }
    if bytes(at, KNOT_PREFIX.len())? != KNOT_PREFIX {
        return Err("no eight zero bytes and u32 9 follow the two f64 -1000");
    }
    at = add(at, SPLINE_KNOT_COUNT)?;
    let knot_count = u32_at(at)?;
    at = add(at, 4)?;
    let mut knots = Vec::new();
    for _ in 0..knot_count {
        knots.push(f64_at(at)?);
        at = add(at, 8)?;
    }
    let pole_count = u32_at(at)?;
    at = add(at, 4)?;
    let mut poles = Vec::new();
    for _ in 0..pole_count {
        let [x, y, z] = [0, 8, 16].map(|field| add(at, field).and_then(f64_at));
        let (x, y, z) = (x?, y?, z?);
        if z.abs() > EPS_PLANE_OFFSET_M {
            return Err("a control point lies off the sketch plane");
        }
        poles.push([x, y]);
        at = add(at, CONTROL_POINT_LEN)?;
    }
    if u32_at(at)? != 0 {
        return Err("the spline states weights, which the decoder does not read");
    }
    let degree = knot_count
        .checked_sub(pole_count)
        .and_then(|rest| rest.checked_sub(1))
        .and_then(|degree| u32::try_from(degree).ok())
        .ok_or("the knot count is less than the control point count and one")?;
    let domain = usize::try_from(degree)
        .ok()
        .and_then(|degree| Some([*knots.get(degree)?, *knots.get(pole_count)?]));
    if !domain.is_some_and(|[low, high]| low < high) {
        return Err("the knots give the spline an empty domain");
    }
    Ok(SplineRecord {
        degree,
        knots,
        poles,
        fit,
    })
}

/// The point of the spline of `degree`, `knots` and `poles` at the start of
/// its domain, or at its end ([`spline_point`]).
fn spline_end(degree: u32, knots: &[f64], poles: &[[f64; 2]], end: bool) -> Option<[f64; 2]> {
    let p = usize::try_from(degree).ok()?;
    let u = if end {
        *knots.get(poles.len())?
    } else {
        *knots.get(p)?
    };
    spline_point(degree, knots, poles, u)
}

/// The point of the spline of `degree`, `knots` and `poles` at `u`, by de
/// Boor's algorithm in the last non-empty knot span that starts at or before
/// `u`. `None` where no such span exists, where a span of the algorithm is
/// empty, or where the point is not finite.
fn spline_point(degree: u32, knots: &[f64], poles: &[[f64; 2]], u: f64) -> Option<[f64; 2]> {
    let p = usize::try_from(degree).ok()?;
    let span = (p..poles.len()).rfind(|&span| {
        let (Some(&low), Some(&high)) = (
            knots.get(span),
            span.checked_add(1).and_then(|next| knots.get(next)),
        ) else {
            return false;
        };
        low < high && low <= u
    })?;
    let first = span.checked_sub(p)?;
    let mut points = poles.get(first..=span)?.to_vec();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let low = *knots.get(first.checked_add(j)?)?;
            let high = *knots.get(span.checked_add(1)?.checked_add(j)?.checked_sub(r)?)?;
            if high <= low {
                return None;
            }
            let alpha = (u - low) / (high - low);
            let previous = *points.get(j.checked_sub(1)?)?;
            let point = points.get_mut(j)?;
            *point = [
                (1.0 - alpha) * previous[0] + alpha * point[0],
                (1.0 - alpha) * previous[1] + alpha * point[1],
            ];
        }
    }
    points
        .get(p)
        .copied()
        .filter(|point| point.iter().all(|coordinate| coordinate.is_finite()))
}

/// Whether the spline of `degree`, `knots` and `poles` passes within
/// `tolerance` of `point`: in a non-empty knot span whose control points,
/// widened by `tolerance`, bound `point` ([`span_distance`]). `None` where a
/// point of the spline does not evaluate.
fn passes_near(
    degree: u32,
    knots: &[f64],
    poles: &[[f64; 2]],
    point: [f64; 2],
    tolerance: f64,
) -> Option<bool> {
    let p = usize::try_from(degree).ok()?;
    for span in p..poles.len() {
        if knots.get(span.checked_add(1)?)? <= knots.get(span)? {
            continue;
        }
        let hull = poles.get(span.checked_sub(p)?..=span)?;
        let bounds = |axis: usize| {
            let values = hull.iter().map(|pole| pole[axis]);
            let low = values.clone().fold(f64::INFINITY, f64::min) - tolerance;
            let high = values.fold(f64::NEG_INFINITY, f64::max) + tolerance;
            low <= point[axis] && point[axis] <= high
        };
        if !(bounds(0) && bounds(1)) {
            continue;
        }
        if span_distance(degree, knots, poles, span, point)? <= tolerance {
            return Some(true);
        }
    }
    Some(false)
}

/// The least distance from `point` to the spline of `degree`, `knots` and
/// `poles` over knot span `span`: the least distance at [`SPAN_SAMPLES`]
/// steps, narrowed by golden-section search over the steps on either side
/// of the closest one. `None` for an empty span and where a point of the
/// spline does not evaluate.
fn span_distance(
    degree: u32,
    knots: &[f64],
    poles: &[[f64; 2]],
    span: usize,
    point: [f64; 2],
) -> Option<f64> {
    let distance = |u: f64| {
        let at = spline_point(degree, knots, poles, u)?;
        Some((at[0] - point[0]).hypot(at[1] - point[1]))
    };
    let low = *knots.get(span)?;
    let high = *knots.get(span.checked_add(1)?)?;
    if high <= low {
        return None;
    }
    let step = (high - low) / f64::from(SPAN_SAMPLES);
    let mut closest = (low, distance(low)?);
    for sample in 1..=SPAN_SAMPLES {
        let u = low + step * f64::from(sample);
        let at = distance(u)?;
        if at < closest.1 {
            closest = (u, at);
        }
    }
    let (mut from, mut to) = ((closest.0 - step).max(low), (closest.0 + step).min(high));
    for _ in 0..GOLDEN_SECTION_STEPS {
        let left = to - GOLDEN_RATIO_INVERSE * (to - from);
        let right = from + GOLDEN_RATIO_INVERSE * (to - from);
        if distance(left)? < distance(right)? {
            to = right;
        } else {
            from = left;
        }
    }
    Some(closest.1.min(distance(0.5 * (from + to))?))
}

/// The steps of each knot span at which [`span_distance`] samples the
/// spline.
const SPAN_SAMPLES: u32 = 16;
/// The golden-section steps of [`span_distance`]: they narrow two sample
/// steps to less than `1e-12` of one.
const GOLDEN_SECTION_STEPS: usize = 64;
/// The inverse of the golden ratio.
const GOLDEN_RATIO_INVERSE: f64 = 0.618_033_988_749_894_9;

/// One loss for each spline record of `lanes` that gives no sketch curve
/// ([`spline_failure`]): the one place that charges such a record.
pub(crate) fn report_unread_splines<'map>(
    lanes: &[FeatureInputLane],
    cache: &LaneScanCache<'_>,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
    losses: &mut Vec<LossNote>,
) {
    for lane in lanes {
        let Some(cached) = cache.get(lane) else {
            continue;
        };
        let lists = cached.record_lists();
        for offset in lists.curves_in(0..usize::MAX) {
            if let Some(reason) =
                spline_failure(&lane.native_payload, lists, offset, classes(&lane.id))
            {
                losses.push(SldprtLossCode::SketchSplineRecordUnread.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline that gives no sketch curve: {reason}",
                    lane.id
                )));
            }
        }
    }
}

/// One loss for each listed curve record of `lanes` whose spline list is a
/// class reference that the lane's class map does not resolve
/// ([`assumed_spline_list`]): the decoder reads it as a spline list, and the
/// curve is the one the record's spline states.
pub(crate) fn report_assumed_spline_lists<'map>(
    lanes: &[FeatureInputLane],
    cache: &LaneScanCache<'_>,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
    losses: &mut Vec<LossNote>,
) {
    for lane in lanes {
        let Some(cached) = cache.get(lane) else {
            continue;
        };
        let lists = cached.record_lists();
        for offset in lists.curves_in(0..usize::MAX) {
            if assumed_spline_list(&lane.native_payload, offset, classes(&lane.id)) {
                losses.push(SldprtLossCode::SketchSplineListClassAssumed.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline whose point list is a class reference the lane's class map does not resolve; the decoder reads it as a spline list",
                    lane.id
                )));
            }
        }
    }
}

/// One loss for each lane of `lanes` that holds curve records whose head word
/// no reader reads ([`unread_head_records`]): the curves such a record states
/// join no sketch curve.
pub(crate) fn report_unread_record_heads(
    lanes: &[FeatureInputLane],
    cache: &LaneScanCache<'_>,
    losses: &mut Vec<LossNote>,
) {
    for lane in lanes {
        let Some(cached) = cache.get(lane) else {
            continue;
        };
        let heads = cached.record_lists().unread_heads();
        if heads.is_empty() {
            continue;
        }
        let words = heads
            .iter()
            .map(|&(_, word)| format!("{word:02x} 00"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let offsets = heads
            .iter()
            .map(|&(offset, _)| offset.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(SldprtLossCode::SketchRecordHeadUnread.note(format!(
            "{} sketch curve records of lane {} head {words}; the curves they state join no sketch curve, at {offsets}",
            heads.len(),
            lane.id
        )));
    }
}

/// Why the spline record at `offset` gives no sketch curve, read on its
/// point records in metres: its record does not read, its knots and
/// control points form no NURBS curve, or the curve misses its fit and
/// endpoint point records. `None` for a record that states no spline and
/// for a spline that reads.
fn spline_failure(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<&'static str> {
    let spline = spline_record(payload, offset, classes)?;
    let ListedRecord::Curve { .. } = lists.record(offset)? else {
        return spline.err();
    };
    let metres = |[u, v]: [f64; 2]| Some(Point2::new(u, v));
    match read_spline_entity(payload, lists, offset, spline, &|_| true, &metres) {
        Err(ChordConflict::SplineUnread(reason)) => Some(reason),
        _ => None,
    }
}

/// The entity a listed record gives the marker that stands on it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ListedEntity {
    pub(super) geometry: SketchGeometry,
    /// The stream offsets of the point records a line or an arc runs
    /// between, the first at the start of [`Self::geometry`].
    pub(super) endpoints: Option<[usize; 2]>,
    /// The stream offset of the point record at the center of an arc or a
    /// circle.
    pub(super) center: Option<usize>,
    /// Bit 3 of the curve selector, when the record is a curve.
    pub(super) construction: Option<bool>,
    /// The record is a curve record of state `0`: a curve outside the
    /// sketch's profile.
    pub(super) outside_profile: bool,
}

/// Why the curve record of a marker gives it no entity, so that the marker
/// keeps what another reading gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChordConflict {
    /// A point record the record indexes writes no planar coordinates, or an
    /// index lies past the point records.
    PointUnread,
    /// The record's endpoints and centre define no arc.
    NoArc,
    /// The record's arc, placed in the sketch, ends off its endpoint point
    /// records.
    MissesChord,
    /// The record has a line or arc sense and selector bit 0 set (open item
    /// EV-27).
    OpenSelector,
    /// The record has sense `1` or `-1`, no four i32 `-2` after its centre
    /// index and no spline list: an ellipse.
    Ellipse,
    /// The record's sense word has a curve type other than `0` and is not
    /// `1`, `-1` or `2`.
    OtherSense(i32),
    /// The record states a spline ([`spline_record`]) that does not read.
    SplineUnread(&'static str),
    /// The record is a line of the 42-byte head whose 68 bytes no record,
    /// curve list header or closing zero bytes follow.
    LineUnbounded,
    /// The record is an arc or a spline, and the line comes from a reading that does not
    /// compare the two.
    Unchecked,
}

impl std::fmt::Display for ChordConflict {
    /// What the record states, as the predicate of a sentence about it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PointUnread => f.write_str("states an arc whose point records are not all read"),
            Self::NoArc => f.write_str("states an arc whose endpoints and centre define no arc"),
            Self::MissesChord => f.write_str(
                "states an arc that, placed in the sketch, ends off its endpoint point records",
            ),
            Self::OpenSelector => f.write_str(
                "states a curve sense with selector bit 0 set, whose indices are open item EV-27",
            ),
            Self::Ellipse => f.write_str(
                "states an ellipse: sense `1` or `-1` without the four i32 `-2` after its centre index",
            ),
            Self::OtherSense(sense) => write!(
                f,
                "has sense word {sense}, which reads as neither a line nor an arc"
            ),
            Self::SplineUnread(reason) => write!(f, "states a spline that does not read: {reason}"),
            Self::LineUnbounded => f.write_str(
                "states a line after a 42-byte head that no record, curve list header or closing zero bytes follow",
            ),
            Self::Unchecked => f.write_str(
                "states an arc or a spline, and the line comes from a reading that does not compare the record with it",
            ),
        }
    }
}

/// The entity the listed record at `offset` gives its marker, read by
/// point-record position: a point record's point, whatever its u32 kind,
/// or the line, arc or full circle of a curve record whose selector has
/// bit 0 clear, between the point records at its indices, with selector bit 3
/// marking construction and state `0` a curve outside the profile. `owns`
/// admits the point records a curve record may index: those of the marker's
/// own feature object. `project` maps a coordinate pair in metres to sketch
/// coordinates.
///
/// `None` when the offset starts no listed record, a point record writes no
/// planar coordinates, a curve record indexes a point record `owns` does not
/// admit, a line's point records write no planar coordinates, or the record
/// states a line [`curve_form`] does not read. The conflict when the record
/// states another form that gives no entity: an arc whose point records are
/// not all read, whose endpoints and centre define no arc, or whose arc ends
/// off its endpoint point records by more than the linear resolution after
/// the projection; and a form [`curve_form`] does not read.
pub(super) fn listed_entity(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    owns: &impl Fn(usize) -> bool,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    classes: Option<&HashMap<u16, String>>,
) -> Option<Result<ListedEntity, ChordConflict>> {
    read_listed_entity(
        payload,
        lists,
        offset,
        owns,
        project,
        ChordTest::Required,
        classes,
    )
}

/// The entity [`listed_entity`] reads at `offset` from the point records of
/// any feature object, where an arc record that it refuses with
/// [`ChordConflict::MissesChord`] reads all the same, without endpoints: the
/// arc about its centre point record from its start point record, swept in
/// its sense to the direction of its end point record.
pub(super) fn off_chord_arc(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    classes: Option<&HashMap<u16, String>>,
) -> Option<ListedEntity> {
    read_listed_entity(
        payload,
        lists,
        offset,
        &|_| true,
        project,
        ChordTest::Waived,
        classes,
    )?
    .ok()
}

/// Whether an arc record must end on its endpoint point records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChordTest {
    /// An arc that ends off them is [`ChordConflict::MissesChord`].
    Required,
    /// An arc that ends off them reads without endpoints.
    Waived,
}

fn read_listed_entity(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    owns: &impl Fn(usize) -> bool,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    chord: ChordTest,
    classes: Option<&HashMap<u16, String>>,
) -> Option<Result<ListedEntity, ChordConflict>> {
    let ListedRecord::Curve { sketch, .. } = lists.record(offset)? else {
        let position = project(point_coordinates(payload, offset)?)?;
        return Some(Ok(ListedEntity {
            geometry: SketchGeometry::try_from(SketchGeometryDefinition::Point { position })
                .ok()?,
            endpoints: None,
            center: None,
            construction: None,
            outside_profile: false,
        }));
    };
    let record_head = RecordHead::at(payload, offset);
    let selector = record_head.selector(payload, offset)?;
    let construction = Some(selector & SELECTOR_CONSTRUCTION_BIT != 0);
    let outside_profile = record_head.state(payload, offset)? == STATE_OUTSIDE_PROFILE;
    let entity = |geometry, endpoints, center| {
        Some(Ok(ListedEntity {
            geometry,
            endpoints,
            center,
            construction,
            outside_profile,
        }))
    };
    if let Some(spline) = spline_record(payload, offset, classes) {
        return match read_spline_entity(payload, lists, offset, spline, owns, project) {
            Ok((geometry, endpoints)) => entity(geometry, endpoints, None),
            Err(conflict) => Some(Err(conflict)),
        };
    }
    let (start, end, center, counterclockwise) = match curve_form(payload, offset) {
        None => return unread_form_conflict(payload, lists, offset, classes).map(Err),
        Some(CurveForm::Line { start, end }) => {
            let start = sketch.point(start).filter(|&at| owns(at))?;
            let end = sketch.point(end).filter(|&at| owns(at))?;
            let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: project(point_coordinates(payload, start)?)?,
                end: project(point_coordinates(payload, end)?)?,
            })
            .ok()?;
            return entity(geometry, Some([start, end]), None);
        }
        Some(CurveForm::Arc {
            start,
            end,
            center,
            counterclockwise,
        }) => (start, end, center, counterclockwise),
    };
    let (Some(start_at), Some(end_at), Some(center_at)) =
        (sketch.point(start), sketch.point(end), sketch.point(center))
    else {
        return Some(Err(ChordConflict::PointUnread));
    };
    if ![start_at, end_at, center_at].into_iter().all(owns) {
        return None;
    }
    let (Some(start_m), Some(end_m), Some(center_m)) = (
        point_coordinates(payload, start_at),
        point_coordinates(payload, end_at),
        point_coordinates(payload, center_at),
    ) else {
        return Some(Err(ChordConflict::PointUnread));
    };
    if start == end {
        return match arc_geometry(center_m, start_m, end_m, ArcSweep::Full, project) {
            Some(circle) => entity(circle, None, Some(center_at)),
            None => Some(Err(ChordConflict::NoArc)),
        };
    }
    let (Some(start_ir), Some(end_ir)) = (project(start_m), project(end_m)) else {
        return Some(Err(ChordConflict::PointUnread));
    };
    let sweep = if counterclockwise {
        ArcSweep::Counterclockwise
    } else {
        ArcSweep::Clockwise
    };
    let Some(arc) = arc_geometry(center_m, start_m, end_m, sweep, project) else {
        return Some(Err(ChordConflict::NoArc));
    };
    let SketchGeometryDefinition::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = *arc.definition()
    else {
        return Some(Err(ChordConflict::NoArc));
    };
    let (center, radius) = (center.get(), radius.get());
    let at = |angle: f64| {
        Point2::new(
            center.u + radius * angle.cos(),
            center.v + radius * angle.sin(),
        )
    };
    let near = |left: Point2, right: Point2| {
        (left.u - right.u).hypot(left.v - right.v) <= LINEAR_RESOLUTION_MM
    };
    let (first, last) = (at(start_angle.get()), at(end_angle.get()));
    let endpoints = if near(first, start_ir) && near(last, end_ir) {
        [start_at, end_at]
    } else if near(first, end_ir) && near(last, start_ir) {
        [end_at, start_at]
    } else if chord == ChordTest::Waived {
        return entity(arc, None, Some(center_at));
    } else {
        return Some(Err(ChordConflict::MissesChord));
    };
    entity(arc, Some(endpoints), Some(center_at))
}

/// The curve and endpoint point records of the spline record at `offset`
/// on the point records of its sketch in `lists`. With selector bit 0
/// clear, the record's point records must match its curve
/// ([`fit_point_records`], checked once per record in `lists`); the
/// endpoints are those `owns` admits, and none where it admits only one or
/// none. The reason when the record states no curve or the curve does not
/// match its point records.
fn read_spline_entity(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    spline: Result<SplineRecord, &'static str>,
    owns: &impl Fn(usize) -> bool,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Result<(SketchGeometry, Option<[usize; 2]>), ChordConflict> {
    let unread = ChordConflict::SplineUnread;
    let spline = spline.map_err(unread)?;
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        return Err(unread("the record is no listed curve record"));
    };
    let selector = record_selector(payload, offset).ok_or(unread("the record has no selector"))?;
    let points = spline
        .poles
        .iter()
        .map(|&pole| project(pole))
        .collect::<Option<Vec<_>>>()
        .ok_or(unread("a control point does not map into the sketch"))?;
    let curve = PcurveNurbs::new(
        spline.degree,
        spline.knots.clone(),
        PcurveNurbsPoles::Polynomial { points },
        false,
    )
    .map_err(|_| unread("the knots and control points form no NURBS curve"))?;
    let geometry = SketchGeometry::nurbs(curve);
    if selector & SELECTOR_OPEN_BIT != 0 {
        return Ok((geometry, None));
    }
    let [start_at, end_at] = lists
        .fit_checked(offset, || {
            fit_point_records(payload, offset, sketch, &spline)
        })
        .map_err(unread)?;
    let endpoints = (owns(start_at) && owns(end_at)).then_some([start_at, end_at]);
    Ok((geometry, endpoints))
}

/// The start and end point records of the spline record at `offset` on the
/// point records of `sketch`, in metres: the first and last fit points are
/// the record's endpoint indices, every fit point index selects a point
/// record, the curve starts and ends on the endpoint point records, and it
/// passes through every other fit point record within the linear
/// resolution. The reason where one of these fails.
fn fit_point_records(
    payload: &[u8],
    offset: usize,
    sketch: &SketchRecordList,
    spline: &SplineRecord,
) -> Result<[usize; 2], &'static str> {
    let fields = curve_fields(payload, offset).ok_or("the record has no curve fields")?;
    let index = |at: usize| {
        fields
            .checked_add(at)
            .and_then(|at| View::u16_le_at(payload, at))
    };
    let (Some(first), Some(last)) = (index(0), index(2)) else {
        return Err("the record ends inside its endpoint indices");
    };
    if spline.fit.first() != Some(&first) || spline.fit.last() != Some(&last) {
        return Err("the fit points do not start and end at the endpoint indices");
    }
    if spline
        .fit
        .iter()
        .any(|&index| sketch.point(usize::from(index)).is_none())
    {
        return Err("a fit point index lies past the point records");
    }
    let ends = [first, last].map(|index| sketch.point(usize::from(index)));
    let [Some(start_at), Some(end_at)] = ends else {
        return Err("an endpoint index lies past the point records");
    };
    for (at, end) in [(start_at, false), (end_at, true)] {
        let stored = point_coordinates(payload, at)
            .ok_or("an endpoint point record writes no planar coordinates")?;
        let curve_end = spline_end(spline.degree, &spline.knots, &spline.poles, end)
            .ok_or("the knots give the spline no end span")?;
        if (curve_end[0] - stored[0]).hypot(curve_end[1] - stored[1]) > EPS_SPLINE_END_M {
            return Err("the curve ends off its endpoint point records");
        }
    }
    let interior = spline
        .fit
        .split_first()
        .and_then(|(_, rest)| rest.split_last())
        .map(|(_, interior)| interior);
    for &index in interior.into_iter().flatten() {
        let stored = sketch
            .point(usize::from(index))
            .and_then(|at| point_coordinates(payload, at))
            .ok_or("a fit point record writes no planar coordinates")?;
        let near = passes_near(
            spline.degree,
            &spline.knots,
            &spline.poles,
            stored,
            EPS_SPLINE_END_M,
        )
        .ok_or("a point of the spline does not evaluate")?;
        if !near {
            return Err("the curve passes off a fit point record");
        }
    }
    Ok([start_at, end_at])
}

/// How far, in metres, a spline may pass from a fit point record and its
/// ends from its endpoint point records: the linear resolution.
const EPS_SPLINE_END_M: f64 = LINEAR_RESOLUTION_MM / 1000.0;

/// The conflict of the listed curve record at `offset` with a line that a
/// reading other than [`listed_entity`] gave its marker: [`ChordConflict::Unchecked`]
/// for an arc or a spline record and the form conflict for a record whose form
/// [`curve_form`] does not read. `None` when the offset starts no listed
/// curve record or the record states a line. A spline that reads replaces a
/// line that joins its endpoint point records ([`listed_spline`]); the
/// conflict stands for a line that does not.
pub(crate) fn unchecked_record_conflict(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<ChordConflict> {
    let ListedRecord::Curve { .. } = lists.record(offset)? else {
        return None;
    };
    match curve_form(payload, offset) {
        Some(CurveForm::Arc { .. }) => Some(ChordConflict::Unchecked),
        Some(CurveForm::Line { .. }) => None,
        None => unread_form_conflict(payload, lists, offset, classes),
    }
}

/// The conflict of a curve record that [`curve_form`] does not read: `None`
/// when the low half of its sense word is `0` and selector bit 0 is clear,
/// [`ChordConflict::Unchecked`]
/// for a spline that reads, [`ChordConflict::SplineUnread`] for one that does
/// not ([`spline_failure`]), and otherwise by its sense word and selector.
fn unread_form_conflict(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<ChordConflict> {
    let fields = curve_fields(payload, offset)?;
    let Some(sense) = sense_word(payload, offset, fields) else {
        return Some(ChordConflict::LineUnbounded);
    };
    if sense & LINE_TYPE_MASK == 0 {
        return (record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0)
            .then_some(ChordConflict::OpenSelector);
    }
    if spline_record(payload, offset, classes).is_some() {
        return Some(match spline_failure(payload, lists, offset, classes) {
            None => ChordConflict::Unchecked,
            Some(reason) => ChordConflict::SplineUnread(reason),
        });
    }
    if sense != COUNTERCLOCKWISE && sense != CLOCKWISE {
        return Some(ChordConflict::OtherSense(sense));
    }
    Some(
        if record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0 {
            ChordConflict::OpenSelector
        } else {
            ChordConflict::Ellipse
        },
    )
}

/// How an arc record runs from its start point to its end point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcSweep {
    /// Equal endpoint indices: the full circle through the start point.
    Full,
    Counterclockwise,
    Clockwise,
}

/// A circle about `center` through `start`, or the arc about `center` from
/// `start` to `end` in `sweep`, all in metres, mapped by `project`. The arc's
/// end angle is its start angle plus its counterclockwise sweep. The arc's
/// midpoint fixes its side after the mapping, which can mirror.
fn arc_geometry(
    center: [f64; 2],
    start: [f64; 2],
    end: [f64; 2],
    sweep: ArcSweep,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<SketchGeometry> {
    let radius_m = (start[0] - center[0]).hypot(start[1] - center[1]);
    if radius_m <= EPS_ARC_RADIUS_M {
        return None;
    }
    let center_ir = project(center)?;
    let start_ir = project(start)?;
    let radius = Length::new((start_ir.u - center_ir.u).hypot(start_ir.v - center_ir.v))?;
    let (from, to) = match sweep {
        ArcSweep::Full => {
            return SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: center_ir,
                radius,
            })
            .ok();
        }
        ArcSweep::Counterclockwise => (start, end),
        ArcSweep::Clockwise => (end, start),
    };
    let end_radius_m = (end[0] - center[0]).hypot(end[1] - center[1]);
    if (end_radius_m - radius_m).abs() > EPS_ARC_RADIUS_M {
        return None;
    }
    let angle_m = |point: [f64; 2]| (point[1] - center[1]).atan2(point[0] - center[0]);
    let from_angle_m = angle_m(from);
    let sweep_m = (angle_m(to) - from_angle_m).rem_euclid(TAU);
    if sweep_m <= SKETCH_ANGLE_TOLERANCE {
        return None;
    }
    let middle_angle_m = from_angle_m + sweep_m / 2.0;
    let middle = project([
        center[0] + radius_m * middle_angle_m.cos(),
        center[1] + radius_m * middle_angle_m.sin(),
    ])?;
    let (from_ir, to_ir) = (project(from)?, project(to)?);
    let angle = |point: Point2| (point.v - center_ir.v).atan2(point.u - center_ir.u);
    let (from_angle, to_angle, middle_angle) = (angle(from_ir), angle(to_ir), angle(middle));
    let counterclockwise =
        (middle_angle - from_angle).rem_euclid(TAU) < (to_angle - from_angle).rem_euclid(TAU);
    let (from, to) = if counterclockwise {
        (from_ir, to_ir)
    } else {
        (to_ir, from_ir)
    };
    let [start_angle, end_angle] = ccw_range(center_ir, from, to)?;
    SketchGeometry::try_from(SketchGeometryDefinition::Arc {
        center: center_ir,
        radius,
        start_angle,
        end_angle,
    })
    .ok()
}

#[cfg(test)]
mod tests;
