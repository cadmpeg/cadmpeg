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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_cells::{is_identity, locus_at, marker_locus, shorter_head_locus, Locus};
use super::lane_cache::LaneScanCache;
use super::profiles::{DEGENERATE_ARC_PLACEHOLDER, DEGENERATE_LINE_PLACEHOLDER};
use super::SKETCH_ANGLE_TOLERANCE;
use crate::declaration::declaration_at;
use crate::design_read::sketches::{
    EllipseRadii, Helper, SketchGeometry, SketchGeometryDefinition,
};
use crate::layout::{
    profile_line_side_words as side_words, sketch_arc_record as arc,
    sketch_arc_record_legacy as legacy_arc, sketch_line_record as line,
    sketch_line_record_42 as line42, sketch_record_head as head, sketch_record_head_42 as head42,
    sketch_record_head_48 as head48,
};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureInputLane, SketchInputEntity};
use crate::stored::NATIVE_TO_IR;
use crate::word::{class_tag_at, short_class_index, CLASS_TAG_BIT, LONG_TAG_WORD};
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::eval::{nurbs_contains_point, SpanBasis};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::ccw_range;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

const EPS_ARC_RADIUS_M: f64 = 1.0e-9;
/// [`LINEAR_RESOLUTION_MM`] in metres.
const EPS_ARC_CHORD_M: f64 = 1.0e-8;
const EPS_PLANE_OFFSET_M: f64 = 1.0e-9;

/// The f32 `-1` at +13 and +31 of every record head.
const F32_MINUS_ONE: [u8; 4] = [0x00, 0x00, 0x80, 0xbf];
/// The f64 `-1` that follows a curve record's endpoint fields.
const F64_MINUS_ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0xbf];
/// The i32 `-2` that follows an arc's centre index.
const I32_MINUS_TWO: [u8; 4] = [0xfe, 0xff, 0xff, 0xff];
const SKETCH_HEADER_LEN: usize = 14;
const EXTERNAL_FLAG_BEFORE: usize = 10;
// resource-cap: MAX_SKETCH_POINTS = 2
const MAX_SKETCH_POINTS: usize = 1 << 16;
/// Where a record's fields start after a head with its eight zero bytes.
const CURRENT_FIELDS: usize = arc::START;
/// Where a record's fields start in files before `swVersion` 11000.
const LEGACY_FIELDS: usize = legacy_arc::START;
const SELECTOR: usize = head::SELECTOR;
/// The selector bit of a helper record. What the indices of a curve record
/// with this bit set select is open item EV-27.
pub(super) const SELECTOR_OPEN_BIT: u16 = 1;
/// The selector bit of a record that the sketch made. With bit 0 it is the
/// record of a deleted entity, whatever other bits the selector sets.
const SELECTOR_MADE_BIT: u16 = 4;
const SELECTOR_CONSTRUCTION_BIT: u16 = 8;
const STATE: usize = head::STATE;
const STATE_OUTSIDE_PROFILE: u16 = 0;
const ROSTER_SELECTORS: [u16; 2] = [4, 12];
/// The head words a curve record of a sketch's profile can hold in place of
/// the schema version, which no reader reads (open item EV-16).
const UNREAD_HEAD_WORDS: [u16; 3] = [0x0018, 0x0019, 0x001b];
/// Where a curve record's f64 `-1` stands after its fields start.
const MINUS_ONE: usize = arc::MINUS_ONE - arc::START;
const SENSE: usize = arc::SENSE - arc::START;
const LINE_NEXT_SIDE: usize = line::TRAILER - CURRENT_FIELDS;
const LINE_IDENTITY: usize = line::RECORD_ID - CURRENT_FIELDS;
const LINE_SHORT_LEN: usize = LINE_IDENTITY + 2;
const LINE_FULL_LEN: usize = side_words::LEN - CURRENT_FIELDS;
const CENTER: usize = arc::CENTER - arc::START;
/// Where an arc record's four i32 `-2` start after its fields start.
const MINUS_TWO: usize = arc::MINUS_TWO - arc::START;
const ARC_NEXT_SIDE: usize = MINUS_TWO + 4 * I32_MINUS_TWO.len() + 2;
const ARC_IDENTITY: usize = ARC_NEXT_SIDE + 4;
const ARC_FULL_LEN: usize = ARC_IDENTITY + 4;
/// The sense word of a counterclockwise arc.
const COUNTERCLOCKWISE: i32 = 1;
/// The sense word of a clockwise arc.
const CLOCKWISE: i32 = -1;
const LINE_TYPE_MASK: i32 = 0xffff;
/// A point record's coordinate masks: bit 4 set writes two coordinates.
const PLANAR_POINT_MASKS: [u16; 8] = [0x10, 0x12, 0x13, 0x16, 0x1a, 0x1e, 0x1f, TEXT_POINT_MASK];
/// The mask of the two points that a sketch text stands on.
const TEXT_POINT_MASK: u16 = 0x5e;
pub(super) const SPATIAL_POINT_MASKS: [u16; 5] = [0x02, 0x06, 0x0a, 0x0e, 0x0f];
const PLANAR_POINT_TYPE: usize = 18;
const SPATIAL_POINT_TYPE: usize = 26;
const SPLINE_SENSE: i32 = 2;
const STYLE_SPLINE_SENSE: i32 = 0x40;
/// Where the u16 after a spline record's sense word stands after its fields
/// start: u16 `4` in a spline of curve type `2`, `0xffff` in a spline of
/// curve type `1`.
const SPLINE_LIST_MARK: usize = SENSE + 4;
const TYPE_ONE_SPLINE_MARK: u16 = 0xffff;
const SPLINE_POINT_LIST: usize = SENSE + 6;
const CLASS_DECLARATION: [u8; 2] = [0xff, 0xff];
const FIT_POINT_LEN: usize = 10;
/// The two u16 flags and the u32 after a fit-point list.
const FIT_POINT_LIST_TAIL: usize = 8;
/// The two f64 `-1000` after a fit-point list.
const F64_MINUS_THOUSAND: [u8; 8] = [0, 0, 0, 0, 0, 0x40, 0x8f, 0xc0];
/// Where a spline's u32 knot count stands after its second f64 `-1000`.
const SPLINE_KNOT_COUNT: usize = 62;
/// The u32 after the eight zero bytes that follow a spline's second f64
/// `-1000`: `13` where the spline has tangency controls. Bits 1 and 3 are open item DI-5389.
const KNOT_WORDS: [u32; 5] = [1, 9, 11, 13, 15];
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
            || shorter_head_locus(payload, offset).is_none()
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

    fn external(self, payload: &[u8], offset: usize) -> bool {
        offset
            .checked_add(self.pointer)
            .and_then(|at| View::u16_le_at(payload, at))
            .is_some_and(|pointer| pointer != 0)
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CurveForm {
    Line {
        start: usize,
        end: usize,
    },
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SketchRecordList {
    points: Vec<usize>,
    curves: Vec<usize>,
}

impl SketchRecordList {
    pub(super) fn point(&self, index: usize) -> Option<usize> {
        self.points.get(index).copied()
    }

    /// The lines of the sketch that follow the object of a projected line, whose own sketch
    /// records part them from the lines before it. `after` holds the heads after the list.
    fn missing_lines(&self, payload: &[u8], after: &[usize]) -> usize {
        let count = self.curves.first();
        let count = count.and_then(|&first| list_count(payload, first));
        let after = after.iter();
        let projected = after.take_while(|&&head| external_record(payload, head));
        let projected = projected.count();
        if projected == 0 {
            return 0;
        }
        let read = self.curves.len().checked_add(projected);
        let missing = count
            .zip(read)
            .and_then(|(count, read)| count.checked_sub(read));
        missing.unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListedRecord<'a> {
    Point,
    Curve {
        sketch: &'a SketchRecordList,
        later: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordPlace {
    Point,
    FirstCurveList,
    LaterCurveList,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SketchRecordLists {
    lists: Vec<SketchRecordList>,
    records: BTreeMap<usize, (usize, RecordPlace)>,
    fit_checks: RefCell<HashMap<usize, Result<SplineEnds, &'static str>>>,
    unread_heads: Vec<(usize, u16)>,
}

impl SketchRecordLists {
    fn fit_checked(
        &self,
        offset: usize,
        check: impl FnOnce() -> Result<SplineEnds, &'static str>,
    ) -> Result<SplineEnds, &'static str> {
        if let Some(&known) = self.fit_checks.borrow().get(&offset) {
            return known;
        }
        let outcome = check();
        self.fit_checks.borrow_mut().insert(offset, outcome);
        outcome
    }

    pub(crate) fn new(payload: &[u8]) -> Self {
        let heads = record_heads(payload);
        let mut lists: Vec<SketchRecordList> = Vec::new();
        let mut later_curves = Vec::new();
        let mut missing = Vec::new();
        let mut index = 0_usize;
        while index < heads.len() {
            let Some(list) = sketch_at(payload, &heads, index) else {
                if curve_record(payload, heads[index]) {
                    later_curves.push(heads[index]);
                }
                let Some(next_index) = index.checked_add(1_usize) else {
                    break;
                };
                index = next_index;
                continue;
            };
            let Some(next_index) = list
                .points
                .len()
                .checked_add(list.curves.len())
                .and_then(|step| index.checked_add(step))
            else {
                break;
            };
            index = next_index;
            missing.push(list.missing_lines(payload, &heads[index..]));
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
        let mut next = 0_usize;
        for curve in later_curves {
            while lists
                .get(next)
                .and_then(|list| list.points.last())
                .is_some_and(|&last| last < curve)
            {
                owner = Some(next);
                let Some(after) = next.checked_add(1_usize) else {
                    break;
                };
                next = after;
            }
            let mut lines = missing.iter_mut().enumerate().take(next).rev();
            let around = lines.find_map(|(around, lines)| {
                let left = lines.checked_sub(1)?;
                line_record(payload, curve).then_some((around, lines, left))
            });
            if let Some((around, lines, left)) = around {
                *lines = left;
                records.insert(curve, (around, RecordPlace::FirstCurveList));
            } else if let Some(owner) = owner {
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

    pub(crate) fn unread_heads(&self) -> &[(usize, u16)] {
        &self.unread_heads
    }

    pub(super) fn curves_in(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> + '_ {
        self.records
            .range(range)
            .filter(|(_, (_, place))| *place != RecordPlace::Point)
            .map(|(&offset, _)| offset)
    }

    pub(crate) fn is_curve(&self, payload: &[u8], offset: usize) -> bool {
        matches!(
            self.records.get(&offset),
            Some((_, RecordPlace::FirstCurveList | RecordPlace::LaterCurveList))
        ) && curve_record(payload, offset)
    }

    pub(crate) fn is_entity(&self, payload: &[u8], offset: usize) -> bool {
        self.is_curve(payload, offset)
            || (matches!(self.records.get(&offset), Some((_, RecordPlace::Point)))
                && point_record(payload, offset)
                && !external_record(payload, offset))
    }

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

    /// The two point records that the line or arc record at `offset` names by
    /// position in its sketch, `None` for a position past its point records.
    /// Only a record that ends on two different positions names ends here, and
    /// a curve of locus `05 00 01 00` only where both positions hold a record.
    pub(super) fn curve_points(&self, payload: &[u8], offset: usize) -> Option<[Option<usize>; 2]> {
        let ListedRecord::Curve { sketch, .. } = self.record(offset)? else {
            return None;
        };
        let form = curve_form(payload, offset);
        let ends = match form {
            Some(CurveForm::Line { start, end } | CurveForm::Arc { start, end, .. }) => {
                [start, end]
            }
            None => helper_line(payload, offset)?,
        };
        let points = ends.map(|end| sketch.point(end));
        let locus = offset.checked_add(RecordHead::at(payload, offset).locus)?;
        let object_indices = form.is_some()
            && points.contains(&None)
            && locus_at(payload, locus) == Some(Locus::Geometry);
        (ends[0] != ends[1] && !object_indices).then_some(points)
    }

    /// Whether the record at `offset` states a full circle by the positions of
    /// its points in its sketch.
    pub(super) fn states_circle(&self, payload: &[u8], offset: usize) -> bool {
        matches!(self.record(offset), Some(ListedRecord::Curve { .. }))
            && matches!(curve_form(payload, offset),
                Some(CurveForm::Arc { start, end, .. }) if start == end)
    }

    pub(super) fn listed_curve_kind(&self, payload: &[u8], offset: usize) -> Option<FramedCurve> {
        match self.record(offset)? {
            ListedRecord::Curve { .. } => framed_curve(payload, offset).map(|(_, kind)| kind),
            ListedRecord::Point => None,
        }
    }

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

    pub(super) fn list_of(&self, offset: usize) -> Option<usize> {
        self.records.get(&offset).map(|&(list, _)| list)
    }

    pub(super) fn points_of(&self, list_index: usize) -> &[usize] {
        self.lists.get(list_index).map_or(&[], |list| &list.points)
    }

    pub(super) fn curves_of(&self, list_index: usize) -> Vec<usize> {
        self.records
            .iter()
            .filter(|(_, &(list, place))| list == list_index && place != RecordPlace::Point)
            .map(|(&offset, _)| offset)
            .collect()
    }
}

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

pub(crate) fn record_markers(lane: &FeatureInputLane) -> HashSet<&str> {
    entity_markers(lane, &SketchRecordLists::new(&lane.native_payload))
}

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

fn sketch_at(payload: &[u8], heads: &[usize], first: usize) -> Option<SketchRecordList> {
    let head = *heads.get(first)?;
    let count = list_count(payload, head)?;
    let end = first.checked_add(count)?;
    let points = heads.get(first..end)?;
    if !points
        .iter()
        .all(|&point| point_record(payload, point) || external_record(payload, point))
    {
        return None;
    }
    // The words before a projected record among the curves can look like a header.
    if matches!(points, [point] if external_record(payload, *point)) {
        return None;
    }
    let run = heads
        .get(end..)?
        .iter()
        .copied()
        .take_while(|&curve| curve_record(payload, curve) || external_record(payload, curve))
        .collect::<Vec<_>>();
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

/// The line records of the sketch that holds the record at `offset`, in the order in which a line
/// handle counts them. The first run of its curves holds the lines, projected ones among them, and
/// the u32 before the flag and the identifiers of its first record counts them.
pub(crate) fn line_records(payload: &[u8], offset: usize) -> Option<Vec<usize>> {
    let lists = SketchRecordLists::new(payload);
    let list = lists.lists.get(lists.list_of(offset)?)?;
    let first = *list.curves.first()?;
    let count = View::u32_le_at(payload, first.checked_sub(SKETCH_HEADER_LEN)?)?;
    let lines = list.curves.get(..usize::try_from(count).ok()?)?;
    let line = |&record: &usize| {
        external_record(payload, record)
            || matches!(framed_curve(payload, record), Some((_, FramedCurve::Line)))
    };
    lines.iter().all(line).then(|| lines.to_vec())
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
    let marks = record_marks(payload);
    marks
        .filter(|&offset| record_head(payload, offset))
        .collect()
}

fn record_marks(payload: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let marks = memchr::memchr_iter(0xff, payload);
    marks
        .filter(|&offset| offset.checked_add(1_usize).and_then(|at| payload.get(at)) == Some(&0xff))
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

fn unread_head_records(payload: &[u8]) -> Vec<(usize, u16)> {
    let word = |offset| Some((offset, unread_head_record(payload, offset)?));
    record_marks(payload).filter_map(word).collect()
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
        && marker_locus(payload, offset).is_some()
        && at(arc::MINUS_ONE, 8) == Some(&F64_MINUS_ONE[..]))
    .then_some(word)
}

/// Where the object pointer of the external record at `offset` stands. `None` for a record of the
/// sketch itself.
pub(super) fn external_pointer(payload: &[u8], offset: usize) -> Option<usize> {
    let head = RecordHead::at(payload, offset);
    head.external(payload, offset)
        .then(|| offset.checked_add(head.pointer))
        .flatten()
}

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
/// and the u16 curve type. A spline can write another f64.
fn curve_fields(payload: &[u8], offset: usize) -> Option<usize> {
    field_starts(payload, offset)
        .into_iter()
        .flatten()
        .find(|&fields| {
            fields
                .checked_add(MINUS_ONE)
                .and_then(|minus_one| payload.get(minus_one..minus_one.checked_add(8)?))
                == Some(&F64_MINUS_ONE[..])
                || spline_fields(payload, fields) == Some(true)
        })
}

/// Whether the curve fields at `fields` are those of a spline with a list of its fit points: a
/// positive f64, the curve type, u16 `4`, and a class declaration or a class reference.
fn spline_fields(payload: &[u8], fields: usize) -> Option<bool> {
    let value = View::f64_le_at(payload, fields.checked_add(MINUS_ONE)?)?;
    let sense = View::i32_le_at(payload, fields.checked_add(SENSE)?)?;
    let list = fit_point_list(payload, fields)?;
    Some(value.is_normal() && value > 0.0 && sense == SPLINE_SENSE && list)
}

/// Whether u16 `4` and a class declaration or a class reference follow the curve type of the curve
/// fields at `fields`.
fn fit_point_list(payload: &[u8], fields: usize) -> Option<bool> {
    let u16_at = |field: usize| View::u16_le_at(payload, fields.checked_add(field)?);
    let list = u16_at(SPLINE_POINT_LIST)?;
    let list = list & CLASS_TAG_BIT != 0 || list == LONG_TAG_WORD;
    Some(u16_at(SPLINE_LIST_MARK)? == SPLINE_MARK && list)
}

/// Whether the record at `offset` is a spline with a positive value in place of the f64 `-1`.
fn valued_spline(payload: &[u8], offset: usize) -> bool {
    let fields = curve_fields(payload, offset);
    fields.and_then(|fields| spline_fields(payload, fields)) == Some(true)
}

/// The u16 after the curve type of a spline.
const SPLINE_MARK: u16 = 4;

pub(super) fn point_record(payload: &[u8], offset: usize) -> bool {
    point_fields(payload, offset).is_some() && curve_fields(payload, offset).is_none()
}

pub(super) fn curve_record(payload: &[u8], offset: usize) -> bool {
    curve_fields(payload, offset).is_some()
}

/// Whether four i32 `-2` follow the centre index of the arc fields that start
/// at `fields`.
fn arc_tail(payload: &[u8], fields: usize) -> bool {
    const TAIL_LEN: usize = 4 * I32_MINUS_TWO.len();
    fields
        .checked_add(MINUS_TWO)
        .and_then(|tail| payload.get(tail..tail.checked_add(TAIL_LEN)?))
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
/// u16 `0`, and `None` elsewhere. A record of curve type `0` with a list of fit
/// points is a spline, and has the sense word of one.
fn sense_word(payload: &[u8], offset: usize, fields: usize) -> Option<i32> {
    let sense = View::i32_le_at(payload, fields.checked_add(SENSE)?)?;
    if sense == 0 && fit_point_list(payload, fields)? {
        return Some(SPLINE_SENSE);
    }
    let class = View::u16_le_at(payload, fields.checked_add(SENSE)?)?;
    if RecordHead::at(payload, offset).form != HeadForm::Head42
        || (matches!(sense, COUNTERCLOCKWISE | CLOCKWISE) && arc_tail(payload, fields))
        || class & CLASS_TAG_BIT != 0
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FramedCurve {
    Line,
    Circle,
    Arc,
}

/// The kind of the curve record at `offset` in a layout of [`kind_layout`]
/// with a roster selector: a low sense half of `0` is a line; sense `1` or
/// `-1` is an arc when four i32 `-2` follow the centre index.
fn framed_curve(payload: &[u8], offset: usize) -> Option<(usize, FramedCurve)> {
    let fields = curve_fields(payload, offset)?;
    if !kind_layout(payload, offset, fields) {
        return None;
    }
    if !ROSTER_SELECTORS.contains(&record_selector(payload, offset)?) {
        return helper_line(payload, offset).map(|_| (fields, FramedCurve::Line));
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

fn line_record(payload: &[u8], offset: usize) -> bool {
    matches!(framed_curve(payload, offset), Some((_, FramedCurve::Line)))
}

/// The two endpoint indices of the line record at `offset` whose selector
/// is that of a helper ([`helper_curve_selector`]) and whose u32 at +17 is `0`, the value of a point. A shorter head has another
/// value there.
fn helper_line(payload: &[u8], offset: usize) -> Option<[usize; 2]> {
    if RecordHead::at(payload, offset).form != HeadForm::Head64 {
        return None;
    }
    let fields = curve_fields(payload, offset)?;
    let selector = record_selector(payload, offset)?;
    let open = helper_curve_selector(selector);
    let line = sense_word(payload, offset, fields)? & LINE_TYPE_MASK == 0;
    let valueless =
        View::u32_le_at(payload, offset.checked_add(kind_offset(payload, offset))?)? == 0;
    let start = usize::from(View::u16_le_at(payload, fields)?);
    let end = usize::from(View::u16_le_at(payload, fields.checked_add(2)?)?);
    (open && line && valueless && start != end).then_some([start, end])
}

/// The point records of the line of [`helper_line`] at `offset`, by position in
/// `sketch`, where a curve whose selector has bit 0 clear ends on each one.
fn helper_line_ends(
    payload: &[u8],
    sketch: &SketchRecordList,
    offset: usize,
) -> Option<[usize; 2]> {
    let ends = helper_line(payload, offset)?;
    let curves = sketch.curves.iter();
    let forms = curves.filter_map(|&curve| curve_form(payload, curve));
    let met = forms.flat_map(|form| match form {
        CurveForm::Line { start, end } | CurveForm::Arc { start, end, .. } => [start, end],
    });
    let met = met.collect::<HashSet<_>>();
    if !ends.iter().all(|end| met.contains(end)) {
        return None;
    }
    let [start, end] = ends;
    Some([sketch.point(start)?, sketch.point(end)?])
}

/// The form of the curve record at `offset`, in either head layout, when its
/// selector has bit 0 clear: a line when the low half of its sense word is
/// `0` and its endpoint indices differ, and an arc when the word is `1` or `-1`
/// and four i32 `-2` follow the centre index.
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
        if !arc_tail(payload, fields) {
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

const CHAIN_IDENTIFIER: usize = 8;

/// The chain identifier of the curve record at `offset`, by which a
/// `moSketchChain_c` names it. `None` for a record that is no curve.
pub(crate) fn chain_identifier(payload: &[u8], offset: u64) -> Option<u32> {
    let offset = usize::try_from(offset).ok()?;
    curve_fields(payload, offset)?;
    View::u32_le_at(payload, offset.checked_sub(CHAIN_IDENTIFIER)?)
}

/// The form of a curve record of a spatial sketch that is no line.
#[derive(Debug, PartialEq)]
pub(super) enum SpatialForm {
    Spline(SpatialSpline),
    /// The four indices and the sense of [`spatial_arc`].
    Arc([usize; 4], bool),
}

/// The form of the curve record at `offset` of a spatial sketch. A spline can have
/// the curve type of an arc, so the record is an arc only where it is no spline.
pub(super) fn spatial_form(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
) -> Option<SpatialForm> {
    if let Some(spline) = spatial_spline(payload, lists, offset, None) {
        return Some(SpatialForm::Spline(spline));
    }
    let (points, reversed) = spatial_arc(payload, offset)?;
    Some(SpatialForm::Arc(points, reversed))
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
    let points = [
        index(0)?,
        index(2)?,
        index(CENTER)?,
        index(CENTER.checked_add(2_usize)?)?,
    ];
    Some((points, sense == CLOCKWISE))
}

pub(super) const CURVE_RECORD_NOT_LISTED: &str = "sketch-curve-record-not-listed";

pub(super) const CURVE_RECORD_OUTSIDE_ITS_LIST: &str = "sketch-curve-record-outside-its-list";

pub(super) const ARC_POINTS_DO_NOT_DEFINE_CIRCLE: &str = "arc-points-do-not-define-circle";

const SELECTOR_BIT_0_UNRESOLVED: &str = "curve-index-selector-bit-0-unresolved";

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
    let open = !external_record(payload, offset)
        && record_selector(payload, offset)
            .is_some_and(|selector| selector & SELECTOR_OPEN_BIT != 0);
    let indices = match curve_form(payload, offset) {
        Some(CurveForm::Line { start, end }) => [start, end, end],
        Some(CurveForm::Arc {
            start, end, center, ..
        }) => [start, end, center],
        None => match helper_line(payload, offset) {
            Some([start, end]) => [start, end, end],
            None if open => return SELECTOR_BIT_0_UNRESOLVED,
            None => return "curve-form-unread",
        },
    };
    for index in indices {
        let Some(point) = sketch.point(index) else {
            return "point-record-index-out-of-range";
        };
        if point_coordinates(payload, point).is_none() {
            return "point-record-coordinates-unread";
        }
    }
    if open {
        return SELECTOR_BIT_0_UNRESOLVED;
    }
    match listed_entity(
        payload,
        lists,
        offset,
        &|_| true,
        &|[u, v]| Some(Point2::new(u, v)),
        ChordTest::Required,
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
            (Some(0), Some(identity)) => is_identity(identity),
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

pub(super) fn record_selector(payload: &[u8], offset: usize) -> Option<u16> {
    RecordHead::at(payload, offset).selector(payload, offset)
}

/// Why the record at `offset` is no entity of its sketch: a text's record;
/// a point record whose selector has bit 0 set, listed or after a 48-byte or
/// 42-byte head, where every such record is a marker; a listed point of a text;
/// a line, arc or circle record ([`line_or_arc_record`]), listed or after those heads, whose
/// selector has bit 0 set and no bit but 0, 2 and 3, or is `0`, or whose selector is the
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
    let open_kind = if deleted_selector(selector) || selector == 0 {
        Helper::Deleted
    } else {
        Helper::Stated
    };
    if curve_fields(payload, offset).is_some() {
        let listed = shorter_head_record(payload, offset) || lists.record(offset).is_some();
        let helper_form =
            line_or_arc_record(payload, offset) || spline_without_points(payload, offset);
        let open_helper = helper_curve_selector(selector) && helper_form && listed;
        let construction_helper =
            selector == SELECTOR_CONSTRUCTION_BIT && line_or_arc_record(payload, offset);
        let construction = construction_helper.then_some(Helper::Stated);
        return open_helper.then_some(open_kind).or(construction);
    }
    if open && point_fields(payload, offset).is_some() && shorter_head_record(payload, offset) {
        return Some(open_kind);
    }
    lists.record(offset)?;
    let (_, mask) = point_fields(payload, offset)?;
    if open || mask == TEXT_POINT_MASK {
        return Some(if open { open_kind } else { Helper::Stated });
    }
    match point_type(payload, offset)? {
        2 | 19 => Some(Helper::Stated),
        kind @ (6 | 8) => Some(Helper::PointType(kind)),
        0 if selector == 0 => Some(Helper::SelectorZero),
        _ => None,
    }
}

/// Whether a record of `selector` is that of a deleted entity.
fn deleted_selector(selector: u16) -> bool {
    let bits = SELECTOR_OPEN_BIT | SELECTOR_MADE_BIT;
    selector & bits == bits
}

/// Whether a line, arc or circle record of `selector` is a helper: the record of a
/// deleted entity, one of selector `1` or `9`, or one of selector `0`, a copy that
/// a pattern leaves out.
fn helper_curve_selector(selector: u16) -> bool {
    selector == 0
        || deleted_selector(selector)
        || selector & !SELECTOR_CONSTRUCTION_BIT == SELECTOR_OPEN_BIT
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

fn text_record(payload: &[u8], offset: usize, classes: Option<&HashMap<u16, String>>) -> bool {
    let text = || -> Option<bool> {
        let at = curve_fields(payload, offset)?.checked_add(SENSE)?;
        if payload.get(at..at.checked_add(2)?)? == CLASS_DECLARATION {
            return Some(declaration_at(payload, at)?.name.as_bytes() == TEXT_CLASS);
        }
        let tag = View::u16_le_at(payload, at)?;
        Some(classes?.get(&short_class_index(tag)?)?.as_bytes() == TEXT_CLASS)
    };
    text().unwrap_or(false)
}

const TEXT_CLASS: &[u8] = b"moDimText_c";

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

#[derive(Debug, Clone, PartialEq)]
struct SplineRecord<const N: usize = 2> {
    degree: u32,
    knots: Vec<f64>,
    /// In metres, in the sketch plane or in the space of a spatial sketch.
    poles: Vec<[f64; N]>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeOneList {
    /// A null pointer, a class declaration of `cptsSplineList_c` or
    /// `modifSplineList_c`, or a class reference that resolves to one of
    /// those names.
    Spline,
    Unresolved,
    /// A class reference that resolves to another class, a mark that is not
    /// `0xffff`, or a point list the record does not lay out.
    Other,
}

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
            let name = declaration_at(payload, list)?.name.as_bytes();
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
        let Some((index, _)) = class_tag_at(payload, list) else {
            return Some(TypeOneList::Other);
        };
        Some(
            match classes.and_then(|classes| classes.get(&u16::try_from(index).ok()?)) {
                Some(name) if SPLINE_LIST_CLASSES.contains(&name.as_bytes()) => TypeOneList::Spline,
                Some(_) => TypeOneList::Other,
                None => TypeOneList::Unresolved,
            },
        )
    };
    state().unwrap_or(TypeOneList::Other)
}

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

const SPLINE_LIST_CLASSES: [&[u8]; 2] = [b"cptsSplineList_c", b"modifSplineList_c"];

fn read_spline(payload: &[u8], fields: usize) -> Result<SplineRecord, &'static str> {
    let spline = read_spatial_spline(payload, fields)?;
    let poles = spline.poles.into_iter().map(|[x, y, z]| {
        if z.abs() > EPS_PLANE_OFFSET_M {
            return Err("a control point lies off the sketch plane");
        }
        Ok([x, y])
    });
    Ok(SplineRecord {
        degree: spline.degree,
        knots: spline.knots,
        poles: poles.collect::<Result<_, _>>()?,
        fit: spline.fit,
    })
}

/// The point record indices of the list of the spline whose fields start at `fields`, and where the
/// bytes after its two f64 `-1000` start.
fn spline_points(payload: &[u8], fields: usize) -> Result<(Vec<u16>, usize), &'static str> {
    let u16_at = |at: usize| View::u16_le_at(payload, at).ok_or(TRUNCATED);
    let add = |at: usize, len: usize| at.checked_add(len).ok_or(TRUNCATED);
    let bytes = |at: usize, len: usize| payload.get(at..add(at, len)?).ok_or(TRUNCATED);
    let mut at = add(fields, SPLINE_POINT_LIST)?;
    if bytes(at, 2)? == CLASS_DECLARATION {
        at = declaration_at(payload, at)
            .and_then(|found| found.body())
            .ok_or("malformed fit-point list class declaration")?;
    } else {
        let tag = class_tag_at(payload, at);
        let (_, end) = tag.ok_or("no fit-point list object follows the curve type")?;
        at = end;
    }
    let fit_points = usize::from(u16_at(at)?);
    at = add(at, 2)?;
    let mut fit = Vec::new();
    for _ in 0..fit_points {
        let tag = class_tag_at(payload, at).map(|(_, slot)| slot);
        let slot = tag.filter(|slot| {
            slot.checked_add(2_usize)
                .and_then(|at| View::i32_le_at(payload, at))
                == Some(-1)
        });
        let slot = slot.ok_or("a fit point is no handle reference")?;
        fit.push(u16_at(slot)?);
        at = add(slot, FIT_POINT_LEN)?;
    }
    at = add(at, FIT_POINT_LIST_TAIL)?;
    for _ in 0..2 {
        if bytes(at, 8)? != F64_MINUS_THOUSAND {
            return Err("no two f64 -1000 follow the fit-point list");
        }
        at = add(at, 8)?;
    }
    Ok((fit, at))
}

const TRUNCATED: &str = "the record ends inside its spline";

/// The point record indices of a spline that stores its fit points and no curve: after its two f64
/// `-1000`, the word before the knots and the knot count are zero.
fn fit_points_only(payload: &[u8], fields: usize) -> Option<Vec<u16>> {
    let (fit, at) = spline_points(payload, fields).ok()?;
    let word = at.checked_add(8)?;
    let knots = at.checked_add(SPLINE_KNOT_COUNT)?;
    let empty = payload.get(at..word)? == [0; 8]
        && View::u32_le_at(payload, word)? == 0
        && View::u32_le_at(payload, knots)? == 0;
    (empty && fit.len() >= 2).then_some(fit)
}

/// Whether the curve record at `offset` is a spline with a null pointer in place of its fit-point
/// list: it states no curve.
fn spline_without_points(payload: &[u8], offset: usize) -> bool {
    let state = || {
        let fields = curve_fields(payload, offset)?;
        let type_one = match sense_word(payload, offset, fields)? {
            SPLINE_SENSE => false,
            COUNTERCLOCKWISE => true,
            _ => return None,
        };
        let mark = View::u16_le_at(payload, fields.checked_add(SPLINE_LIST_MARK)?)?;
        let list = fields.checked_add(SPLINE_POINT_LIST)?;
        let values = list.checked_add(2)?.checked_add(FIT_POINT_LIST_TAIL)?;
        let value = |at: usize| payload.get(at..at.checked_add(8)?);
        let unset = value(values)? == F64_MINUS_THOUSAND
            && value(values.checked_add(8)?)? == F64_MINUS_THOUSAND;
        let marked = !type_one || mark == TYPE_ONE_SPLINE_MARK;
        Some(marked && unset && View::u16_le_at(payload, list)? == 0)
    };
    state().unwrap_or(false)
}

fn read_spatial_spline(payload: &[u8], fields: usize) -> Result<SplineRecord<3>, &'static str> {
    let u32_at = |at: usize| {
        View::u32_le_at(payload, at)
            .and_then(|count| usize::try_from(count).ok())
            .ok_or(TRUNCATED)
    };
    let f64_at = |at: usize| View::f64_le_at(payload, at).ok_or(TRUNCATED);
    let add = |at: usize, len: usize| at.checked_add(len).ok_or(TRUNCATED);
    let bytes = |at: usize, len: usize| payload.get(at..add(at, len)?).ok_or(TRUNCATED);
    let (fit, mut at) = spline_points(payload, fields)?;
    let word = View::u32_le_at(payload, add(at, 8)?).ok_or(TRUNCATED)?;
    if bytes(at, 8)? != [0; 8] || !KNOT_WORDS.contains(&word) {
        return Err("no eight zero bytes and u32 1, 9, 11, 13 or 15 follow the two f64 -1000");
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
        poles.push([x?, y?, z?]);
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
    if domain.is_none_or(|[low, high]| low.partial_cmp(&high) != Some(std::cmp::Ordering::Less)) {
        return Err("the knots give the spline an empty domain");
    }
    Ok(SplineRecord {
        degree,
        knots,
        poles,
        fit,
    })
}

/// Whether the spline passes within [`EPS_SPLINE_END_M`] of `point`. `None`
/// where a span does not evaluate or its search does not settle.
fn passes_near<const N: usize>(spline: &SplineRecord<N>, point: [f64; N]) -> Option<bool> {
    let degree = usize::try_from(spline.degree).ok()?;
    let mut near = Some(false);
    for (first, poles) in spline.poles.windows(degree.checked_add(1)?).enumerate() {
        let knots = spline
            .knots
            .get(first..)?
            .get(..2_usize.checked_mul(poles.len())?)?;
        if knots[degree] >= knots[poles.len()] {
            continue;
        }
        let pole = |index: usize| poles.get(index).copied();
        let (degree, count) = (spline.degree, poles.len());
        match nurbs_contains_point(degree, knots, count, pole, None, point, EPS_SPLINE_END_M) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => near = None,
        }
    }
    near
}

/// The losses of the curve records that the lists of each lane leave unread or
/// read under an assumption.
pub(crate) fn report_unread_records<'map>(
    lanes: &[FeatureInputLane],
    cache: &LaneScanCache<'_>,
    classes: &impl Fn(&str) -> Option<&'map HashMap<u16, String>>,
    losses: &mut Vec<LossNote>,
) {
    for lane in lanes {
        let Some(cached) = cache.get(lane) else {
            continue;
        };
        let (payload, lists, classes) = (
            &lane.native_payload,
            cached.record_lists(),
            classes(&lane.id),
        );
        for offset in lists.curves_in(0..usize::MAX) {
            if deleted_spline(payload, offset) {
                continue;
            }
            if let Some(reason) = spline_failure(payload, lists, offset, classes) {
                losses.push(SldprtLossCode::SketchSplineRecordUnread.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline that gives no sketch curve: {reason}",
                    lane.id
                )));
            }
            if valued_spline(payload, offset) {
                losses.push(SldprtLossCode::SketchSplineValueAssumed.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline with a positive value in place of -1 before its curve type; the decoder assumes that the value does not change the curve",
                    lane.id
                )));
            }
            if near_end(payload, lists, offset, classes) {
                losses.push(SldprtLossCode::SketchSplineEndAssumed.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline that ends inside a longer curve, at a point record that stands off the curve; the decoder ends it at the nearest place on the curve",
                    lane.id
                )));
            }
            if assumed_spline_list(payload, offset, classes) {
                losses.push(SldprtLossCode::SketchSplineListClassAssumed.note(format!(
                    "Sketch curve record at {offset} of lane {} states a spline whose point list is a class reference the lane's class map does not resolve; the decoder reads it as a spline list",
                    lane.id
                )));
            }
        }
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
        let offsets = NamedCount::of(heads.iter().map(|(offset, _)| offset));
        losses.push(SldprtLossCode::SketchRecordHeadUnread.note(format!(
            "{} sketch curve records of lane {} head {words}; the curves they state join no sketch curve, at {offsets}",
            offsets.count(),
            lane.id
        )));
    }
}

/// Whether the curve record at `offset` is a style spline.
fn style_spline(payload: &[u8], offset: usize) -> bool {
    let sense =
        curve_fields(payload, offset).and_then(|fields| sense_word(payload, offset, fields));
    sense == Some(STYLE_SPLINE_SENSE)
}

/// The zero bytes and the u16 `1` after the f64 `-1000` of a style spline without knots.
const STYLE_SPLINE_ZEROS: usize = 60;

/// The style spline at `offset`, the Bézier curve of the point records in its list, with the
/// point records at its ends.
fn read_style_spline(
    payload: &[u8],
    sketch: &SketchRecordList,
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Result<(SketchGeometry, Option<[usize; 2]>), &'static str> {
    let fields = curve_fields(payload, offset).ok_or("the record has no curve fields")?;
    let (list, at) = spline_points(payload, fields)?;
    let form = payload
        .get(at..)
        .and_then(|rest| rest.split_at_checked(STYLE_SPLINE_ZEROS));
    if form.is_none_or(|(zeros, rest)| {
        !zeros.iter().all(|byte| *byte == 0) || !rest.starts_with(&[1, 0])
    }) {
        return Err("no 60 zero bytes and u16 1 follow the control points of a style spline");
    }
    let records = list.iter().map(|&index| sketch.point(usize::from(index)));
    let records = records
        .collect::<Option<Vec<_>>>()
        .ok_or("a control point index lies past the point records")?;
    let points = records
        .iter()
        .map(|&at| project(point_coordinates(payload, at)?));
    let points = points
        .collect::<Option<Vec<_>>>()
        .ok_or("a control point record writes no coordinates")?;
    let count = points.len();
    let degree = count
        .checked_sub(1)
        .and_then(|degree| u32::try_from(degree).ok());
    let degree = degree.filter(|degree| *degree != 0);
    let degree = degree.ok_or("a style spline has one control point")?;
    let knots = [0.0, 1.0]
        .into_iter()
        .flat_map(|knot| std::iter::repeat_n(knot, count));
    let poles = PcurveNurbsPoles::Polynomial { points };
    let curve = PcurveNurbs::new(degree, knots.collect::<Vec<_>>(), poles, false)
        .map_err(|_| "the control points form no Bézier curve")?;
    let ends = records.first().zip(records.last());
    let ends = ends.map(|(start, end)| [*start, *end]);
    Ok((SketchGeometry::nurbs(curve), ends))
}

/// Whether the record at `offset` is that of a deleted spline without a fit-point list, which
/// states no curve.
fn deleted_spline(payload: &[u8], offset: usize) -> bool {
    let bits = SELECTOR_OPEN_BIT | SELECTOR_MADE_BIT;
    let deleted = record_selector(payload, offset).is_some_and(|selector| selector & bits == bits);
    let empty = || {
        let fields = curve_fields(payload, offset)?;
        let list = View::u16_le_at(payload, fields.checked_add(SPLINE_POINT_LIST)?)?;
        let sense = sense_word(payload, offset, fields)?;
        Some(matches!(sense, SPLINE_SENSE | COUNTERCLOCKWISE | STYLE_SPLINE_SENSE) && list == 0)
    };
    deleted && empty() == Some(true)
}

fn spline_failure(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<&'static str> {
    if let Some(spatial) = spatial_spline(payload, lists, offset, classes) {
        return spatial.err().map(|(reason, _)| reason);
    }
    let metres = |[u, v]: [f64; 2]| Some(Point2::new(u, v));
    if let (true, Some(ListedRecord::Curve { sketch, .. })) =
        (style_spline(payload, offset), lists.record(offset))
    {
        return read_style_spline(payload, sketch, offset, &metres).err();
    }
    let spline = spline_record(payload, offset, classes)?;
    let ListedRecord::Curve { sketch, .. } = lists.record(offset)? else {
        return spline.err();
    };
    if let Some(read) = interpolated(payload, sketch, offset, &metres) {
        return read.err();
    }
    match read_spline_entity(payload, lists, offset, spline, &|_| true, &metres) {
        Err(ChordConflict::SplineUnread(reason)) => Some(reason),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ListedEntity {
    pub(super) geometry: SketchGeometry,
    pub(super) endpoints: Option<[usize; 2]>,
    pub(super) center: Option<usize>,
    pub(super) construction: Option<bool>,
    pub(super) outside_profile: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChordConflict {
    PointUnread,
    NoArc,
    MissesChord,
    /// The record has a line or arc sense and selector bit 0 set (open item
    /// EV-27).
    OpenSelector,
    /// The record has sense `1` or `-1`, no four i32 `-2` after its centre
    /// index and no spline list: an ellipse.
    Ellipse,
    OtherSense(i32),
    SplineUnread(&'static str),
    /// The record is a line of the 42-byte head whose 68 bytes no record,
    /// curve list header or closing zero bytes follow.
    LineUnbounded,
    Unchecked,
}

impl std::fmt::Display for ChordConflict {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChordTest {
    Required,
    Waived,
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
/// the projection, unless `chord` waives that test; and a form [`curve_form`] does not read.
pub(super) fn listed_entity(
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
    if style_spline(payload, offset) {
        return match read_style_spline(payload, sketch, offset, project) {
            Ok((geometry, ends)) => entity(
                geometry,
                ends.filter(|ends| ends.iter().all(|&at| owns(at))),
                None,
            ),
            Err(reason) => Some(Err(ChordConflict::SplineUnread(reason))),
        };
    }
    if let Some(spline) = spline_record(payload, offset, classes) {
        if let Some(read) = interpolated(payload, sketch, offset, project) {
            return match read {
                Ok((geometry, ends)) => entity(
                    geometry,
                    Some(ends).filter(|ends| ends.iter().all(|&at| owns(at))),
                    None,
                ),
                Err(reason) => Some(Err(ChordConflict::SplineUnread(reason))),
            };
        }
        return match read_spline_entity(payload, lists, offset, spline, owns, project) {
            Ok((geometry, endpoints)) => entity(geometry, endpoints, None),
            Err(conflict) => Some(Err(conflict)),
        };
    }
    let line = |start: usize, end: usize| {
        if !owns(start) || !owns(end) {
            return None;
        }
        let ends = [start, end].map(|at| project(point_coordinates(payload, at)?));
        let [Some(first), Some(last)] = ends else {
            return None;
        };
        let geometry = if first == last {
            SketchGeometry::native(cadmpeg_core::nonblank_const!(DEGENERATE_LINE_PLACEHOLDER))
        } else {
            let line = SketchGeometryDefinition::Line {
                start: first,
                end: last,
            };
            SketchGeometry::try_from(line).ok()?
        };
        entity(geometry, Some([start, end]), None)
    };
    let (start, end, center, counterclockwise) = match curve_form(payload, offset) {
        None => {
            if let Some([start, end]) = helper_line_ends(payload, sketch, offset) {
                return line(start, end);
            }
            if let Some(ellipse) = ellipse_record(payload, sketch, offset, owns, project) {
                return entity(ellipse.geometry, ellipse.ends, Some(ellipse.center));
            }
            return unread_form_conflict(payload, lists, offset, classes).map(Err);
        }
        Some(CurveForm::Line { start, end }) => {
            return line(sketch.point(start)?, sketch.point(end)?);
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
    let apart =
        |point: [f64; 2]| (point[0] - center_m[0]).hypot(point[1] - center_m[1]) > EPS_ARC_RADIUS_M;
    if !apart(start_m) && !apart(end_m) {
        return entity(
            SketchGeometry::native(cadmpeg_core::nonblank_const!(DEGENERATE_ARC_PLACEHOLDER)),
            (start != end).then_some([start_at, end_at]),
            Some(center_at),
        );
    }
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
    let Some([first, last]) = arc.ends() else {
        return Some(Err(ChordConflict::NoArc));
    };
    let near = |left: Point2, right: Point2| {
        (left.u - right.u).hypot(left.v - right.v) <= LINEAR_RESOLUTION_MM
    };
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
    if selector & SELECTOR_OPEN_BIT != 0 {
        return Ok((SketchGeometry::nurbs(curve), None));
    }
    let SplineEnds {
        records: [start_at, end_at],
        range,
        ..
    } = lists
        .fit_checked(offset, || {
            let place = |at| point_coordinates(payload, at);
            fit_point_records(payload, offset, sketch, &spline, place)
        })
        .map_err(unread)?;
    let curve = match range {
        Some(range) => curve.restricted(range, 0.0).map_err(|_| unread(NO_PART))?,
        None => curve,
    };
    let geometry = SketchGeometry::nurbs(curve);
    let endpoints = (owns(start_at) && owns(end_at)).then_some([start_at, end_at]);
    Ok((geometry, endpoints))
}

/// The spline of the record at `offset` that stores its fit points and no curve, with the point
/// records of its first and its last fit point. `None` where the record stores a curve, or where its
/// selector has bit 0 set.
fn interpolated(
    payload: &[u8],
    sketch: &SketchRecordList,
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<Result<(SketchGeometry, [usize; 2]), &'static str>> {
    let fit = fit_points_only(payload, curve_fields(payload, offset)?)?;
    if record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0 {
        return None;
    }
    let read = || {
        let records = fit.iter().map(|&index| sketch.point(usize::from(index)));
        let records = records.collect::<Option<Vec<_>>>()?;
        let ends = [*records.first()?, *records.last()?];
        let places = records
            .into_iter()
            .map(|at| project(point_coordinates(payload, at)?));
        let fit = places.collect::<Option<Vec<_>>>()?;
        let spline = SketchGeometryDefinition::Interpolated { fit };
        Some((SketchGeometry::try_from(spline).ok()?, ends))
    };
    Some(read().ok_or("a fit point record writes no coordinates"))
}

/// The curve of a spatial spline record, or the reason why it does not read, with the point records
/// of its ends.
type SpatialSpline = Result<(NurbsCurve, [usize; 2]), (&'static str, [usize; 2])>;

/// The curve of a spatial sketch that the spline record at `offset` states, in
/// millimetres, and the point records of its ends. `None` where the record
/// states no spline or its ends are no spatial points; the reason and the ends
/// where the spline does not read.
pub(super) fn spatial_spline(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> Option<SpatialSpline> {
    let fields = curve_fields(payload, offset)?;
    match sense_word(payload, offset, fields)? {
        SPLINE_SENSE => {}
        COUNTERCLOCKWISE if type_one_spline(payload, fields, classes) => {}
        _ => return None,
    }
    let ListedRecord::Curve { sketch, .. } = lists.record(offset)? else {
        return None;
    };
    if record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0 {
        return None;
    }
    let place = |at: usize| {
        let at = spatial_coordinates_at(payload, at)?;
        View::finite_f64s_le_at::<3>(payload, at)
    };
    let end = |field: usize| {
        let index = View::u16_le_at(payload, fields.checked_add(field)?)?;
        let at = sketch.point(usize::from(index))?;
        place(at).map(|_| at)
    };
    let ends = [end(0)?, end(2)?];
    let read = || {
        let spline = read_spatial_spline(payload, fields)?;
        let SplineEnds { records, range, .. } =
            fit_point_records(payload, offset, sketch, &spline, place)?;
        let points = spline.poles.iter().map(|pole| {
            let [x, y, z] = pole.map(|value| value * NATIVE_TO_IR);
            Point3::new(x, y, z)
        });
        let points = points.collect();
        let poles = NurbsPoles3::Polynomial { points };
        let curve = NurbsCurve::new(spline.degree, spline.knots, poles, false)
            .map_err(|_| "the knots and control points form no NURBS curve")?;
        let curve = match range {
            Some(range) => curve.restricted(range, 0.0).map_err(|_| NO_PART)?,
            None => curve,
        };
        Ok((curve, records))
    };
    Some(read().map_err(|reason| (reason, ends)))
}

fn fit_point_records<const N: usize>(
    payload: &[u8],
    offset: usize,
    sketch: &SketchRecordList,
    spline: &SplineRecord<N>,
    place: impl Fn(usize) -> Option<[f64; N]>,
) -> Result<SplineEnds, &'static str> {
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
    let count = spline.poles.len();
    let knots = spline.knots.len();
    let span = knots
        .checked_sub(count)
        .ok_or("the knots give the spline no end span")?;
    let degree = span
        .checked_sub(1)
        .ok_or("the knots give the spline no end span")?;
    [count, span]
        .into_iter()
        .try_fold(spline.fit.len(), usize::checked_mul)
        .filter(|work| *work <= MAX_FIT_POINT_WORK)
        .ok_or("it has too many fit points for a spline of its length")?;
    let mut trimmed = false;
    let mut places = Vec::new();
    for (at, end) in [(start_at, degree), (end_at, count)] {
        let stored = place(at).ok_or("an endpoint point record writes no coordinates")?;
        places.push(stored);
        let knot = spline.knots.get(end).copied();
        let curve_end = knot
            .and_then(|knot| SpanBasis::at(&spline.knots, count, knot))
            .and_then(|basis| basis.blend(|index| spline.poles.get(index).copied()))
            .ok_or("the knots give the spline no end span")?;
        let gap = distance(curve_end, stored);
        trimmed |= gap.is_nan() || gap > EPS_SPLINE_END_M;
    }
    let mut near_end = false;
    let range = match places[..] {
        [point, _] if trimmed && start_at == end_at => {
            // One point on a closed curve, which stays whole.
            let closed = spline.poles.first().zip(spline.poles.last());
            let closed =
                closed.is_some_and(|(first, last)| distance(*first, *last) <= EPS_SPLINE_END_M);
            let on = closed && passing(spline, point, UNIT[0], EPS_SPLINE_END_M).is_some();
            on.then_some(None).ok_or(ENDS_OFF)?
        }
        [start, end] if trimmed => {
            let part = |tolerance: f64| {
                let start = passing(spline, start, UNIT[0], tolerance)?;
                let end = passing(spline, end, UNIT[1], tolerance)?;
                (start < end).then_some([start, end])
            };
            let part = part(EPS_SPLINE_END_M).or_else(|| {
                near_end = true;
                part(EPS_SPLINE_CUT_M)
            });
            Some(part.ok_or(ENDS_OFF)?)
        }
        _ => None,
    };
    let interior = spline
        .fit
        .split_first()
        .and_then(|(_, rest)| rest.split_last())
        .map(|(_, interior)| interior);
    for &index in interior.into_iter().flatten() {
        let stored = sketch
            .point(usize::from(index))
            .and_then(&place)
            .ok_or("a fit point record writes no coordinates")?;
        let near = passes_near(spline, stored).ok_or("a point of the spline does not evaluate")?;
        if !near {
            return Err("the curve passes off a fit point record");
        }
    }
    Ok(SplineEnds {
        records: [start_at, end_at],
        range,
        near_end,
    })
}

const ENDS_OFF: &str = "the curve ends off its endpoint point records";
/// The parameters where a spline that a longer curve extends usually starts and ends.
const UNIT: [f64; 2] = [0.0, 1.0];
const NO_PART: &str = "the spline has no part between its endpoint point records";

/// The point records at the ends of a spline.
#[derive(Debug, Clone, Copy)]
struct SplineEnds {
    records: [usize; 2],
    /// The parameters of the ends, where they lie inside a longer curve.
    range: Option<[f64; 2]>,
    /// Whether a point record of an end lies off the curve by more than [`EPS_SPLINE_END_M`]: the
    /// end is then the nearest place on the curve.
    near_end: bool,
}

fn distance<const N: usize>(one: [f64; N], other: [f64; N]) -> f64 {
    let axes = one.iter().zip(other);
    axes.fold(0.0_f64, |gap, (one, other)| gap.hypot(one - other))
}

/// The samples of each knot span in the search for the parameter of a point.
const SPAN_SAMPLES: u32 = 128;
/// The steps that narrow the interval around a sample. Each keeps two thirds of it.
const NARROWING_STEPS: u32 = 96;

/// The parameter at which the spline passes within [`EPS_SPLINE_END_M`] of `point`: `usual`
/// where it does so there.
fn passing<const N: usize>(
    spline: &SplineRecord<N>,
    point: [f64; N],
    usual: f64,
    tolerance: f64,
) -> Option<f64> {
    let count = spline.poles.len();
    let gap = |parameter: f64| {
        let basis = SpanBasis::at(&spline.knots, count, parameter)?;
        let place = basis.blend(|index| spline.poles.get(index).copied())?;
        Some(distance(place, point))
    };
    let on = |parameter: &f64| gap(*parameter).is_some_and(|gap| gap <= tolerance);
    let degree = usize::try_from(spline.degree).ok()?;
    let domain = spline.knots.get(degree..=count)?;
    let within = *domain.first()? <= usual && usual <= *domain.last()?;
    if within && on(&usual) {
        return Some(usual);
    }
    for span in domain.windows(2) {
        let [low, high] = <[f64; 2]>::try_from(span).ok()?;
        if low >= high {
            continue;
        }
        let samples = (0..=SPAN_SAMPLES)
            .map(|sample| {
                cadmpeg_ir::scalar::interpolate(
                    low,
                    high,
                    f64::from(sample) / f64::from(SPAN_SAMPLES),
                )
                .map(cadmpeg_ir::scalar::FiniteReal::get)
            })
            .collect::<Option<Vec<_>>>()?;
        let gaps = samples
            .iter()
            .copied()
            .map(gap)
            .collect::<Option<Vec<_>>>()?;
        for (index, &at) in samples.iter().enumerate() {
            let before = index.checked_sub(1).and_then(|index| gaps.get(index));
            let after = index.checked_add(1_usize).and_then(|next| gaps.get(next));
            if before
                .into_iter()
                .chain(after)
                .any(|near| *near < gaps[index])
            {
                continue;
            }
            let left = index.checked_sub(1).map_or(low, |prev| samples[prev]);
            let right = index
                .checked_add(1)
                .and_then(|next| samples.get(next).copied())
                .unwrap_or(high);
            let near = cadmpeg_ir::numeric::minimum::narrowed(
                [left, right],
                cadmpeg_ir::numeric::minimum::Minimum {
                    parameter: at,
                    value: gaps[index],
                },
                NARROWING_STEPS,
                EPS_SPLINE_END_M,
                |parameter| gap(parameter).ok_or(()),
            )
            .ok()?
            .parameter;
            if on(&near) {
                return Some(near);
            }
        }
    }
    None
}

const EPS_SPLINE_END_M: f64 = LINEAR_RESOLUTION_MM / NATIVE_TO_IR;

/// The most that the point record of an end stands off a longer curve that the record cuts there.
const EPS_SPLINE_CUT_M: f64 = 1.0e-6;

/// Whether the spline record at `offset` ends at the nearest place on its curve, off the point
/// record of the end.
fn near_end(
    payload: &[u8],
    lists: &SketchRecordLists,
    offset: usize,
    classes: Option<&HashMap<u16, String>>,
) -> bool {
    let ends = || {
        let spline = spline_record(payload, offset, classes)?.ok()?;
        let ListedRecord::Curve { sketch, .. } = lists.record(offset)? else {
            return None;
        };
        let place = |at| point_coordinates(payload, at);
        let ends = lists.fit_checked(offset, || {
            fit_point_records(payload, offset, sketch, &spline, place)
        });
        Some(ends.ok()?.near_end)
    };
    ends().unwrap_or(false)
}

/// The most fit points times poles times order that one spline record compares.
// resource-cap: MAX_FIT_POINT_WORK = 4
const MAX_FIT_POINT_WORK: usize = 1 << 30;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcSweep {
    Full,
    Counterclockwise,
    Clockwise,
}

struct EllipseEntity {
    geometry: SketchGeometry,
    /// The point records of the ends, in the counterclockwise order of the arc.
    /// A whole ellipse has none.
    ends: Option<[usize; 2]>,
    center: usize,
}

/// The ellipse of the curve record at `offset` with curve type `1` or `-1`:
/// after the type, the point records of its center and of the four ends of its
/// two axes. The type is the sweep sense from the start to the end; one point
/// for both is the whole ellipse. `None` where the points give no ellipse with
/// the start and the end on it.
fn ellipse_record(
    payload: &[u8],
    sketch: &SketchRecordList,
    offset: usize,
    owns: &impl Fn(usize) -> bool,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<EllipseEntity> {
    let fields = curve_fields(payload, offset)?;
    let sense = sense_word(payload, offset, fields)?;
    if !matches!(sense, COUNTERCLOCKWISE | CLOCKWISE)
        || arc_tail(payload, fields)
        || record_selector(payload, offset)? & SELECTOR_OPEN_BIT != 0
    {
        return None;
    }
    let at = |field: usize| {
        let index = View::u16_le_at(payload, fields.checked_add(field)?)?;
        sketch.point(usize::from(index)).filter(|&at| owns(at))
    };
    let (start_at, end_at, center_at) = (at(0)?, at(2)?, at(CENTER)?);
    let stored = |at: usize| point_coordinates(payload, at);
    let center_m = stored(center_at)?;
    let mut axes_m = [[0.0; 2]; 4];
    for (index, axis) in axes_m.iter_mut().enumerate() {
        let end = stored(at(
            CENTER.checked_add(2_usize.checked_mul(index.checked_add(1_usize)?)?)?
        )?)?;
        *axis = [end[0] - center_m[0], end[1] - center_m[1]];
    }
    let [first, second, third, fourth] = axes_m;
    let off_center = |one: [f64; 2], other: [f64; 2]| (one[0] + other[0]).hypot(one[1] + other[1]);
    let square = (first[0] * second[0] + first[1] * second[1]).abs();
    let lengths = [first, second].map(|axis| axis[0].hypot(axis[1]));
    if off_center(first, third) > EPS_SPLINE_END_M
        || off_center(second, fourth) > EPS_SPLINE_END_M
        || lengths.iter().any(|length| *length <= EPS_ARC_RADIUS_M)
        || square > EPS_SPLINE_END_M * lengths[0].max(lengths[1])
    {
        return None;
    }
    let (major, minor) = if lengths[0] >= lengths[1] {
        (first, second)
    } else {
        (second, first)
    };
    let center = project(center_m)?;
    let arm = |axis: [f64; 2]| {
        let end = project([center_m[0] + axis[0], center_m[1] + axis[1]])?;
        Some([end.u - center.u, end.v - center.v])
    };
    let (major_arm, minor_arm) = (arm(major)?, arm(minor)?);
    let cross = |one: [f64; 2], other: [f64; 2]| one[0] * other[1] - one[1] * other[0];
    // The mapping into the sketch can mirror.
    let mirrored = (cross(major, minor) < 0.0) != (cross(major_arm, minor_arm) < 0.0);
    let radii = [major_arm, minor_arm].map(|arm| arm[0].hypot(arm[1]));
    let axis = major_arm.map(|part| part / radii[0]);
    let parameter = |at: usize| {
        let point = project(stored(at)?)?;
        let from = [point.u - center.u, point.v - center.v];
        let along = (from[0] * axis[0] + from[1] * axis[1]) / radii[0];
        let across = cross(axis, from) / radii[1];
        let off = (along.hypot(across) - 1.0).abs() * radii[1];
        (off <= LINEAR_RESOLUTION_MM).then(|| across.atan2(along))
    };
    let forward = (sense == COUNTERCLOCKWISE) != mirrored;
    let ends = if forward {
        [start_at, end_at]
    } else {
        [end_at, start_at]
    };
    let bounds = if start_at == end_at {
        parameter(start_at)?;
        None
    } else {
        let [from, to] = [parameter(ends[0])?, parameter(ends[1])?];
        let sweep = f64::rem_euclid(to - from, TAU);
        if sweep <= SKETCH_ANGLE_TOLERANCE {
            return None;
        }
        Some([Angle::new(from)?, Angle::new(from + sweep)?])
    };
    let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Ellipse {
        center,
        major_angle: Angle::new(axis[1].atan2(axis[0]))?,
        radii: EllipseRadii {
            major_radius: Length::new(radii[0])?,
            minor_radius: Length::new(radii[1])?,
        },
        bounds,
    });
    Some(EllipseEntity {
        geometry: geometry.ok()?,
        ends: (start_at != end_at).then_some(ends),
        center: center_at,
    })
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
    if (end_radius_m - radius_m).abs() > EPS_ARC_CHORD_M {
        return None;
    }
    let angle_m = |point: [f64; 2]| (point[1] - center[1]).atan2(point[0] - center[0]);
    let from_angle_m = angle_m(from);
    let sweep_m = f64::rem_euclid(angle_m(to) - from_angle_m, TAU);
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
    let counterclockwise = f64::rem_euclid(middle_angle - from_angle, TAU)
        < f64::rem_euclid(to_angle - from_angle, TAU);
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
