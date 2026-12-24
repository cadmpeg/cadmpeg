// SPDX-License-Identifier: Apache-2.0
//! Model-space Type 212 General Notes as note presentations.

use super::super::geometry::resolve_transform;
use super::super::properties::{attached_property, property_value, PropertyRead, PropertyValue};
use crate::directory::DirectoryEntry;
use crate::global::ProjectedGlobal;
use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm,
    TextAnchor, TextStyle, VerticalAnchor,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

/// The parameters of one text string of a General Note.
const STRING_WIDTH: usize = 12;

/// A note presentation that waits for the entity budget that every other
/// record leaves.
pub(crate) struct PendingNote {
    annotation: PmiAnnotation,
    string: usize,
    provenance: cadmpeg_ir::SourceProvenance,
}

/// What the note pass reads from the passes before it and where it puts
/// its presentations.
pub(crate) struct Sink<'a> {
    /// The note presentations, for [`admit`].
    pub(crate) pending: &'a mut Vec<PendingNote>,
    /// The entities that the passes before the annotation pass decoded.
    pub(crate) decoded: &'a BTreeSet<u32>,
    /// The trailing pointer analysis of each Parameter Data record.
    pub(crate) trailing_pointer_analysis: &'a BTreeMap<u32, TrailingPointerAnalysis>,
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

/// The entities that name Type 212 notes.
struct Owners {
    /// For each note, the drawings, dimensions, flag notes, labels, and
    /// symbols of an admitted form that name it, in Directory order.
    of: BTreeMap<u32, Vec<u32>>,
    /// The entities that a Type 404 drawing lists among its annotations.
    listed: BTreeSet<u32>,
}

fn note_owners(
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> Owners {
    let mut owners = Owners {
        of: BTreeMap::new(),
        listed: BTreeSet::new(),
    };
    for entry in entries.values() {
        let Some(record) = records.get(&entry.sequence) else {
            continue;
        };
        let pointer = |index: usize| {
            record
                .integer(index)
                .and_then(|value| u32::try_from(value).ok())
        };
        let annotation = super::classify(entry.entity_type, entry.form).is_some();
        let named: Vec<u32> = match entry.entity_type {
            202 | 204 | 206 | 210 | 216 | 218 | 220 | 222 | 228 if annotation => {
                pointer(1).into_iter().collect()
            }
            208 if annotation => pointer(5).into_iter().collect(),
            404 if matches!(entry.form, 0 | 1) => {
                let width = if entry.form == 1 { 4 } else { 3 };
                let views = match record.count(1) {
                    Some(views) => views,
                    None if record.integer_or(1, 0) == Some(0) => 0,
                    None => continue,
                };
                let Some(count_index) = views
                    .checked_mul(width)
                    .and_then(|span| span.checked_add(2))
                else {
                    continue;
                };
                let listed = (1..=record.count(count_index).unwrap_or_default())
                    .filter_map(|offset| count_index.checked_add(offset).and_then(pointer))
                    .collect::<Vec<_>>();
                owners.listed.extend(listed.iter().copied());
                listed
            }
            _ => continue,
        };
        for note in named {
            owners.of.entry(note).or_default().push(entry.sequence);
        }
    }
    owners
}

/// The text bytes of string `index` of the note `record`, or `None` for a
/// string that states nothing: one with no characters, or the Kanji null
/// string of one blank.
fn string_bytes(record: &ParameterRecord, index: usize) -> Option<&[u8]> {
    let start = 2 + index * STRING_WIDTH;
    let bytes = record.string_or_empty(start + 11)?;
    let code = record.integer_or(start + 3, 1).unwrap_or(1);
    (!bytes.is_empty() && (code != 2001 || bytes != b" ")).then_some(bytes)
}

/// The plane of the text of a note whose definition space `transform` places
/// in model space: through the definition-space point `(0, 0, depth)`, with
/// the transformation's first two axes, orthonormalized, as its x and y axes
/// and their cross product as its normal.
fn text_plane(transform: Transform, depth: f64) -> Option<Transform> {
    let rows = transform.affine_rows();
    let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    let unit = |vector: [f64; 3]| {
        let length = dot(vector, vector).sqrt();
        length
            .is_normal()
            .then(|| vector.map(|component| component / length))
    };
    let x = unit(column(0))?;
    let along = dot(column(1), x);
    let y = unit([0, 1, 2].map(|index| column(1)[index] - along * x[index]))?;
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    let origin = transform.apply_point(Point3::new(0.0, 0.0, depth))?.get();
    Transform::affine([
        [x[0], y[0], z[0], origin.x],
        [x[1], y[1], z[1], origin.y],
        [x[2], y[2], z[2], origin.z],
    ])
    .filter(Transform::is_proper_rigid)
}

/// Builds a note presentation for each text string of each decoded Type 212
/// note into `sink`. A note that a decoded entity names is part of that
/// entity; a note that only entities that are not decoded name is stated,
/// with no placement where it lies in drawing space.
pub(super) fn project(
    records: &BTreeMap<u32, &ParameterRecord>,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    decoded: &BTreeSet<u32>,
    sink: &mut Sink<'_>,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let owners = note_owners(entries, records);
    let is_decoded = |sequence: &u32| decoded.contains(sequence) || sink.decoded.contains(sequence);
    for entry in entries
        .values()
        .copied()
        .filter(|entry| entry.entity_type == 212 && decoded.contains(&entry.sequence))
    {
        let owner_loss = |losses: &mut Vec<LossNote>, message: std::fmt::Arguments<'_>| {
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::NoteOwnerNotStated,
                message,
            );
        };
        let named_by = owners
            .of
            .get(&entry.sequence)
            .map_or(&[][..], Vec::as_slice);
        if named_by.iter().any(is_decoded) {
            continue;
        }
        let dependent = entry.status.is_physically_dependent();
        if named_by.is_empty() && dependent {
            continue;
        }
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        if !(0..record.count(1).unwrap_or_default())
            .any(|index| string_bytes(record, index).is_some())
        {
            continue;
        }
        let drawing_space = owners.listed.contains(&entry.sequence)
            || named_by.iter().any(|owner| owners.listed.contains(owner));
        let resolve = |sequence: i64| {
            resolve_transform(
                sequence,
                entries,
                records,
                global.length_factor_mm(),
                global.real_precision(),
                &mut BTreeSet::new(),
                ctx,
            )
        };
        let own = match resolve(entry.transform) {
            Ok(transform) => transform,
            Err(error) => {
                error.non_resource()?;
                continue;
            }
        };
        // A physically dependent note takes the matrix of the entity it is
        // part of after its own (IGES 5.3 §3.2.3).
        let parent = named_by
            .first()
            .copied()
            .filter(|_| dependent && !drawing_space);
        let transform = match parent.and_then(|parent| entries.get(&parent)) {
            Some(parent) => match resolve(parent.transform) {
                Ok(matrix) => matrix.compose(own).ok(),
                Err(error) => {
                    error.non_resource()?;
                    None
                }
            },
            None => Some(own),
        };
        if !named_by.is_empty() {
            let names = named_by
                .iter()
                .map(|owner| format!("D{owner}"))
                .collect::<Vec<_>>()
                .join(" and ");
            let which = if named_by.len() == 1 {
                "which is"
            } else {
                "which are"
            };
            let outcome = if drawing_space {
                "and lies in drawing space, so its strings state no placement"
            } else if transform.is_none() {
                "and its matrix does not compose with the note's, so its strings state no \
                 placement"
            } else {
                "so its strings are stated on their own"
            };
            owner_loss(
                losses,
                format_args!("the note is part of {names}, {which} not decoded, {outcome}"),
            );
        }
        let reflects = transform
            .is_some_and(|transform| transform.orientation().is_some_and(|sign| sign < 0.0));
        if reflects && !drawing_space {
            crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::NotePlacementNotStated,
                format_args!(
                    "the note's transformation reflects, and a note presentation states no \
                     mirrored placement, so its strings state no placement"
                ),
            );
        }
        let note = Note {
            entry,
            record,
            records,
            entries,
            fonts: sink.decoded,
            transform: transform.filter(|_| !drawing_space && !reflects),
            global,
        };
        let name = note.properties(sink.trailing_pointer_analysis, losses);
        note.strings(name.as_deref(), sink.pending, losses);
    }
    Ok(())
}

/// The font of one string: its family, the font code whose characters its
/// text bytes are, and whether the font gives the box width.
struct Font {
    family: Option<String>,
    characters: i64,
    widths: bool,
}

/// One note and what its strings read besides its own record.
struct Note<'a> {
    entry: &'a DirectoryEntry,
    record: &'a ParameterRecord,
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    entries: &'a BTreeMap<u32, &'a DirectoryEntry>,
    /// The entities, Type 310 fonts among them, that the passes before the
    /// annotation pass decoded.
    fonts: &'a BTreeSet<u32>,
    /// The placement of the note's definition space, or `None` where its
    /// strings state no placement.
    transform: Option<Transform>,
    global: &'a ProjectedGlobal,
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

    /// The name that the note's Type 406 Form 15 properties state, after
    /// charging each property of the note that its presentations do not
    /// state.
    fn properties(
        &self,
        trailing_pointer_analysis: &BTreeMap<u32, TrailingPointerAnalysis>,
        losses: &mut Vec<LossNote>,
    ) -> Option<String> {
        let groups = match trailing_pointer_analysis.get(&self.entry.sequence) {
            Some(TrailingPointerAnalysis::Unambiguous(groups)) => groups,
            None
            | Some(
                TrailingPointerAnalysis::Macro
                | TrailingPointerAnalysis::Ambiguous { candidates: 0, .. },
            ) => return None,
            Some(_) => {
                self.loss(
                    losses,
                    IgesLossCode::NotePropertyNotStated,
                    format_args!(
                        "the property pointers of the note do not read, so its name and \
                         properties are not stated"
                    ),
                );
                return None;
            }
        };
        for sequence in groups.properties() {
            let Some(property) = self
                .entries
                .get(sequence)
                .filter(|property| property.entity_type == 406)
            else {
                continue;
            };
            let what = match property.form {
                15 => {
                    if self
                        .records
                        .get(sequence)
                        .and_then(|record| property_value(15, record))
                        .is_none()
                    {
                        self.loss(
                            losses,
                            IgesLossCode::NotePropertyNotStated,
                            format_args!("the note's name property D{sequence} does not read"),
                        );
                    }
                    continue;
                }
                18 => "intercharacter spacing",
                34 => "underscore",
                35 => "overscore",
                _ => continue,
            };
            self.loss(
                losses,
                IgesLossCode::NotePropertyNotStated,
                format_args!(
                    "the note's {what} property D{sequence} (Type 406 Form {}) is not stated",
                    property.form
                ),
            );
        }
        match attached_property(groups.properties(), 15, self.entries, self.records) {
            PropertyRead::Value {
                value: PropertyValue::Name(name),
                ..
            } => Some(String::from_utf8_lossy(name).into_owned()),
            PropertyRead::Conflicting => {
                self.loss(
                    losses,
                    IgesLossCode::NotePropertyNotStated,
                    format_args!("the note's Type 406 Form 15 names do not state one name"),
                );
                None
            }
            _ => None,
        }
    }

    /// The font of string `string`, whose font code is `code`.
    fn font(&self, string: usize, code: i64, losses: &mut Vec<LossNote>) -> Font {
        if code >= 0 {
            let family = font_family(code);
            return Font {
                widths: family.is_some(),
                family: family.map(str::to_owned),
                characters: code,
            };
        }
        let Some(sequence) = code
            .checked_neg()
            .and_then(|sequence| u32::try_from(sequence).ok())
            .filter(|sequence| self.fonts.contains(sequence))
        else {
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
                widths: false,
            };
        };
        let family = self
            .records
            .get(&sequence)
            .and_then(|font| font.string(2))
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned());
        let mut base = None;
        let mut first_hop = None;
        let mut current = sequence;
        for _ in 0..=self.fonts.len() {
            match self.records.get(&current).and_then(|font| font.integer(3)) {
                Some(code) if code > 0 => {
                    base = Some(code);
                    break;
                }
                Some(pointer) if pointer < 0 => {
                    let Some(next) = pointer
                        .checked_neg()
                        .and_then(|sequence| u32::try_from(sequence).ok())
                    else {
                        break;
                    };
                    first_hop.get_or_insert(next);
                    if !self.fonts.contains(&next) {
                        break;
                    }
                    current = next;
                }
                _ => break,
            }
        }
        let modified = match (base, first_hop) {
            (Some(code), _) => Some(format!("the font of code {code}")),
            (None, Some(font)) => Some(format!("the Type 310 font D{font}")),
            (None, None) => None,
        };
        if let Some(modified) = modified {
            self.loss(
                losses,
                IgesLossCode::NoteFontNotStated,
                format_args!(
                    "string {string}: its Type 310 font modifies {modified}, and the \
                     modification is not stated"
                ),
            );
        }
        Font {
            family,
            characters: base.unwrap_or(1),
            widths: false,
        }
    }

    /// The text of string `string`, whose bytes are `bytes` in the characters
    /// of font code `code`.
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

    fn strings(
        &self,
        name: Option<&str>,
        pending: &mut Vec<PendingNote>,
        losses: &mut Vec<LossNote>,
    ) {
        let (entry, record) = (self.entry, self.record);
        if entry.form != 0 {
            self.loss(
                losses,
                IgesLossCode::NoteStringRelationNotStated,
                format_args!(
                    "the relation that note form {} gives its strings is not stated; each string \
                     is a note of its own",
                    entry.form
                ),
            );
        }
        let factor = self.global.length_factor_mm();
        let precision = self.global.real_precision();
        let mut plane_unusable = false;
        for index in 0..record.count(1).unwrap_or_default() {
            let start = 2 + index * STRING_WIDTH;
            let Some(bytes) = string_bytes(record, index) else {
                continue;
            };
            let code = record.integer_or(start + 3, 1).unwrap_or(1);
            let string = index + 1;
            let font = self.font(string, code, losses);
            let text = self.text(string, bytes, font.characters, losses);
            if !font.widths {
                self.loss(
                    losses,
                    IgesLossCode::NoteWidthNotStated,
                    format_args!(
                        "string {string} states no box width: its font does not give the \
                         character widths"
                    ),
                );
            }
            let height =
                PositiveLength::new(record.number_or(start + 2, 0.0).unwrap_or(0.0) * factor);
            if height.is_none() {
                self.loss(
                    losses,
                    IgesLossCode::NoteValueUnusable,
                    format_args!(
                        "string {string} states no text height: its box height is not positive \
                         and finite in millimetres"
                    ),
                );
            }
            let slant = record
                .number_or(start + 4, std::f64::consts::FRAC_PI_2)
                .unwrap_or(std::f64::consts::FRAC_PI_2);
            if (slant - std::f64::consts::FRAC_PI_2).abs()
                > record.number_uncertainty(start + 4, slant, precision)
            {
                self.loss(
                    losses,
                    IgesLossCode::NoteSlantNotStated,
                    format_args!(
                        "string {string} is slanted at {slant} radians, which is not stated"
                    ),
                );
            }
            let mirror = record.integer_or(start + 6, 0).unwrap_or(0);
            if mirror != 0 {
                self.loss(
                    losses,
                    IgesLossCode::NoteMirrorNotStated,
                    format_args!(
                        "string {string} is mirrored (flag {mirror}), which is not stated"
                    ),
                );
            }
            if record.integer_or(start + 7, 0).unwrap_or(0) == 1 {
                self.loss(
                    losses,
                    IgesLossCode::NoteVerticalTextNotStated,
                    format_args!("string {string} is vertical text, which is not stated"),
                );
            }
            let rotation = record.number_or(start + 5, 0.0).unwrap_or(0.0);
            let [x, y, depth] = [start + 8, start + 9, start + 10]
                .map(|index| record.number_or(index, 0.0).unwrap_or(0.0) * factor);
            let placement = self.transform.and_then(|transform| {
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
                let Some(plane) = text_plane(transform, depth) else {
                    plane_unusable = true;
                    return None;
                };
                let at = FiniteVector::new([x, y]);
                if at.is_none() {
                    self.loss(
                        losses,
                        IgesLossCode::NoteValueUnusable,
                        format_args!(
                            "string {string} states no start point: it is not finite in \
                             millimetres"
                        ),
                    );
                }
                Some(Placement::Plane {
                    plane,
                    at,
                    rotation: Angle::new(rotation),
                })
            });
            let mut presentation = Presentation::new(text, placement, Vec::new());
            presentation.form = Some(PresentationForm::Note);
            if matches!(
                presentation.placement,
                Some(Placement::Plane { at: Some(_), .. })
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
                });
            let mut annotation = PmiAnnotation::new(
                crate::ids::pmi(&Stem::directory(entry.sequence).slot(string)),
                Vec::new(),
                PmiDefinition::Presentation(presentation),
            );
            annotation.name = name.map(str::to_owned);
            annotation.visible = Some(entry.status.is_visible());
            pending.push(PendingNote {
                annotation,
                string,
                provenance: entry.loss_provenance(),
            });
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

/// States each note presentation of `pending` that the entity budget left by
/// every other record admits, in order, one entity each.
pub(crate) fn admit(
    ir: &mut CadIr,
    pending: Vec<PendingNote>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) {
    for PendingNote {
        annotation,
        string,
        provenance,
    } in pending
    {
        if ctx
            .admit_optional(0, 1, "admit IGES note presentation")
            .is_err()
        {
            losses.push(
                IgesLossCode::NoteNotStated
                    .note(format!(
                        "string {string} of the note is not stated: the entities budget left by \
                         the model cannot hold it"
                    ))
                    .with_provenance(provenance),
            );
            continue;
        }
        ir.model.pmi.push(annotation);
    }
}

#[cfg(test)]
mod tests;
