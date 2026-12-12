// SPDX-License-Identifier: Apache-2.0
//! Model-space Type 212 General Notes as note presentations.

use super::super::drawing::{drawing_property_value, DrawingPropertyValue};
use super::super::geometry::resolve_transform;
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

/// Whether a positive font code selects a symbol or drafting font, whose
/// codes are display symbols.
fn symbol_font(code: i64) -> bool {
    matches!(code, 0 | 1001..=1003)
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

/// The text of four hexadecimal digits a character, the JIS row and column
/// each biased by 0x20, through the JIS X 0208 table; `None` for a cell
/// outside the rows of JIS C 6226 (1 through 8 and 16 through 84).
fn kanji_text(text: &[u8]) -> Option<String> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut bytes = Vec::new();
    for (index, pair) in text.chunks_exact(2).enumerate() {
        let value = std::str::from_utf8(pair)
            .ok()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .filter(|value| (0x21..=0x7e).contains(value))?;
        if index % 2 == 0 && !matches!(value - 0x20, 1..=8 | 16..=84) {
            return None;
        }
        bytes.push(value + 0x80);
    }
    encoding_rs::EUC_JP
        .decode_without_bom_handling_and_without_replacement(&bytes)
        .map(std::borrow::Cow::into_owned)
}

/// For each Type 212 note that a drawing, dimension, flag note, label, or
/// symbol of an admitted form points to, the Directory sequence of the first
/// such entity.
fn note_owners(
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeMap<u32, u32> {
    let mut owners = BTreeMap::new();
    for entry in entries.values() {
        let Some(record) = records.get(&entry.sequence) else {
            continue;
        };
        let mut add = |index: usize| {
            if let Some(note) = record
                .integer(index)
                .and_then(|value| u32::try_from(value).ok())
            {
                owners.entry(note).or_insert(entry.sequence);
            }
        };
        let annotation = super::classify(entry.entity_type, entry.form).is_some();
        match entry.entity_type {
            202 | 204 | 206 | 210 | 216 | 218 | 220 | 222 | 228 if annotation => add(1),
            208 if annotation => add(5),
            404 if matches!(entry.form, 0 | 1) => {
                let width = if entry.form == 1 { 4 } else { 3 };
                let Some(count_index) = record
                    .count(1)
                    .unwrap_or_default()
                    .checked_mul(width)
                    .and_then(|span| span.checked_add(2))
                else {
                    continue;
                };
                for offset in 1..=record.count(count_index).unwrap_or_default() {
                    if let Some(index) = count_index.checked_add(offset) {
                        add(index);
                    }
                }
            }
            _ => {}
        }
    }
    owners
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
/// note into `sink`: a note that no entity owns and that is not physically
/// dependent in model space, and a note whose owner is not decoded with no
/// placement. A note of a decoded owner is part of that owner.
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
    for entry in entries
        .values()
        .copied()
        .filter(|entry| entry.entity_type == 212 && decoded.contains(&entry.sequence))
    {
        let owner = owners.get(&entry.sequence).copied();
        let undecoded_owner = match owner {
            Some(owner) if decoded.contains(&owner) || sink.decoded.contains(&owner) => continue,
            Some(owner) => Some(owner),
            None if entry.status.is_physically_dependent() => continue,
            None => None,
        };
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        let transform = match resolve_transform(
            entry.transform,
            entries,
            records,
            global.length_factor_mm(),
            global.real_precision(),
            &mut BTreeSet::new(),
            ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                error.non_resource()?;
                continue;
            }
        };
        let note = Note {
            entry,
            record,
            records,
            entries,
            transform: undecoded_owner.is_none().then_some(transform),
            global,
        };
        if let Some(owner) = undecoded_owner {
            note.loss(
                losses,
                IgesLossCode::NotePlacementNotStated,
                format_args!(
                    "the note is part of D{owner}, which is not decoded, so its strings state no \
                     placement"
                ),
            );
        }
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
        let Some(TrailingPointerAnalysis::Unambiguous(groups)) =
            trailing_pointer_analysis.get(&self.entry.sequence)
        else {
            return None;
        };
        let mut names = Vec::new();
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
                    names.push(
                        self.records
                            .get(sequence)
                            .and_then(|record| drawing_property_value(15, record)),
                    );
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
        let mut valid = names.iter().flatten();
        let first = valid.next()?;
        if valid.any(|name| name != first) {
            self.loss(
                losses,
                IgesLossCode::NotePropertyNotStated,
                format_args!("the note's Type 406 Form 15 names do not state one name"),
            );
            return None;
        }
        let DrawingPropertyValue::Name(name) = first else {
            return None;
        };
        Some(String::from_utf8_lossy(name).into_owned())
    }

    /// The font of string `string`, whose font code is `code`.
    fn font(&self, string: usize, code: i64, losses: &mut Vec<LossNote>) -> Font {
        if code >= 0 {
            let family = font_family(code);
            return Font {
                widths: family.is_some() || symbol_font(code),
                family: family.map(str::to_owned),
                characters: code,
            };
        }
        let font = code
            .checked_neg()
            .and_then(|sequence| u32::try_from(sequence).ok())
            .and_then(|sequence| self.records.get(&sequence));
        let modified = font
            .and_then(|font| font.integer(3))
            .filter(|code| *code > 0);
        let family = font
            .and_then(|font| font.string(2))
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .or_else(|| modified.and_then(font_family).map(str::to_owned));
        if let Some(modified) = modified {
            self.loss(
                losses,
                IgesLossCode::NoteFontNotStated,
                format_args!(
                    "string {string}: its Type 310 font modifies the font of code {modified}, \
                     and the modification is not stated"
                ),
            );
        }
        if family.is_none() {
            self.loss(
                losses,
                IgesLossCode::NoteFontNotStated,
                format_args!(
                    "string {string} states no font family: its Type 310 font has no name"
                ),
            );
        }
        Font {
            family,
            characters: modified.unwrap_or(1),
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
            2001 => (
                kanji_text(bytes),
                "its bytes are not characters of JIS C 6226 in font code 2001",
            ),
            3001 => (
                latin1_text(bytes),
                "its bytes are not characters of font code 3001",
            ),
            _ => (Some(String::from_utf8_lossy(bytes).into_owned()), ""),
        };
        if text.is_none() {
            self.loss(
                losses,
                IgesLossCode::NoteTextNotStated,
                format_args!("string {string} states no text: {reason}"),
            );
        } else if code == 2001 {
            self.loss(
                losses,
                IgesLossCode::NoteTextEditionAssumed,
                format_args!(
                    "string {string} is read with the JIS X 0208 table; JIS C 6226, which IGES \
                     5.3 names, is an earlier edition of it"
                ),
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
            let Some(bytes) = record.string_or_empty(start + 11) else {
                continue;
            };
            let code = record.integer_or(start + 3, 1).unwrap_or(1);
            if bytes.is_empty() || (code == 2001 && bytes == b" ") {
                continue;
            }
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
