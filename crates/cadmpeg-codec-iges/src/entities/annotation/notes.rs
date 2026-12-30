// SPDX-License-Identifier: Apache-2.0
//! Type 212 General Notes and Type 213 New General Notes as note
//! presentations, and the pass that states every annotation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::copious;
use super::super::drawing::{
    listed_annotations, settle_annotations, sheet_spaces, PendingDrawing, SheetSpace,
};
use super::super::geometry::{resolve_transform, source_object};
use super::super::presentation::carriers::{curve_binding, entry_levels, Layers};
use super::super::presentation::LineColors;
use super::super::properties::{property_value, PropertyValue};
use super::callouts::{self, Callout, Parts};
use super::frame::{Frame, Space};
use crate::directory::{negated_sequence, DirectoryEntry};
use crate::global::ProjectedGlobal;
use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TokenValue, TrailingPointerAnalysis};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceBinding;
use cadmpeg_ir::codec_name;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::geometry::nurbs::{KnotVector, NurbsCurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{AppearanceId, CurveId, PmiId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, PmiTarget, Presentation,
    PresentationForm, TextAnchor, TextStyle, VerticalAnchor,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FinitePoint3, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const STRING_WIDTH: usize = 12;
/// The parameters of one text string of a New General Note.
const NEW_STRING_WIDTH: usize = 20;
/// The parameters of a New General Note string before its character count.
/// The twelve from the character count on have the layout of a General Note
/// string.
const NEW_STRING_PREFIX: usize = 8;

/// An annotation that waits for the entity budget that every other record
/// leaves.
pub(crate) struct PendingNote {
    annotation: PmiAnnotation,
    /// What a loss calls the annotation.
    what: String,
    /// The entities that the annotation measures, by Directory sequence.
    pub(super) measured: Vec<u32>,
    /// The curves that the annotation draws, by Directory sequence.
    pub(super) strokes: Vec<u32>,
    /// The witness lines that the annotation draws, by Directory sequence.
    /// Its native options state their points.
    pub(super) witnesses: Vec<u32>,
    /// The line segments that the annotation alone draws, in model space.
    segments: Vec<Curve>,
    /// The Directory levels that line segments lie on, each with its
    /// segments. No level comes twice.
    levels: BTreeMap<i64, Vec<CurveId>>,
    /// The colors of line segments.
    bindings: Vec<AppearanceBinding>,
    provenance: cadmpeg_ir::SourceProvenance,
}

impl PendingNote {
    pub(super) fn new(entry: &DirectoryEntry, annotation: PmiAnnotation, what: String) -> Self {
        Self {
            annotation,
            what,
            measured: Vec::new(),
            strokes: Vec::new(),
            witnesses: Vec::new(),
            segments: Vec::new(),
            levels: BTreeMap::new(),
            bindings: Vec::new(),
            provenance: entry.loss_provenance(),
        }
    }

    /// Adds the line segments `curves` of an entity on the Directory levels
    /// `levels` with the appearance `color`.
    fn draw(&mut self, curves: Vec<Curve>, levels: Vec<i64>, color: Option<&AppearanceId>) {
        if let Some(color) = color {
            self.bindings.extend(
                curves
                    .iter()
                    .map(|curve| curve_binding(&curve.id, color.clone())),
            );
        }
        for level in levels.into_iter().collect::<BTreeSet<_>>() {
            self.levels
                .entry(level)
                .or_default()
                .extend(curves.iter().map(|curve| curve.id.clone()));
        }
        self.segments.extend(curves);
    }
}

/// What the annotation pass reads from the passes before it and where it
/// puts its presentations.
pub(crate) struct Sink<'a> {
    /// The annotations, for [`admit`].
    pub(crate) pending: &'a mut Vec<PendingNote>,
    pub(crate) decoded: &'a BTreeSet<u32>,
    pub(crate) trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
    /// The colors of the line displays.
    pub(crate) line_colors: &'a LineColors,
    /// The view and sheet records of the drawing pass.
    pub(crate) drawings: &'a mut [PendingDrawing],
}

/// The font family that a positive font code of IGES 5.3 §4.60 names, or
/// `None` where the code names no one family.
fn font_family(code: i64) -> Option<&'static str> {
    Some(match code {
        2 => "LeRoy",
        3 => "Futura",
        6 => "Comp 80",
        12 => "News Gothic",
        13 => "Lightline Gothic",
        14 => "Simplex Roman",
        17 => "Century Schoolbook",
        18 => "Helvetica",
        19 => "OCR-B",
        _ => return None,
    })
}

fn latin1_text(text: &[u8]) -> Option<String> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.chunks_exact(2)
        .map(|pair| match *pair {
            [b' ', character] => Some(char::from(character)),
            [b'.', character] => character.checked_add(0x80).map(char::from),
            _ => None,
        })
        .collect()
}

/// The native option of the length `value`.
pub(super) fn length_option(value: f64) -> Option<NativeOption> {
    Length::new(value).map(|value| NativeOption::Length(Dimension::Literal(value)))
}

/// The native option of the angle `value`.
pub(super) fn angle_option(value: f64) -> Option<NativeOption> {
    Angle::new(value).map(|value| NativeOption::Angle(Dimension::Literal(value)))
}

/// The native option of the integer `value`.
pub(super) const fn integer_option(value: i64) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value))
}

/// The native option of the text of `bytes`, or `None` for blank text.
pub(super) fn text_option(bytes: &[u8]) -> Option<NativeOption> {
    NonBlankString::new(String::from_utf8_lossy(bytes).into_owned())
        .map(|text| NativeOption::Text(Dimension::Literal(text)))
}

/// The entities that name notes, leaders, and witness lines.
struct Owners {
    /// For each of those, the dimensions, flag notes, labels, and symbols of
    /// an admitted form that name it, in Directory order.
    of: BTreeMap<u32, Vec<u32>>,
    /// For each entity that Type 404 drawings list among their annotations,
    /// those drawings, in Directory order.
    listed: BTreeMap<u32, Vec<u32>>,
    /// For each Type 106 line display that annotations of an admitted form
    /// draw as a curve, those annotations, in Directory order.
    drawn: BTreeMap<u32, Vec<u32>>,
}

/// Whether `entry` is a Type 106 centerline, section lines, or witness line.
fn is_line_display(entry: &DirectoryEntry) -> bool {
    entry.entity_type == 106 && copious::presentation_form(entry.form)
}

fn owners(
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> Owners {
    let mut owners = Owners {
        of: BTreeMap::new(),
        listed: BTreeMap::new(),
        drawn: BTreeMap::new(),
    };
    for entry in entries.values() {
        let Some(record) = records.get(&entry.sequence) else {
            continue;
        };
        if entry.entity_type == 404 {
            for listed in listed_annotations(record, entry.form) {
                owners
                    .listed
                    .entry(listed)
                    .or_default()
                    .push(entry.sequence);
            }
        } else if let Some(parts) = Parts::of(entry, record) {
            for part in parts.annotations() {
                owners.of.entry(part).or_default().push(entry.sequence);
            }
            for stroke in parts.strokes() {
                if entries
                    .get(*stroke)
                    .is_some_and(|curve| is_line_display(curve))
                {
                    owners
                        .drawn
                        .entry(*stroke)
                        .or_default()
                        .push(entry.sequence);
                }
            }
        }
    }
    owners
}

/// The index of the character count of string `index` of a note of type
/// `entity_type`: the first of twelve parameters that Types 212 and 213 lay
/// out alike.
fn string_start(entity_type: i64, index: usize) -> Option<usize> {
    if entity_type == 213 {
        index
            .checked_mul(NEW_STRING_WIDTH)?
            .checked_add(13_usize)?
            .checked_add(NEW_STRING_PREFIX)
    } else {
        index.checked_mul(STRING_WIDTH)?.checked_add(2_usize)
    }
}

/// The number of text strings of a decoded note.
fn string_count(entry: &DirectoryEntry, record: &ParameterRecord) -> usize {
    string_count_of(entry.entity_type, record)
}

/// The number of text strings of the note `record` of type `entity_type`.
fn string_count_of(entity_type: i64, record: &ParameterRecord) -> usize {
    record
        .count(if entity_type == 213 { 12 } else { 1 })
        .unwrap_or_default()
}

/// The text bytes of string `index` of the note `record`, or `None` for a
/// string that states nothing: one with no characters, the Kanji null string
/// of one blank, or the IGES 5.0 RP 45 single-blank General Note string.
fn string_bytes(
    entity_type: i64,
    record: &ParameterRecord,
    index: usize,
    global_table: crate::global::GlobalTable,
) -> Option<&[u8]> {
    let start = string_start(entity_type, index)?;
    let bytes = record.string_or_empty(start.checked_add(11_usize)?)?;
    let code = record
        .integer_or(start.checked_add(3_usize)?, 1)
        .unwrap_or(1);
    let empty = bytes.is_empty()
        || (code == 2001 && bytes == b" ")
        || (entity_type == 212
            && super::is_v5_general_note_null_string(record, start, bytes, global_table));
    (!empty).then_some(bytes)
}

/// What the strings of a dimension's note state for its value.
#[derive(Debug, Default)]
pub(super) struct DimensionText {
    /// The strings whose font selects letters and numerals.
    pub(super) lines: Vec<String>,
    /// Whether a string of ISO 8859-1 pairs does not decode.
    pub(super) malformed: bool,
    /// Whether a string of a symbol font, the drafting font, or Kanji has
    /// bytes that are digits in ASCII.
    pub(super) other_digits: bool,
}

/// Whether the file states the parameter at `index`.
fn stated(record: &ParameterRecord, index: usize) -> bool {
    !matches!(record.value(index), None | Some(TokenValue::Omitted))
}

/// What every annotation of the pass reads.
pub(super) struct Source<'a> {
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    /// The entities that the annotation pass decoded.
    pub(super) decoded: &'a BTreeSet<u32>,
    /// The entities that the passes before the annotation pass decoded.
    pub(super) earlier: &'a BTreeSet<u32>,
    pub(super) trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
    line_colors: &'a LineColors,
    pub(super) global: &'a ProjectedGlobal,
}

impl Source<'_> {
    /// The decoded Type 310 font that the negative font code `code` names.
    fn text_font(&self, code: i64) -> Option<u32> {
        negated_sequence(code).filter(|sequence| self.earlier.contains(sequence))
    }

    /// The positive font code in which the chain of decoded Type 310 fonts
    /// from `sequence` ends, and the Type 310 font that the first of them
    /// modifies.
    fn modified_font(&self, sequence: u32) -> (Option<i64>, Option<u32>) {
        let mut first_hop = None;
        let mut current = sequence;
        for _ in 0..=self.earlier.len() {
            match self.records.get(&current).and_then(|font| font.integer(3)) {
                Some(code) if code > 0 => return (Some(code), first_hop),
                Some(pointer) if pointer < 0 => {
                    let Some(next) = negated_sequence(pointer) else {
                        break;
                    };
                    first_hop.get_or_insert(next);
                    if !self.earlier.contains(&next) {
                        break;
                    }
                    current = next;
                }
                _ => break,
            }
        }
        (None, first_hop)
    }

    /// The strings of the Type 212 note `record`, by the font code whose
    /// characters their text bytes are.
    pub(super) fn dimension_text(&self, record: &ParameterRecord) -> DimensionText {
        let mut text = DimensionText::default();
        for index in 0..string_count_of(212, record) {
            let Some(code_index) =
                string_start(212, index).and_then(|start| start.checked_add(3_usize))
            else {
                continue;
            };
            let Some(code) = record.integer_or(code_index, 1) else {
                continue;
            };
            let Some(bytes) = string_bytes(212, record, index, self.global.global_table()) else {
                continue;
            };
            let characters = if code < 0 {
                self.text_font(code)
                    .and_then(|font| self.modified_font(font).0)
                    .unwrap_or(1)
            } else {
                code
            };
            match characters {
                0 | 1001..=1003 | 2001 => {
                    text.other_digits |= bytes.iter().any(u8::is_ascii_digit);
                }
                3001 => match latin1_text(bytes) {
                    Some(line) => text.lines.push(line),
                    None => text.malformed = true,
                },
                _ => text.lines.push(String::from_utf8_lossy(bytes).into_owned()),
            }
        }
        text
    }
}

/// The pass over the annotations of one file.
struct Pass<'a, 'c> {
    source: Source<'a>,
    owners: Owners,
    /// The sheet of each entity that a decoded drawing lists.
    sheets: BTreeMap<u32, SheetSpace>,
    ctx: &'a DecodeContext<'c>,
}

impl Pass<'_, '_> {
    /// The entities that name the note, leader, or witness line `sequence`.
    fn named_by(&self, sequence: u32) -> &[u32] {
        self.owners.of.get(&sequence).map_or(&[], Vec::as_slice)
    }

    /// The matrix of `pointer` with translations of `factor` millimetres.
    fn matrix(&self, pointer: i64, factor: f64) -> Result<Option<Transform>, CodecError> {
        match resolve_transform(
            pointer,
            self.source.entries,
            self.source.records,
            crate::global::MatrixContext {
                length_factor_mm: factor,
                ..self.source.global.matrix_context()
            },
            &mut BTreeSet::new(),
            self.ctx,
        ) {
            Ok(transform) => Ok(Some(transform)),
            Err(error) => {
                error.non_resource()?;
                Ok(None)
            }
        }
    }

    /// The transformation of the definition space of `entry`, with
    /// translations of `factor` millimetres. A physically dependent entity
    /// takes the matrix of `owner`, the entity it is part of, after its own
    /// (IGES 5.3 §3.2.3).
    fn transform(
        &self,
        entry: &DirectoryEntry,
        owner: Option<&DirectoryEntry>,
        factor: f64,
    ) -> Result<Option<Transform>, CodecError> {
        let Some(own) = self.matrix(entry.transform, factor)? else {
            return Ok(None);
        };
        Ok(
            match owner.filter(|_| entry.status.is_physically_dependent()) {
                Some(owner) => self
                    .matrix(owner.transform, factor)?
                    .and_then(|matrix| matrix.compose(own).ok()),
                None => Some(own),
            },
        )
    }

    /// The space of the component `part` of the annotation `owner`.
    fn component_space(
        &self,
        owner: &DirectoryEntry,
        part: &DirectoryEntry,
    ) -> Result<Space, CodecError> {
        let no_space = Space {
            frame: None,
            factor: None,
        };
        let sheet = [owner, part]
            .iter()
            .find_map(|entry| self.sheets.get(&entry.sequence));
        if sheet.is_none() && owner.status.is_physically_dependent() {
            return Ok(no_space);
        }
        let factor = match sheet {
            Some((_, Some(unit))) => *unit,
            Some((_, None)) => return Ok(no_space),
            None if self.owners.listed.contains_key(&owner.sequence)
                || self.owners.listed.contains_key(&part.sequence) =>
            {
                return Ok(no_space)
            }
            None => self.source.global.length_factor_mm(),
        };
        let transform = self.transform(part, Some(owner), factor)?;
        Ok(Space {
            frame: transform.and_then(|transform| match sheet {
                Some((on, _)) => Frame::sheet(on.clone(), transform),
                None => Some(Frame::Model(transform)),
            }),
            factor: Some(factor),
        })
    }

    /// The space of the note, leader, or line display `entry`, or `None` for a physically
    /// dependent one that nothing names, which states no presentation.
    ///
    /// An annotation that a decoded drawing lists, itself or by an entity
    /// that names it, lies on the sheet of the drawing. One that only
    /// drawings that are not decoded list lies in a drawing space with no
    /// sheet.
    fn space(
        &self,
        entry: &DirectoryEntry,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<Space>, CodecError> {
        let named_by = self.named_by(entry.sequence);
        let with_owners = || std::iter::once(&entry.sequence).chain(named_by);
        let sheet = with_owners().find_map(|sequence| self.sheets.get(sequence));
        let listing = with_owners()
            .filter_map(|sequence| self.owners.listed.get(sequence))
            .flatten()
            .collect::<BTreeSet<_>>();
        if named_by.is_empty() && listing.is_empty() && entry.status.is_physically_dependent() {
            return Ok(None);
        }
        let factor = match sheet {
            Some((_, unit)) => *unit,
            None => Some(self.source.global.length_factor_mm()),
        };
        let owner = named_by
            .first()
            .and_then(|owner| self.source.entries.get(*owner).copied());
        let transform = match factor {
            Some(factor) => self.transform(entry, owner, factor)?,
            None => None,
        };
        let (noun, stated, unplaced) = match entry.entity_type {
            106 => (
                "line display",
                "it is stated on its own",
                "it is not stated",
            ),
            214 => ("leader", "it is stated on its own", "it is not stated"),
            _ => (
                "note",
                "its strings are stated on their own",
                "its strings state no placement",
            ),
        };
        let is_decoded = |owner: &u32| self.source.decoded.contains(owner);
        // The entities that are not decoded and that the note is part of.
        let mut undecoded = if named_by.iter().any(is_decoded) {
            BTreeSet::new()
        } else {
            named_by.iter().collect::<BTreeSet<_>>()
        };
        let sheetless = sheet.is_none() && !listing.is_empty();
        if sheetless && (undecoded.is_empty() || self.owners.listed.contains_key(&entry.sequence)) {
            undecoded.extend(&listing);
        }
        if !undecoded.is_empty() {
            let names = undecoded
                .iter()
                .map(|owner| format!("D{owner}"))
                .collect::<Vec<_>>()
                .join(" and ");
            let which = if undecoded.len() == 1 {
                "which is"
            } else {
                "which are"
            };
            let outcome = if sheetless {
                format!("and lies in drawing space, so {unplaced}")
            } else {
                format!("so {stated}")
            };
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::NoteOwnerNotStated,
                format_args!("the {noun} is part of {names}, {which} not decoded, {outcome}"),
            );
        }
        let frame = match (sheet, transform) {
            (_, None) => None,
            (None, Some(transform)) => (!sheetless).then_some(Frame::Model(transform)),
            (Some((on, _)), Some(transform)) => Frame::sheet(on.clone(), transform),
        };
        if frame.is_none() && factor.is_some() && !sheetless {
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::NotePlacementNotStated,
                format_args!(
                    "the {noun}'s transformation {}, so {unplaced}",
                    if transform.is_none() {
                        "does not compose with that of the entity it is part of"
                    } else {
                        "does not keep the drawing plane"
                    }
                ),
            );
        }
        Ok(Some(Space { frame, factor }))
    }
}

impl Pass<'_, '_> {
    /// States the note or leader `entry`, and returns whether it states
    /// nothing or a presentation with a placement.
    fn component(
        &self,
        entry: &DirectoryEntry,
        record: &ParameterRecord,
        pending: &mut Vec<PendingNote>,
        losses: &mut Vec<LossNote>,
    ) -> Result<bool, CodecError> {
        if entry.entity_type != 214
            && !(0..string_count(entry, record)).any(|index| {
                string_bytes(
                    entry.entity_type,
                    record,
                    index,
                    self.source.global.global_table(),
                )
                .is_some()
            })
        {
            return Ok(true);
        }
        let Some(space) = self.space(entry, losses)? else {
            return Ok(false);
        };
        let owners = self
            .named_by(entry.sequence)
            .iter()
            .filter_map(|owner| self.source.entries.get(*owner).copied())
            .collect::<Vec<_>>();
        let visible =
            entry.status.is_visible() && owners.iter().all(|owner| owner.status.is_visible());
        let semantics = callouts::semantics(
            owners
                .iter()
                .copied()
                .filter(|owner| self.source.decoded.contains(&owner.sequence)),
        );
        if entry.entity_type == 214 {
            return Ok(callouts::leader(
                entry, record, &space, semantics, visible, pending, losses,
            ));
        }
        let flag = owners
            .iter()
            .find(|owner| owner.entity_type == 208 && self.source.decoded.contains(&owner.sequence))
            .and_then(|owner| self.source.records.get(&owner.sequence).copied());
        let note = Note {
            entry,
            record,
            source: &self.source,
            space: &space,
            semantics: &semantics,
            flag,
            visible,
        };
        let properties = note.properties(losses);
        note.strings(&properties, pending, losses);
        Ok(space.frame.is_some())
    }

    /// States the centerline, section lines, or witness line `entry` (Type 106
    /// Forms 20, 21, 31 through 38, and 40), and returns whether its lines lie
    /// in a stated space. The display of a decoded dimension states its own
    /// witness lines.
    fn line_display(
        &self,
        entry: &DirectoryEntry,
        record: &ParameterRecord,
        pending: &mut Vec<PendingNote>,
        losses: &mut Vec<LossNote>,
    ) -> Result<bool, CodecError> {
        let named_by = self.named_by(entry.sequence);
        let drawn_by = self
            .owners
            .drawn
            .get(&entry.sequence)
            .map_or(&[][..], Vec::as_slice);
        if named_by
            .iter()
            .chain(drawn_by)
            .any(|owner| self.source.decoded.contains(owner))
        {
            return Ok(true);
        }
        let Some(space) = self.space(entry, losses)? else {
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::DisplayDataNotProjected,
                format_args!(
                    "the lines of Type 106 Form {} are not stated: the entity is physically \
                     dependent and no decoded annotation names it",
                    entry.form
                ),
            );
            return Ok(false);
        };
        let mut unusable = |reason: &str| {
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!(
                    "the lines of Type 106 Form {} are not stated: {reason}",
                    entry.form
                ),
            );
        };
        let (Some(frame), Some(factor)) = (&space.frame, space.factor) else {
            unusable("no space places them");
            return Ok(false);
        };
        let Some((depth, segments)) = callouts::display_segments(entry.form, record) else {
            unusable("their points do not read");
            return Ok(false);
        };
        if segments.is_empty() {
            unusable("each has a length of zero");
            return Ok(false);
        }
        let depth = depth * factor;
        let Some(placement) = frame.placement(depth).filter(|_| depth.is_finite()) else {
            unusable("they lie in no finite plane");
            return Ok(false);
        };
        let mut options = NativeOptions::new();
        options.insert(codec_name!("iges:line_form"), integer_option(entry.form));
        let mut curves = Vec::new();
        match frame {
            Frame::Model(transform) => {
                let stem = Stem::directory(entry.sequence);
                let Some(lines) = segment_curves(entry, &stem, &segments, |point| {
                    transform.apply_point(Point3::new(point[0] * factor, point[1] * factor, depth))
                })?
                else {
                    unusable("their points are not finite in millimetres");
                    return Ok(false);
                };
                curves = lines;
            }
            Frame::Sheet { .. } => {
                // Presentation strokes lie in model space, so the lines of a
                // sheet are its native points.
                let lines = segments
                    .iter()
                    .map(|segment| {
                        segment
                            .iter()
                            .map(|at| {
                                let [x, y] = frame.point(at.map(|value| value * factor))?.get();
                                FinitePoint3::new(Point3::new(x, y, 0.0)).map(NativeOption::Point)
                            })
                            .collect::<Option<Vec<_>>>()
                            .map(NativeOption::List)
                    })
                    .collect::<Option<Vec<_>>>();
                let Some(lines) = lines else {
                    unusable("their points are not finite in millimetres");
                    return Ok(false);
                };
                options.insert(codec_name!("iges:line_segments"), NativeOption::List(lines));
            }
        }
        let mut annotation = PmiAnnotation::new(
            crate::ids::pmi(&Stem::directory(entry.sequence)),
            Vec::new(),
            PmiDefinition::Presentation(Presentation::new(None, Some(placement), Vec::new())),
        );
        annotation.visible = Some(
            entry.status.is_visible()
                && named_by
                    .iter()
                    .filter_map(|owner| self.source.entries.get(*owner))
                    .all(|owner| owner.status.is_visible()),
        );
        annotation.native_options = options;
        let mut stated = PendingNote::new(entry, annotation, "the line display".to_owned());
        stated.draw(
            curves,
            self.levels(entry),
            self.source.line_colors.get(&entry.sequence),
        );
        pending.push(stated);
        Ok(true)
    }

    /// The Directory levels that `entry` lies on.
    fn levels(&self, entry: &DirectoryEntry) -> Vec<i64> {
        entry_levels(
            entry,
            self.source.entries,
            self.source.records,
            self.source.earlier,
        )
    }

    /// Gives `drawn`, the display of the annotation `owner` in model space,
    /// the line segments of each Type 106 line display among its curves. One
    /// whose lines do not read stays a curve that the model does not hold.
    fn draw_line_displays(
        &self,
        owner: &DirectoryEntry,
        drawn: &mut PendingNote,
    ) -> Result<(), CodecError> {
        let mut components = std::mem::take(&mut drawn.strokes);
        components.extend(std::mem::take(&mut drawn.witnesses));
        components.sort_unstable();
        components.dedup();
        let mut strokes = Vec::new();
        for sequence in components {
            match self.stroke_segments(owner, sequence)? {
                Some(curves) => {
                    let levels = self
                        .source
                        .entries
                        .get(sequence)
                        .map_or_else(Vec::new, |entry| self.levels(entry));
                    drawn.draw(curves, levels, self.source.line_colors.get(&sequence));
                }
                None => strokes.push(sequence),
            }
        }
        drawn.strokes = strokes;
        Ok(())
    }

    /// The line segments of the decoded Type 106 line display `sequence` that
    /// the annotation `owner` draws in model space, or `None` for another
    /// curve and for lines that do not read.
    fn stroke_segments(
        &self,
        owner: &DirectoryEntry,
        sequence: u32,
    ) -> Result<Option<Vec<Curve>>, CodecError> {
        let Some((entry, record)) = self
            .source
            .entries
            .get(sequence)
            .copied()
            .filter(|entry| is_line_display(entry) && self.source.earlier.contains(&sequence))
            .zip(self.source.records.get(&sequence).copied())
        else {
            return Ok(None);
        };
        let Some((depth, segments)) = callouts::display_segments(entry.form, record)
            .filter(|(_, segments)| !segments.is_empty())
        else {
            return Ok(None);
        };
        let space = self.component_space(owner, entry)?;
        let (Some(Frame::Model(transform)), Some(factor)) = (&space.frame, space.factor) else {
            return Ok(None);
        };
        let stem = Stem::directory(owner.sequence).slot(sequence);
        segment_curves(entry, &stem, &segments, |[x, y]| {
            transform.apply_point(Point3::new(x * factor, y * factor, depth * factor))
        })
    }
}

/// A line of the Type 106 entity `entry` for each of `segments`, placed by
/// `place`, with the slots of `stem` from 1, or `None` where a point is not
/// finite.
fn segment_curves(
    entry: &DirectoryEntry,
    stem: &Stem,
    segments: &[[[f64; 2]; 2]],
    place: impl Fn([f64; 2]) -> Option<FinitePoint3>,
) -> Result<Option<Vec<Curve>>, CodecError> {
    let mut curves = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let Some(ends) = segment
            .iter()
            .map(|point| place(*point))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let line = KnotVector::new(vec![0.0, 0.0, 1.0, 1.0])
            .and_then(|knots| NurbsCurve::from_checked_lanes(1, knots, ends, None, false))
            .map_err(|error| {
                CodecError::malformed(format_args!("line display segment: {error}"))
            })?;
        let Some(slot) = index.checked_add(1_usize) else {
            return Err(CodecError::malformed("line display segment index overflow"));
        };
        curves.push(Curve {
            source_object: Some(source_object(entry)?),
            ..Curve::new(
                crate::ids::curve(&stem.slot(slot)),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(line)),
            )
        });
    }
    Ok(Some(curves))
}

/// Builds into `sink` a note presentation for each text string of each
/// decoded Type 212 and Type 213 note, a leader presentation for each decoded
/// leader, a presentation for each centerline, section line, and witness line
/// entity that no decoded annotation draws, and a semantic dimension and its
/// display for each decoded dimension, in model space or on the sheet of the
/// decoded drawing that lists the annotation. Charges each drawing for the
/// annotations of it that no presentation places.
pub(super) fn project(
    records: &BTreeMap<u32, &ParameterRecord>,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    decoded: &BTreeSet<u32>,
    sink: &mut Sink<'_>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let pass = Pass {
        source: Source {
            records,
            entries,
            decoded,
            earlier: sink.decoded,
            trailing_pointer_analysis: sink.trailing_pointer_analysis,
            line_colors: sink.line_colors,
            global,
        },
        owners: owners(entries, records),
        sheets: sheet_spaces(sink.drawings),
        ctx,
    };
    let measured = callouts::measured_geometry(&pass.source);
    let mut placed = BTreeSet::new();
    for entry in entries.values().copied().filter(|entry| {
        decoded.contains(&entry.sequence)
            || (is_line_display(entry) && pass.source.earlier.contains(&entry.sequence))
    }) {
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        let is_placed = match entry.entity_type {
            106 => pass.line_display(entry, record, sink.pending, losses)?,
            212..=214 => pass.component(entry, record, sink.pending, losses)?,
            _ => {
                let Some(parts) = Parts::of(entry, record) else {
                    continue;
                };
                let part = parts
                    .first()
                    .and_then(|part| entries.get(part).copied())
                    .unwrap_or(entry);
                let space = pass.component_space(entry, part)?;
                let callout = Callout {
                    entry,
                    record,
                    parts: &parts,
                    source: &pass.source,
                    space: &space,
                    measured: measured.get(&entry.sequence),
                };
                let stated = sink.pending.len();
                let is_placed = callout.state(sink.pending, losses);
                for drawn in sink.pending.iter_mut().skip(stated) {
                    pass.draw_line_displays(entry, drawn)?;
                }
                is_placed
            }
        };
        if is_placed {
            placed.insert(entry.sequence);
        }
    }
    // A refused record ends the admission, so what a presentation depicts
    // comes before it, and the line displays, which can hold most of the
    // entities of a file, come last.
    sink.pending.sort_by_key(|pending| {
        (
            matches!(
                pending.annotation.definition,
                PmiDefinition::Presentation(_)
            ),
            !pending.segments.is_empty(),
        )
    });
    settle_annotations(sink.drawings, &placed, losses);
    Ok(())
}

/// The font of one string: its family, the font code whose characters its
/// text bytes are, the font that its Type 310 font modifies, and whether the
/// font gives the character widths.
struct Font {
    family: Option<String>,
    characters: i64,
    modified: Option<Modified>,
    widths: bool,
}

/// The font that a Type 310 font modifies.
enum Modified {
    /// The font of this code.
    Code(i64),
    /// The Type 310 font of this name.
    Named(String),
}

/// One note and what its strings read besides its own record.
struct Note<'a> {
    entry: &'a DirectoryEntry,
    record: &'a ParameterRecord,
    source: &'a Source<'a>,
    space: &'a Space,
    /// The decoded dimensions that name the note.
    semantics: &'a [PmiId],
    /// The decoded flag note that names the note.
    flag: Option<&'a ParameterRecord>,
    visible: bool,
}

/// What the properties of a note state.
#[derive(Default)]
struct Properties {
    name: Option<String>,
    /// The intercharacter spacing, as a percentage of the text height.
    spacing: Option<FiniteReal>,
    /// The ranges, `(string, first, last)` character ordinals, that each
    /// property underscores and overscores.
    underscore: Vec<[i64; 3]>,
    overscore: Vec<[i64; 3]>,
}

impl Properties {
    /// The character ranges of `ranges` in string `string`, as pairs of
    /// one-based ordinals, or `None` where there are none.
    fn ranges(ranges: &[[i64; 3]], string: usize) -> Option<NativeOption> {
        let ranges = ranges
            .iter()
            .filter(|[of, _, _]| usize::try_from(*of) == Ok(string))
            .map(|[_, first, last]| {
                NativeOption::List(vec![integer_option(*first), integer_option(*last)])
            })
            .collect::<Vec<_>>();
        (!ranges.is_empty()).then_some(NativeOption::List(ranges))
    }
}

/// The `(string, first, last)` ranges of the Type 406 Form 34 or Form 35
/// property `record`.
fn character_ranges(record: &ParameterRecord) -> Option<Vec<[i64; 3]>> {
    let count = record.count(2)?;
    let values = count.checked_mul(3)?.checked_add(1)?;
    if usize::try_from(record.integer(1)?).ok()? != values {
        return None;
    }
    (0..count)
        .map(|index| {
            let start = index.checked_mul(3_usize)?.checked_add(3_usize)?;
            let range @ [string, first, last] = [
                record.integer(start)?,
                record.integer(start.checked_add(1_usize)?)?,
                record.integer(start.checked_add(2_usize)?)?,
            ];
            (string > 0 && first > 0 && first <= last).then_some(range)
        })
        .collect()
}

impl Note<'_> {
    fn loss(
        &self,
        losses: &mut Vec<LossNote>,
        code: IgesLossCode,
        message: std::fmt::Arguments<'_>,
    ) {
        crate::entities::push_attributed_loss(losses, self.entry, code, message);
    }

    /// What the properties of the note state, after charging each that does
    /// not read.
    fn properties(&self, losses: &mut Vec<LossNote>) -> Properties {
        let mut stated = Properties::default();
        let groups = match self
            .source
            .trailing_pointer_analysis
            .get(&self.entry.sequence)
        {
            Some(TrailingPointerAnalysis::Unambiguous(groups)) => groups,
            None
            | Some(
                TrailingPointerAnalysis::Macro
                | TrailingPointerAnalysis::Ambiguous { candidates: 0, .. },
            ) => return stated,
            Some(_) => {
                self.loss(
                    losses,
                    IgesLossCode::NotePropertyNotStated,
                    format_args!(
                        "the property pointers of the note do not read, so its name and \
                         properties are not stated"
                    ),
                );
                return stated;
            }
        };
        let mut names = Vec::new();
        let mut spacings = Vec::new();
        for sequence in groups.properties() {
            let Some(property) = self
                .source
                .entries
                .get(*sequence)
                .filter(|property| property.entity_type == 406)
            else {
                continue;
            };
            let record = self.source.records.get(sequence).copied();
            let (what, read) = match property.form {
                15 => (
                    "name",
                    record
                        .and_then(|record| property_value(15, record))
                        .map(|name| names.push(name)),
                ),
                18 => (
                    "intercharacter spacing",
                    record
                        .filter(|record| record.integer(1) == Some(1))
                        .and_then(|record| record.number(2))
                        .filter(|percent| (0.0..=100.0).contains(percent))
                        .and_then(FiniteReal::new)
                        .map(|spacing| spacings.push(spacing)),
                ),
                34 => (
                    "underscore",
                    record
                        .and_then(character_ranges)
                        .map(|ranges| stated.underscore.extend(ranges)),
                ),
                35 => (
                    "overscore",
                    record
                        .and_then(character_ranges)
                        .map(|ranges| stated.overscore.extend(ranges)),
                ),
                _ => continue,
            };
            if read.is_none() {
                self.loss(
                    losses,
                    IgesLossCode::NotePropertyNotStated,
                    format_args!("the note's {what} property D{sequence} does not read"),
                );
            }
        }
        let one_spacing = spacings
            .first()
            .filter(|first| spacings.iter().all(|spacing| spacing == *first))
            .copied();
        if one_spacing.is_none() && !spacings.is_empty() {
            self.loss(
                losses,
                IgesLossCode::NotePropertyNotStated,
                format_args!(
                    "the note's Type 406 Form 18 properties do not state one intercharacter spacing"
                ),
            );
        }
        stated.spacing = one_spacing;
        if let Some(first) = names.first() {
            if names.iter().any(|name| name != first) {
                self.loss(
                    losses,
                    IgesLossCode::NotePropertyNotStated,
                    format_args!("the note's Type 406 Form 15 names do not state one name"),
                );
            } else if let PropertyValue::Name(name) = first {
                stated.name = Some(String::from_utf8_lossy(name).into_owned());
            }
        }
        stated
    }

    fn font(&self, string: usize, code: i64, losses: &mut Vec<LossNote>) -> Font {
        if code >= 0 {
            let family = font_family(code);
            return Font {
                widths: family.is_some(),
                family: family.map(str::to_owned),
                characters: code,
                modified: None,
            };
        }
        let Some(sequence) = self.source.text_font(code) else {
            self.loss(
                losses,
                IgesLossCode::NoteTextAssumed,
                format_args!(
                    "string {string}: its Type 310 font is not decoded, so its text is read as \
                     ASCII and states no font family"
                ),
            );
            return Font {
                family: None,
                characters: 1,
                modified: None,
                widths: false,
            };
        };
        let name = |sequence: u32| {
            self.source
                .records
                .get(&sequence)
                .and_then(|font| font.string(2))
                .filter(|name| !name.is_empty())
                .map(|name| String::from_utf8_lossy(name).into_owned())
        };
        let (base, first_hop) = self.source.modified_font(sequence);
        let modified = match (base, first_hop) {
            (Some(code), _) => Some(Modified::Code(code)),
            (None, Some(font)) => {
                let named = Some(font)
                    .filter(|font| self.source.earlier.contains(font))
                    .and_then(name)
                    .filter(|name| !name.trim().is_empty())
                    .map(Modified::Named);
                if named.is_none() {
                    self.loss(
                        losses,
                        IgesLossCode::NoteFontNotStated,
                        format_args!(
                            "string {string}: its Type 310 font modifies the Type 310 font \
                             D{font}, which states no name, so the modification is not stated"
                        ),
                    );
                }
                named
            }
            (None, None) => None,
        };
        Font {
            family: name(sequence),
            characters: base.unwrap_or(1),
            modified,
            widths: false,
        }
    }

    fn text(
        &self,
        string: usize,
        bytes: &[u8],
        code: i64,
        losses: &mut Vec<LossNote>,
    ) -> Option<String> {
        let (text, reason) = match code {
            0 | 1001 | 1002 => (None, "its font code selects a symbol font"),
            1003 => (None, "its font code selects the drafting font"),
            2001 => (None, "its font code selects Kanji"),
            3001 => match latin1_text(bytes) {
                Some(text) => (Some(text), ""),
                None => {
                    self.loss(
                        losses,
                        IgesLossCode::NoteTextAssumed,
                        format_args!(
                            "string {string}: its bytes are not ISO 8859-1 pairs of font code \
                             3001, so it is read as ASCII text, as for font code 1"
                        ),
                    );
                    (Some(String::from_utf8_lossy(bytes).into_owned()), "")
                }
            },
            _ => (Some(String::from_utf8_lossy(bytes).into_owned()), ""),
        };
        if text.is_none() {
            self.loss(
                losses,
                IgesLossCode::NoteTextNotStated,
                format_args!("string {string} states no text: {reason}"),
            );
        }
        text
    }

    /// The native option of the length at `index`, where the file states it.
    fn length(
        &self,
        index: usize,
        string: usize,
        what: &str,
        losses: &mut Vec<LossNote>,
    ) -> Option<NativeOption> {
        if !stated(self.record, index) {
            return None;
        }
        let option = length_option(self.record.number(index)? * self.space.factor?);
        if option.is_none() {
            self.loss(
                losses,
                IgesLossCode::NoteValueUnusable,
                format_args!("string {string} states no {what}: it is not finite in millimetres"),
            );
        }
        option
    }

    /// The native option of the definition-space point from `index`, where
    /// the file states a coordinate of it.
    fn point(
        &self,
        index: usize,
        string: usize,
        what: &str,
        losses: &mut Vec<LossNote>,
    ) -> Option<NativeOption> {
        let (Some(i1), Some(i2), Some(end)) = (
            index.checked_add(1_usize),
            index.checked_add(2_usize),
            index.checked_add(3_usize),
        ) else {
            return None;
        };
        if !(index..end).any(|index| stated(self.record, index)) {
            return None;
        }
        let factor = self.space.factor?;
        let [x, y, z] =
            [index, i1, i2].map(|index| self.record.number_or(index, 0.0).unwrap_or(0.0) * factor);
        let option = FinitePoint3::new(Point3::new(x, y, z)).map(NativeOption::Point);
        if option.is_none() {
            self.loss(
                losses,
                IgesLossCode::NoteValueUnusable,
                format_args!("string {string} states no {what}: it is not finite in millimetres"),
            );
        }
        option
    }

    /// The facts of string `index` that no field of a note presentation
    /// holds, where the file states them.
    fn native_options(
        &self,
        index: usize,
        font: &Font,
        properties: &Properties,
        losses: &mut Vec<LossNote>,
    ) -> NativeOptions {
        let record = self.record;
        let mut options = NativeOptions::new();
        let (Some(start), Some(string)) = (
            string_start(self.entry.entity_type, index),
            index.checked_add(1_usize),
        ) else {
            return options;
        };
        let (Some(s1), Some(s2), Some(s3), Some(s4), Some(s6), Some(s7)) = (
            start.checked_add(1_usize),
            start.checked_add(2_usize),
            start.checked_add(3_usize),
            start.checked_add(4_usize),
            start.checked_add(6_usize),
            start.checked_add(7_usize),
        ) else {
            return options;
        };
        let mut put = |name: CodecName, option: Option<NativeOption>| {
            if let Some(option) = option {
                options.insert(name, option);
            }
        };
        let angle = |index: usize| record.number(index).and_then(angle_option);
        let flag = |index: usize| record.integer(index).map(integer_option);
        if self.entry.form != 0 {
            put(
                codec_name!("iges:note_form"),
                Some(integer_option(self.entry.form)),
            );
        }
        let set = || Some(NativeOption::Bool(Dimension::Literal(true)));
        match self.space.frame.as_ref().filter(|frame| frame.reflects()) {
            Some(Frame::Model(_)) => put(codec_name!("iges:reflected_plane"), set()),
            Some(Frame::Sheet { .. }) => put(codec_name!("iges:mirrored_on_sheet"), set()),
            None => {}
        }
        put(
            codec_name!("iges:box_width"),
            self.length(s1, string, "box width", losses),
        );
        let code = record.integer_or(s3, 1).unwrap_or(1);
        let new_note = self.entry.entity_type == 213;
        if code >= 0 && code != 1 && (new_note || font.family.is_none()) {
            put(codec_name!("iges:font_code"), Some(integer_option(code)));
        }
        if matches!(font.characters, 0 | 1001..=1003 | 2001) {
            put(
                codec_name!("iges:font_characters"),
                string_bytes(
                    self.entry.entity_type,
                    record,
                    index,
                    self.source.global.global_table(),
                )
                .and_then(text_option),
            );
        }
        match &font.modified {
            Some(Modified::Code(code)) => put(
                codec_name!("iges:modified_font_code"),
                Some(integer_option(*code)),
            ),
            Some(Modified::Named(name)) => put(
                codec_name!("iges:modified_font"),
                text_option(name.as_bytes()),
            ),
            None => {}
        }
        let slant = record
            .number_or(s4, std::f64::consts::FRAC_PI_2)
            .unwrap_or(std::f64::consts::FRAC_PI_2);
        let precision = self.source.global.real_precision();
        if (slant - std::f64::consts::FRAC_PI_2).abs()
            > record.number_uncertainty(s4, slant, precision)
        {
            put(codec_name!("iges:slant_angle"), angle(s4));
        }
        put(
            codec_name!("iges:mirror_flag"),
            record
                .integer(s6)
                .filter(|flag| *flag != 0)
                .map(integer_option),
        );
        if record.integer(s7) == Some(1) {
            put(codec_name!("iges:vertical_text"), set());
        }
        put(
            codec_name!("iges:intercharacter_spacing"),
            properties
                .spacing
                .map(|percent| NativeOption::Real(Dimension::Literal(percent))),
        );
        put(
            codec_name!("iges:underscore"),
            Properties::ranges(&properties.underscore, string),
        );
        put(
            codec_name!("iges:overscore"),
            Properties::ranges(&properties.overscore, string),
        );
        if !new_note {
            return options;
        }
        put(
            codec_name!("iges:containment_width"),
            self.length(1, string, "containment area width", losses),
        );
        put(
            codec_name!("iges:containment_height"),
            self.length(2, string, "containment area height", losses),
        );
        put(codec_name!("iges:justification"), flag(3));
        put(
            codec_name!("iges:containment_origin"),
            self.point(4, string, "containment area origin", losses),
        );
        put(codec_name!("iges:containment_angle"), angle(7));
        put(
            codec_name!("iges:baseline_origin"),
            self.point(8, string, "first base line origin", losses),
        );
        put(
            codec_name!("iges:interline_spacing"),
            self.length(11, string, "normal interline spacing", losses),
        );
        let Some(prefix) = start.checked_sub(NEW_STRING_PREFIX) else {
            return options;
        };
        let (Some(p1), Some(p3), Some(p4), Some(p6), Some(p7)) = (
            prefix.checked_add(1_usize),
            prefix.checked_add(3_usize),
            prefix.checked_add(4_usize),
            prefix.checked_add(6_usize),
            prefix.checked_add(7_usize),
        ) else {
            return options;
        };
        put(codec_name!("iges:variable_width_flag"), flag(prefix));
        put(
            codec_name!("iges:character_width"),
            self.length(p1, string, "character width", losses),
        );
        // The spacing of fixed-width characters is a length bounded below by
        // the negative character width; that of variable-width characters is
        // a factor with the default one.
        put(
            codec_name!("iges:character_spacing"),
            if record.integer_or(prefix, 0) == Some(1) {
                record
                    .number(p3)
                    .and_then(FiniteReal::new)
                    .map(|factor| NativeOption::Real(Dimension::Literal(factor)))
            } else {
                self.length(p3, string, "character spacing", losses)
            },
        );
        put(
            codec_name!("iges:line_spacing"),
            self.length(p4, string, "line spacing", losses),
        );
        put(codec_name!("iges:character_angle"), angle(p6));
        put(
            codec_name!("iges:control_codes"),
            record.string(p7).and_then(text_option),
        );
        put(
            codec_name!("iges:box_height"),
            self.length(s2, string, "box height", losses),
        );
        options
    }

    /// The start point and the rotation of the string whose character count
    /// is at `start`, in file units. A flag note states them for the first
    /// string of its note in place of the note, and the others keep their
    /// places relative to the first.
    fn start(&self, start: usize) -> Option<([f64; 3], f64)> {
        let of = |record: &ParameterRecord, indexes: [usize; 4]| {
            let [x, y, z, rotation] =
                indexes.map(|index| record.number_or(index, 0.0).unwrap_or(0.0));
            ([x, y, z], rotation)
        };
        let own = |start: usize| -> Option<([f64; 3], f64)> {
            Some(of(
                self.record,
                [
                    start.checked_add(8_usize)?,
                    start.checked_add(9_usize)?,
                    start.checked_add(10_usize)?,
                    start.checked_add(5_usize)?,
                ],
            ))
        };
        let (point, rotation) = own(start)?;
        let Some(flag) = self.flag else {
            return Some((point, rotation));
        };
        let (origin, flag_rotation) = of(flag, [1, 2, 3, 4]);
        let (first, first_rotation) = own(string_start(self.entry.entity_type, 0)?)?;
        let turn = flag_rotation - first_rotation;
        let (sine, cosine) = turn.sin_cos();
        let (x, y) = (point[0] - first[0], point[1] - first[1]);
        Some((
            [
                origin[0] + cosine * x - sine * y,
                origin[1] + sine * x + cosine * y,
                origin[2] + point[2] - first[2],
            ],
            rotation + turn,
        ))
    }

    fn strings(
        &self,
        properties: &Properties,
        pending: &mut Vec<PendingNote>,
        losses: &mut Vec<LossNote>,
    ) {
        let (entry, record, factor) = (self.entry, self.record, self.space.factor);
        let new_note = entry.entity_type == 213;
        let mut plane_unusable = false;
        for index in 0..string_count(entry, record) {
            let (Some(start), Some(string)) = (
                string_start(entry.entity_type, index),
                index.checked_add(1_usize),
            ) else {
                continue;
            };
            let Some(bytes) = string_bytes(
                entry.entity_type,
                record,
                index,
                self.source.global.global_table(),
            ) else {
                continue;
            };
            let Some(code_index) = start.checked_add(3_usize) else {
                continue;
            };
            let code = record.integer_or(code_index, 1).unwrap_or(1);
            let mut font = self.font(string, code, losses);
            if new_note && font.family.is_none() {
                // FONT names the style of the characters that CHRSET selects.
                font.family = start
                    .checked_sub(NEW_STRING_PREFIX)
                    .and_then(|prefix| prefix.checked_add(5_usize))
                    .and_then(|field| record.integer(field))
                    .and_then(font_family)
                    .map(str::to_owned);
            }
            let text = self.text(string, bytes, font.characters, losses);
            if !new_note
                && !font.widths
                && !start
                    .checked_add(1_usize)
                    .is_some_and(|field| stated(record, field))
            {
                self.loss(
                    losses,
                    IgesLossCode::NoteWidthNotStated,
                    format_args!(
                        "string {string} states no box width: the file leaves it out and the font \
                         does not give the character widths"
                    ),
                );
            }
            // The character height of a New General Note, and the box height
            // of a General Note, which is the height of its characters.
            let height_index = if new_note {
                start
                    .checked_sub(NEW_STRING_PREFIX)
                    .and_then(|prefix| prefix.checked_add(2_usize))
            } else {
                start.checked_add(2_usize)
            };
            let height = factor.zip(height_index).and_then(|(factor, height_index)| {
                PositiveLength::new(record.number_or(height_index, 0.0).unwrap_or(0.0) * factor)
            });
            if height.is_none() && factor.is_some() {
                self.loss(
                    losses,
                    IgesLossCode::NoteValueUnusable,
                    format_args!(
                        "string {string} states no text height: its {} height is not positive and \
                         finite in millimetres",
                        if new_note { "character" } else { "box" }
                    ),
                );
            }
            let native_options = self.native_options(index, &font, properties, losses);
            let placement = self
                .space
                .frame
                .as_ref()
                .zip(factor)
                .and_then(|(frame, factor)| {
                    let ([x, y, depth], rotation) = self.start(start)?;
                    let [x, y, depth] = [x, y, depth].map(|value| value * factor);
                    if !depth.is_finite() {
                        self.loss(
                            losses,
                            IgesLossCode::NoteValueUnusable,
                            format_args!(
                            "string {string} states no placement: its start depth is not finite \
                             in millimetres"
                        ),
                        );
                        return None;
                    }
                    let Some(mut placement) = frame.placement(depth) else {
                        plane_unusable = true;
                        return None;
                    };
                    let start_point = frame.point([x, y]);
                    if start_point.is_none() {
                        self.loss(
                            losses,
                            IgesLossCode::NoteValueUnusable,
                            format_args!(
                                "string {string} states no start point: it is not finite in \
                             millimetres"
                            ),
                        );
                    }
                    if let Placement::Plane {
                        at, rotation: turn, ..
                    }
                    | Placement::Drawing {
                        at, rotation: turn, ..
                    } = &mut placement
                    {
                        *at = start_point;
                        *turn = frame.angle(rotation);
                    }
                    Some(placement)
                });
            let mut presentation = Presentation::new(text, placement, self.semantics.to_vec());
            presentation.form = Some(PresentationForm::Note);
            if matches!(
                presentation.placement,
                Some(Placement::Plane { at: Some(_), .. } | Placement::Drawing { at: Some(_), .. })
            ) {
                presentation.anchor = Some(TextAnchor {
                    horizontal: HorizontalAnchor::Left,
                    vertical: VerticalAnchor::Baseline,
                });
            }
            presentation.text_style =
                (height.is_some() || font.family.is_some()).then_some(TextStyle {
                    height,
                    font_family: font.family,
                    ..TextStyle::new()
                });
            let mut annotation = PmiAnnotation::new(
                crate::ids::pmi(&Stem::directory(entry.sequence).slot(string)),
                Vec::new(),
                PmiDefinition::Presentation(presentation),
            );
            annotation.name.clone_from(&properties.name);
            annotation.visible = Some(self.visible);
            annotation.native_options = native_options;
            pending.push(PendingNote::new(
                entry,
                annotation,
                format!("string {string} of the note"),
            ));
        }
        if plane_unusable {
            self.loss(
                losses,
                IgesLossCode::NotePlacementNotStated,
                format_args!(
                    "the note's transformation gives no finite text plane, so its strings state \
                     no placement"
                ),
            );
        }
    }
}

/// The geometry of the model that annotations name.
struct Geometry<'a> {
    curves: HashSet<&'a str>,
    surfaces: HashSet<&'a str>,
    points: HashSet<&'a str>,
    faces: HashSet<&'a str>,
    bodies: HashSet<&'a str>,
}

impl<'a> Geometry<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let geometry = &ir.geometry;
        Self {
            curves: geometry
                .curves
                .iter()
                .map(|item| item.id.as_str())
                .collect(),
            surfaces: geometry
                .surfaces
                .iter()
                .map(|item| item.id.as_str())
                .collect(),
            points: geometry
                .points
                .iter()
                .map(|item| item.id.as_str())
                .collect(),
            faces: geometry.faces.iter().map(|item| item.id.as_str()).collect(),
            bodies: geometry
                .bodies
                .iter()
                .map(|item| item.id.as_str())
                .collect(),
        }
    }

    /// The curve of the entity `sequence`.
    fn curve(&self, sequence: u32) -> Option<CurveId> {
        Some(crate::ids::curve(&Stem::directory(sequence)))
            .filter(|curve| self.curves.contains(curve.as_str()))
    }

    /// The record of the entity `sequence` that a dimension measures.
    fn target(&self, sequence: u32) -> Option<PmiTarget> {
        let stem = Stem::directory(sequence);
        if let Some(curve) = self.curve(sequence) {
            return Some(PmiTarget::Curve { curve });
        }
        let point = crate::ids::point(&stem);
        if self.points.contains(point.as_str()) {
            return Some(PmiTarget::Point { point });
        }
        let face = crate::ids::face(&stem);
        if self.faces.contains(face.as_str()) {
            return Some(PmiTarget::Face { face });
        }
        let surface = crate::ids::surface(&stem);
        if self.surfaces.contains(surface.as_str()) {
            return Some(PmiTarget::Surface { surface });
        }
        let body = crate::ids::body(&stem);
        self.bodies
            .contains(body.as_str())
            .then_some(PmiTarget::Body { body })
    }

    /// Links `pending` to the geometry that it measures and draws, and
    /// charges what the model does not hold.
    fn link(&self, pending: &mut PendingNote, losses: &mut Vec<LossNote>) {
        let mut missing = Vec::new();
        for sequence in &pending.measured {
            match self.target(*sequence) {
                Some(target) => pending.annotation.targets.push(InstanceTarget::new(target)),
                None => missing.push(*sequence),
            }
        }
        if let PmiDefinition::Presentation(presentation) = &mut pending.annotation.definition {
            for sequence in &pending.strokes {
                match self.curve(*sequence) {
                    Some(curve) => presentation.curves.push(curve),
                    None => missing.push(*sequence),
                }
            }
            presentation.curves.extend(
                pending
                    .witnesses
                    .iter()
                    .filter_map(|sequence| self.curve(*sequence)),
            );
        }
        if missing.is_empty() {
            return;
        }
        pending.annotation.unstated = Some(Unstated::Members);
        let names = missing
            .iter()
            .map(|sequence| format!("D{sequence}"))
            .collect::<Vec<_>>()
            .join(" and ");
        losses.push(
            IgesLossCode::AnnotationGeometryNotStated
                .note(format!(
                    "{} does not name {names}, which the model does not hold",
                    pending.what
                ))
                .with_provenance(pending.provenance.clone()),
        );
    }
}

/// States each annotation of `pending` that the entity budget left by every
/// other record admits, in order, one entity each and one for each line
/// segment that it alone draws, each color of one, and each layer that these
/// need. A dimension takes one entity and comes before the presentations that
/// depict it, so where it is refused they are refused too.
pub(crate) fn admit(
    ir: &mut CadIr,
    mut pending: Vec<PendingNote>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) {
    if pending.iter().any(|pending| {
        !(pending.measured.is_empty() && pending.strokes.is_empty() && pending.witnesses.is_empty())
    }) {
        let geometry = Geometry::new(ir);
        for pending in &mut pending {
            geometry.link(pending, losses);
        }
    }
    let mut layers = Layers::of(ir);
    for PendingNote {
        mut annotation,
        what,
        segments,
        levels,
        bindings,
        provenance,
        ..
    } in pending
    {
        let new_layers = levels
            .keys()
            .filter(|level| !layers.states(**level))
            .count();
        let entities = [segments.len(), new_layers, bindings.len(), 1]
            .into_iter()
            .map(cadmpeg_core::decode::u64_from_index)
            .sum();
        if !crate::entities::admit_last(ctx, losses, entities, "admit IGES annotation", |reason| {
            IgesLossCode::NoteNotStated
                .note(format!("{what} {reason}"))
                .with_provenance(provenance)
        }) {
            continue;
        }
        if let PmiDefinition::Presentation(presentation) = &mut annotation.definition {
            presentation
                .curves
                .extend(segments.iter().map(|segment| segment.id.clone()));
        }
        ir.geometry.curves.extend(segments);
        ir.model.appearance_bindings.extend(bindings);
        for (level, curves) in levels {
            layers.add(ir, level, curves);
        }
        ir.model.pmi.push(annotation);
    }
}

#[cfg(test)]
mod tests;
