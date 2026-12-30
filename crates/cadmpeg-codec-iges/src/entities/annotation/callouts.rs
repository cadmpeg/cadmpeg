// SPDX-License-Identifier: Apache-2.0
//! Dimensions, labels, and symbols: their semantic dimensions, their leaders,
//! and their lines.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::frame::Space;
use super::notes::{angle_option, integer_option, length_option, text_option, PendingNote, Source};
use crate::directory::DirectoryEntry;
use crate::entities::properties::{property_value, PropertyValue};
use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TrailingPointerAnalysis};
use cadmpeg_ir::codec_name;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::display::NumberFormat;
use cadmpeg_ir::pmi::{
    DimensionDisplay, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity,
    PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};
use std::collections::{BTreeMap, BTreeSet};

/// How far, relative to its size, a drawn measure can lie from the value of a
/// dimension beyond the rounding of the written number.
const EPS_DRAWN_MEASURE_RELATIVE: f64 = 1.0e-9;

/// The components of a dimension, flag note, label, or symbol, by Directory
/// sequence.
#[derive(Debug, Default)]
pub(super) struct Parts {
    pub(super) note: Option<u32>,
    leaders: Vec<u32>,
    witnesses: Vec<u32>,
    /// The curves that the annotation draws besides its leaders and witness
    /// lines.
    strokes: Vec<u32>,
    /// The index of the x coordinate of the arc centre or angle vertex.
    centre: Option<usize>,
}

impl Parts {
    /// The components that `record`, the Parameter Data of `entry`, names, or
    /// `None` for an entity of no such type and form.
    pub(super) fn of(entry: &DirectoryEntry, record: &ParameterRecord) -> Option<Self> {
        super::classify(entry.entity_type, entry.form)?;
        let one = |index: usize| super::super::pointer(record, index);
        let some = |indexes: &[usize]| {
            indexes
                .iter()
                .filter_map(|index| one(*index))
                .collect::<Vec<_>>()
        };
        let list = |count_index: usize| {
            let Some(count) = record.count(count_index) else {
                return Vec::new();
            };
            let Some(start) = count_index.checked_add(1_usize) else {
                return Vec::new();
            };
            let Some(end) = start.checked_add(count) else {
                return Vec::new();
            };
            (start..end).filter_map(one).collect::<Vec<_>>()
        };
        Some(match (entry.entity_type, entry.form) {
            (202, _) => Self {
                note: one(1),
                leaders: some(&[7, 8]),
                witnesses: some(&[2, 3]),
                centre: Some(4),
                ..Self::default()
            },
            (204, _) => Self {
                note: one(1),
                leaders: some(&[4, 5]),
                witnesses: some(&[6, 7]),
                strokes: some(&[2, 3]),
                ..Self::default()
            },
            (206, _) => Self {
                note: one(1),
                leaders: some(&[2, 3]),
                centre: Some(4),
                ..Self::default()
            },
            (208, _) => Self {
                note: one(5),
                leaders: list(6),
                ..Self::default()
            },
            (210, _) => Self {
                note: one(1),
                leaders: list(2),
                ..Self::default()
            },
            (216, _) => Self {
                note: one(1),
                leaders: some(&[2, 3]),
                witnesses: some(&[4, 5]),
                ..Self::default()
            },
            // Form 0 names one component, a witness line or a leader. Each
            // kind is read by its own type.
            (218, 0) => Self {
                note: one(1),
                leaders: some(&[2]),
                witnesses: some(&[2]),
                ..Self::default()
            },
            (218, _) => Self {
                note: one(1),
                leaders: some(&[3]),
                witnesses: some(&[2]),
                ..Self::default()
            },
            (220, _) => Self {
                note: one(1),
                leaders: some(&[2]),
                strokes: some(&[3]),
                ..Self::default()
            },
            (222, form) => Self {
                note: one(1),
                leaders: some(if form == 1 { &[2, 5] } else { &[2] }),
                centre: Some(3),
                ..Self::default()
            },
            (228, _) => {
                let geometry = record.count(2).unwrap_or_default();
                let leaders = geometry.checked_add(3_usize).map_or_else(Vec::new, list);
                Self {
                    note: one(1),
                    leaders,
                    strokes: list(2),
                    ..Self::default()
                }
            }
            _ => return None,
        })
    }

    /// The note, the leaders, and the witness lines, each once.
    pub(super) fn annotations(&self) -> BTreeSet<u32> {
        self.note
            .iter()
            .chain(&self.leaders)
            .chain(&self.witnesses)
            .copied()
            .collect()
    }

    /// The curves that the annotation draws besides its leaders and witness
    /// lines.
    pub(super) fn strokes(&self) -> &[u32] {
        &self.strokes
    }

    /// The component that gives the definition space of them all: components
    /// of one dimension name one matrix.
    pub(super) fn first(&self) -> Option<u32> {
        self.note
            .or_else(|| self.leaders.first().copied())
            .or_else(|| self.strokes.first().copied())
    }
}

/// The kind of the semantic dimension that the entity `entry` states, or
/// `None` where it states none.
pub(super) fn dimension_kind(entry: &DirectoryEntry) -> Option<PmiDimensionKind> {
    Some(match (entry.entity_type, entry.form) {
        (202, _) => PmiDimensionKind::Angular,
        (204, _) => PmiDimensionKind::CurveLength { path: Vec::new() },
        (206, _) | (216, 1) => PmiDimensionKind::Diameter,
        (216, 0) => PmiDimensionKind::Linear,
        (216, 2) | (222, _) => PmiDimensionKind::Radius,
        (218, _) => PmiDimensionKind::Ordinate,
        _ => return None,
    })
}

/// The annotation id of the entity of Directory sequence `sequence`.
fn annotation_id(sequence: u32) -> PmiId {
    crate::ids::pmi(&Stem::directory(sequence))
}

/// The ids of the semantic dimensions among `owners`.
pub(super) fn semantics<'a>(owners: impl Iterator<Item = &'a DirectoryEntry>) -> Vec<PmiId> {
    owners
        .filter(|owner| dimension_kind(owner).is_some())
        .map(|owner| annotation_id(owner.sequence))
        .collect()
}

/// Points in one plane of constant depth, in file units.
struct Path {
    depth: f64,
    points: Vec<[f64; 2]>,
}

fn pair(record: &ParameterRecord, index: usize) -> Option<[f64; 2]> {
    Some([
        record.number(index)?,
        record.number(index.checked_add(1_usize)?)?,
    ])
}

/// The path of the Type 214 leader `record`, from its arrowhead.
fn leader_path(record: &ParameterRecord) -> Option<Path> {
    let tails = record.count(1)?;
    Some(Path {
        depth: record.number(4)?,
        points: (0..=tails)
            .map(|index| pair(record, index.checked_mul(2_usize)?.checked_add(5_usize)?))
            .collect::<Option<_>>()?,
    })
}

/// The points of the Type 106 record `record` of planar points; those of a
/// Form 40 witness line start at the geometry that it extends.
fn witness_path(record: &ParameterRecord) -> Option<Path> {
    let count = record.count(2)?;
    Some(Path {
        depth: record.number(3)?,
        points: (0..count)
            .map(|index| pair(record, index.checked_mul(2_usize)?.checked_add(4_usize)?))
            .collect::<Option<_>>()?,
    })
}

/// The depth and the line segments of nonzero length that the Type 106
/// centerline, section lines, or witness line `record` of form `form` shows,
/// in file units. Each point pair is one segment. The first point of a witness
/// line is the point that it extends from, and no line starts there.
pub(super) fn display_segments(
    form: i64,
    record: &ParameterRecord,
) -> Option<(f64, Vec<[[f64; 2]; 2]>)> {
    let path = witness_path(record)?;
    let segments = path
        .points
        .get(usize::from(form == 40)..)?
        .chunks_exact(2)
        .filter_map(|pair| match *pair {
            [start, end] if start != end => Some([start, end]),
            _ => None,
        })
        .collect();
    Some((path.depth, segments))
}

/// The paths of the components `sequences` of type `entity_type`.
fn paths(
    source: &Source<'_>,
    sequences: &[u32],
    entity_type: i64,
    read: fn(&ParameterRecord) -> Option<Path>,
) -> Vec<Path> {
    sequences
        .iter()
        .filter(|&sequence| {
            source
                .entries
                .get(*sequence)
                .is_some_and(|entry| entry.entity_type == entity_type)
        })
        .filter_map(|sequence| read(source.records.get(sequence)?))
        .collect()
}

/// Puts the leader presentation of the decoded Type 214 leader `entry` in
/// `space` into `pending`, and returns whether it did.
pub(super) fn leader(
    entry: &DirectoryEntry,
    record: &ParameterRecord,
    space: &Space,
    semantics: Vec<PmiId>,
    visible: bool,
    pending: &mut Vec<PendingNote>,
    losses: &mut Vec<LossNote>,
) -> bool {
    let (Some(frame), Some(factor)) = (&space.frame, space.factor) else {
        return false;
    };
    let read = leader_path(record).and_then(|path| {
        let points = path
            .points
            .iter()
            .map(|point| frame.point(point.map(|value| value * factor)))
            .collect::<Option<Vec<_>>>()?;
        let depth = path.depth * factor;
        Some((
            points,
            frame.placement(depth).filter(|_| depth.is_finite())?,
        ))
    });
    let Some((path, placement)) = read else {
        crate::entities::push_attributed_loss(
            losses,
            entry,
            IgesLossCode::AnnotationGeometryNotStated,
            format_args!("the leader is not stated: its points are not finite in millimetres"),
        );
        return false;
    };
    let mut presentation = Presentation::new(None, Some(placement), semantics);
    presentation.form = Some(PresentationForm::Leader { path });
    let mut annotation = PmiAnnotation::new(
        annotation_id(entry.sequence),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    );
    annotation.visible = Some(visible);
    annotation.native_options.insert(
        codec_name!("iges:arrowhead_form"),
        integer_option(entry.form),
    );
    for (name, index) in [
        (codec_name!("iges:arrowhead_height"), 2),
        (codec_name!("iges:arrowhead_width"), 3),
    ] {
        let Some(size) = record.number(index) else {
            continue;
        };
        match length_option(size * factor) {
            Some(size) => {
                annotation.native_options.insert(name, size);
            }
            None => crate::entities::push_attributed_loss(
                losses,
                entry,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!(
                    "a size of the arrowhead of the leader is not stated: it is not finite in \
                     millimetres"
                ),
            ),
        }
    }
    pending.push(PendingNote::new(entry, annotation, "the leader".to_owned()));
    true
}

/// The geometry that a decoded Type 402 relation states a dimension measures.
#[derive(Debug, Default)]
pub(super) struct Measured {
    entities: Vec<u32>,
    options: NativeOptions,
    /// Whether a relation states points that are not finite in millimetres.
    points_lost: bool,
}

/// The geometry that the decoded Type 402 Form 13 and Form 21 relations
/// state, by the Directory sequence of the dimension.
pub(super) fn measured_geometry(source: &Source<'_>) -> BTreeMap<u32, Measured> {
    let mut measured: BTreeMap<u32, Measured> = BTreeMap::new();
    for entry in source.entries.values().filter(|entry| {
        entry.entity_type == 402
            && matches!(entry.form, 13 | 21)
            && source.earlier.contains(&entry.sequence)
    }) {
        let Some(record) = source.records.get(&entry.sequence) else {
            continue;
        };
        let pointer = |index: usize| super::super::pointer(record, index);
        let (Some(dimension), Some(count)) = (pointer(3), record.count(2)) else {
            continue;
        };
        let of = measured.entry(dimension).or_default();
        let (first, stride): (usize, usize) = if entry.form == 13 { (4, 1) } else { (6, 5) };
        for index in 0..count {
            let Some(field) = index
                .checked_mul(stride)
                .and_then(|offset| first.checked_add(offset))
            else {
                break;
            };
            if let Some(entity) = pointer(field) {
                if !of.entities.contains(&entity) {
                    of.entities.push(entity);
                }
            }
        }
        if entry.form == 13 {
            continue;
        }
        if let Some(orientation) = record.integer(4) {
            of.options.insert(
                codec_name!("iges:dimension_orientation"),
                integer_option(orientation),
            );
        }
        if let Some(angle) = record.number(5).and_then(angle_option) {
            of.options
                .insert(codec_name!("iges:dimension_orientation_angle"), angle);
        }
        let factor = source.global.length_factor_mm();
        let points = (0..count)
            .map(|index| {
                let start = index
                    .checked_mul(stride)
                    .and_then(|offset| first.checked_add(offset))?;
                let coordinate = |offset: usize| {
                    Some(record.number_or(start.checked_add(offset)?, 0.0)? * factor)
                };
                FinitePoint3::new(Point3::new(coordinate(2)?, coordinate(3)?, coordinate(4)?))
                    .map(NativeOption::Point)
            })
            .collect::<Option<Vec<_>>>();
        let locations = (0..count)
            .map(|index| {
                let field = index
                    .checked_mul(stride)
                    .and_then(|offset| first.checked_add(offset))
                    .and_then(|start| start.checked_add(1_usize))?;
                record.integer(field).map(integer_option)
            })
            .collect::<Option<Vec<_>>>();
        of.points_lost |= points.is_none();
        for (name, list) in [
            (codec_name!("iges:measured_points"), points),
            (codec_name!("iges:measured_locations"), locations),
        ] {
            if let Some(list) = list {
                of.options.insert(name, NativeOption::List(list));
            }
        }
    }
    measured
}

/// A dimension, flag note, label, or symbol and where it lies.
pub(super) struct Callout<'a> {
    pub(super) entry: &'a DirectoryEntry,
    pub(super) record: &'a ParameterRecord,
    pub(super) parts: &'a Parts,
    pub(super) source: &'a Source<'a>,
    pub(super) space: &'a Space,
    pub(super) measured: Option<&'a Measured>,
}

/// What the properties of a dimension state.
#[derive(Debug, Default)]
struct Properties {
    name: Option<String>,
    /// The Type 406 Form 28 unit flag of the primary dimension.
    unit: Option<i64>,
    /// Whether the Form 28 properties of the primary dimension differ, so that
    /// its unit is not known.
    units_differ: bool,
    /// The decimal places that the display shows.
    decimals: Option<u8>,
    /// The Type 406 Form 29 type and the upper and lower tolerances of the
    /// primary dimension, in its unit.
    tolerance: Option<(i64, f64, f64)>,
    basic: bool,
    options: NativeOptions,
}

/// What a Type 406 Form 28 property of the primary dimension states.
#[derive(Debug, PartialEq)]
struct UnitProperty<'a> {
    unit: Option<i64>,
    decimals: Option<u8>,
    text: Option<&'a [u8]>,
}

/// What a Type 406 Form 29 property of the primary dimension states.
#[derive(Debug, PartialEq)]
struct ToleranceProperty {
    format: Option<i64>,
    position: Option<i64>,
    upper: Option<f64>,
    lower: Option<f64>,
}

/// The one number that a note states.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Written {
    value: f64,
    /// The digits after the point.
    decimals: i32,
}

/// What the text of a dimension's note states.
#[derive(Debug, Clone, Copy, PartialEq)]
enum NoteText {
    /// Text with no digit.
    NoNumber,
    Number(Written),
    /// Digits that do not read as one decimal number.
    Unread,
}

/// Reads the one decimal number of `text`. A letter joined to the front of
/// the number must be that of a radius, a diameter, or a sphere, and one
/// joined to its end must not make it a count.
fn read_number(text: &str) -> NoteText {
    if !text.bytes().any(|byte| byte.is_ascii_digit()) {
        return NoteText::NoNumber;
    }
    if text.contains(['/', '\'', '"', '+', ':', ',', '\u{b1}']) {
        return NoteText::Unread;
    }
    let numeric = |character: char| character.is_ascii_digit() || character == '.';
    let runs = text
        .split(|character: char| !numeric(character))
        .filter(|run| run.bytes().any(|byte| byte.is_ascii_digit()))
        .collect::<Vec<_>>();
    let [run] = runs[..] else {
        return NoteText::Unread;
    };
    let Some((before, after)) = text.split_once(run) else {
        return NoteText::Unread;
    };
    let joined = before
        .rsplit(|character: char| !character.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    let prefix_read = ["", "R", "D", "DIA", "SR", "SD"]
        .iter()
        .any(|prefix| joined.eq_ignore_ascii_case(prefix));
    let count = after.starts_with(['x', 'X']);
    let sign = before.strip_suffix('-');
    // A hyphen joined to a word is not a sign.
    let hyphen = sign.is_some_and(|word| word.ends_with(|end: char| !end.is_whitespace()));
    let decimals = run.split_once('.').map_or(0, |(_, digits)| digits.len());
    match (run.parse::<f64>(), i32::try_from(decimals)) {
        (Ok(value), Ok(decimals)) if prefix_read && !count && !hyphen => {
            NoteText::Number(Written {
                value: if sign.is_some() { -value } else { value },
                decimals,
            })
        }
        _ => NoteText::Unread,
    }
}

/// `value`, after noting `what` in `lost` where there is none.
fn kept<T>(value: Option<T>, what: &'static str, lost: &mut BTreeSet<&'static str>) -> Option<T> {
    if value.is_none() {
        lost.insert(what);
    }
    value
}

fn distance(left: [f64; 2], right: [f64; 2]) -> f64 {
    (left[0] - right[0]).hypot(left[1] - right[1])
}

/// The angle at `vertex` between the directions to `left` and `right`, no
/// more than a half turn.
fn angle_between(vertex: [f64; 2], left: [f64; 2], right: [f64; 2]) -> f64 {
    let [ax, ay] = [left[0] - vertex[0], left[1] - vertex[1]];
    let [bx, by] = [right[0] - vertex[0], right[1] - vertex[1]];
    (ax * by - ay * bx).atan2(ax * bx + ay * by).abs()
}

impl Callout<'_> {
    fn loss(
        &self,
        losses: &mut Vec<LossNote>,
        code: IgesLossCode,
        message: std::fmt::Arguments<'_>,
    ) {
        crate::entities::push_attributed_loss(losses, self.entry, code, message);
    }

    /// States the callout into `pending`, the semantic dimension where it is
    /// one and what it draws, and returns whether its lines lie in its space.
    pub(super) fn state(&self, pending: &mut Vec<PendingNote>, losses: &mut Vec<LossNote>) -> bool {
        let properties = self.properties(losses);
        let kind = dimension_kind(self.entry);
        let semantics = match kind {
            Some(kind) => {
                pending.push(self.dimension(kind, &properties, losses));
                vec![annotation_id(self.entry.sequence)]
            }
            None => Vec::new(),
        };
        self.display(semantics, &properties, pending, losses)
    }

    fn properties(&self, losses: &mut Vec<LossNote>) -> Properties {
        let mut read = Properties::default();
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
            ) => return read,
            Some(_) => {
                self.loss(
                    losses,
                    IgesLossCode::DimensionPropertyNotStated,
                    format_args!(
                        "the property pointers of the annotation do not read, so its properties \
                         are not stated"
                    ),
                );
                return read;
            }
        };
        let (mut names, mut units, mut tolerances) = (Vec::new(), Vec::new(), Vec::new());
        let mut displays: Vec<NativeOptions> = Vec::new();
        for sequence in groups.properties() {
            let (Some(property), Some(record)) = (
                self.source.entries.get(*sequence),
                self.source.records.get(sequence),
            ) else {
                continue;
            };
            if property.entity_type != 406 || !matches!(property.form, 15 | 28..=31) {
                continue;
            }
            if property.form == 15 {
                match property_value(15, record) {
                    Some(name) => names.push(name),
                    None => self.loss(
                        losses,
                        IgesLossCode::DimensionPropertyNotStated,
                        format_args!("the dimension's name property D{sequence} does not read"),
                    ),
                }
                continue;
            }
            // The structure pass checks the fields of Forms 28 through 31.
            if !self.source.earlier.contains(sequence) {
                self.loss(
                    losses,
                    IgesLossCode::DimensionPropertyNotStated,
                    format_args!(
                        "the dimension's property D{sequence} (Type 406 Form {}) is not decoded",
                        property.form
                    ),
                );
                continue;
            }
            match property.form {
                28 if record.integer(2) == Some(0) => units.push(UnitProperty {
                    unit: record.integer(3),
                    decimals: record
                        .integer(7)
                        .filter(|_| record.integer(6) == Some(0))
                        .and_then(|places| u8::try_from(places).ok()),
                    text: record.string(5),
                }),
                29 if record.integer(2) == Some(0) => tolerances.push(ToleranceProperty {
                    format: record.integer(3),
                    position: record.integer(4),
                    upper: record.number(5),
                    lower: record.number(6),
                }),
                30 => {
                    let mut options = NativeOptions::new();
                    let mut put = |name: CodecName, option: Option<NativeOption>| {
                        if let Some(option) = option {
                            options.insert(name, option);
                        }
                    };
                    let flag = |index: usize| record.integer(index).map(integer_option);
                    put(codec_name!("iges:dimension_display_type"), flag(2));
                    put(codec_name!("iges:label_position"), flag(3));
                    put(
                        codec_name!("iges:label_text"),
                        record.string(5).and_then(text_option),
                    );
                    put(
                        codec_name!("iges:witness_line_angle"),
                        record.number(7).and_then(angle_option),
                    );
                    put(codec_name!("iges:text_alignment"), flag(8));
                    put(codec_name!("iges:text_level"), flag(9));
                    put(codec_name!("iges:text_position"), flag(10));
                    put(codec_name!("iges:arrowhead_orientation"), flag(11));
                    put(
                        codec_name!("iges:initial_value"),
                        record
                            .number(12)
                            .and_then(FiniteReal::new)
                            .map(|value| NativeOption::Real(Dimension::Literal(value))),
                    );
                    displays.push(options);
                }
                31 => read.basic = true,
                _ => self.loss(
                    losses,
                    IgesLossCode::DimensionPropertyNotStated,
                    format_args!(
                        "the dimension's property D{sequence} (Type 406 Form {}) describes its \
                         secondary value, which is not stated",
                        property.form
                    ),
                ),
            }
        }
        if let Some(PropertyValue::Name(name)) = self.one(names, 15, losses) {
            read.name = Some(String::from_utf8_lossy(name).into_owned());
        }
        if let Some(options) = self.one(displays, 30, losses) {
            read.options = options;
        }
        read.units_differ = !units.is_empty();
        if let Some(stated) = self.one(units, 28, losses) {
            read.units_differ = false;
            read.unit = stated.unit;
            read.decimals = stated.decimals;
            if let Some(text) = stated.text.and_then(text_option) {
                read.options.insert(codec_name!("iges:unit_text"), text);
            }
        }
        if let Some(stated) = self.one(tolerances, 29, losses) {
            read.tolerance = stated
                .format
                .zip(stated.upper)
                .zip(stated.lower)
                .map(|((format, upper), lower)| (format, upper, lower));
            for (name, value) in [
                (codec_name!("iges:tolerance_format"), stated.format),
                (codec_name!("iges:tolerance_position"), stated.position),
            ] {
                if let Some(value) = value {
                    read.options.insert(name, integer_option(value));
                }
            }
        }
        read
    }

    /// What the Type 406 properties of form `form` state where they agree, or
    /// `None` where there are none or, after charging them, where they differ.
    fn one<T: PartialEq>(
        &self,
        stated: Vec<T>,
        form: i64,
        losses: &mut Vec<LossNote>,
    ) -> Option<T> {
        let mut stated = stated.into_iter();
        let first = stated.next()?;
        if stated.all(|other| other == first) {
            return Some(first);
        }
        self.loss(
            losses,
            IgesLossCode::DimensionPropertyNotStated,
            format_args!(
                "the Type 406 Form {form} properties of the annotation differ, so what they state \
                 is left out"
            ),
        );
        None
    }

    /// The canonical value of one written unit of the dimension, or `None`
    /// for a unit flag that names no one decimal unit.
    fn unit(&self, quantity: PmiQuantity, flag: Option<i64>) -> Option<f64> {
        if quantity == PmiQuantity::Angle {
            return match flag {
                None | Some(100) => Some(UnitSymbol::Deg.canonical().0),
                Some(103) => Some(UnitSymbol::Rad.canonical().0),
                Some(104) => Some(UnitSymbol::Grad.canonical().0),
                Some(_) => None,
            };
        }
        match flag {
            // Flag 3 defers to the unit name of the Global Section.
            None | Some(0 | 3) => Some(self.source.global.unit_mm()),
            Some(flag) => crate::global::drawing_unit_factor_mm(flag, b""),
        }
    }

    /// The measures of `quantity` that the lines of the dimension draw in
    /// model space, in canonical units.
    fn drawn(&self, kind: &PmiDimensionKind) -> Vec<f64> {
        let (Some(factor), Some(frame)) = (self.space.factor, &self.space.frame) else {
            return Vec::new();
        };
        if frame.on_sheet() {
            return Vec::new();
        }
        let first_points = |paths: Vec<Path>| {
            paths
                .iter()
                .filter_map(|path| path.points.first().copied())
                .collect::<Vec<_>>()
        };
        let tips = first_points(self.leader_paths());
        let feet = first_points(self.witness_paths());
        let centre = self.parts.centre.and_then(|index| pair(self.record, index));
        let mut lengths = Vec::new();
        match kind {
            PmiDimensionKind::Angular => {
                return centre
                    .map(|vertex| {
                        [tips, feet]
                            .iter()
                            .filter_map(|ends| match ends[..] {
                                [left, right] => Some(angle_between(vertex, left, right)),
                                _ => None,
                            })
                            .flat_map(|angle| [angle, std::f64::consts::TAU - angle])
                            .collect()
                    })
                    .unwrap_or_default();
            }
            PmiDimensionKind::Linear | PmiDimensionKind::Diameter | PmiDimensionKind::Radius => {
                // Two arrowheads of a Type 222 dimension do not span it.
                if self.entry.entity_type != 222 {
                    for ends in [&tips, &feet] {
                        if let [left, right] = ends[..] {
                            lengths.push(distance(left, right));
                        }
                    }
                }
                if let Some(centre) = centre {
                    let spans = if *kind == PmiDimensionKind::Diameter {
                        2.0
                    } else {
                        1.0
                    };
                    lengths.extend(tips.iter().map(|tip| spans * distance(*tip, centre)));
                }
            }
            _ => {}
        }
        lengths.iter().map(|length| length * factor).collect()
    }

    fn leader_paths(&self) -> Vec<Path> {
        paths(self.source, &self.parts.leaders, 214, leader_path)
    }

    fn witness_paths(&self) -> Vec<Path> {
        paths(self.source, &self.parts.witnesses, 106, witness_path)
    }

    fn dimension(
        &self,
        kind: PmiDimensionKind,
        properties: &Properties,
        losses: &mut Vec<LossNote>,
    ) -> PendingNote {
        let quantity = kind.quantity().unwrap_or(PmiQuantity::Length);
        let unit = (!properties.units_differ)
            .then(|| self.unit(quantity, properties.unit))
            .flatten();
        let text = self
            .parts
            .note
            .and_then(|note| self.source.records.get(&note))
            .map(|note| self.source.dimension_text(note))
            .unwrap_or_default();
        let read = match read_number(&text.lines.join("\n")) {
            _ if text.malformed => NoteText::Unread,
            NoteText::NoNumber if text.other_digits => NoteText::Unread,
            read => read,
        };
        let nominal = match (read, unit) {
            (NoteText::NoNumber, _) => None,
            (NoteText::Number(written), Some(unit)) => {
                self.nominal(written, unit, quantity, &kind, losses)
            }
            (NoteText::Number(_) | NoteText::Unread, _) => {
                self.loss(
                    losses,
                    IgesLossCode::DimensionValueNotStated,
                    format_args!(
                        "the dimension states no value: its note does not state one decimal \
                         number in one unit"
                    ),
                );
                None
            }
        };
        let mut dimension = PmiDimension::new(kind);
        dimension.nominal = nominal.map(Dimension::Literal);
        dimension.tolerance = self.tolerance(properties, unit, losses);
        let mut annotation = PmiAnnotation::new(
            annotation_id(self.entry.sequence),
            Vec::new(),
            PmiDefinition::Dimension(dimension),
        );
        annotation.name.clone_from(&properties.name);
        annotation.visible = Some(self.entry.status.is_visible());
        if let Some(measured) = self.measured {
            annotation.native_options.clone_from(&measured.options);
            if measured.points_lost {
                self.loss(
                    losses,
                    IgesLossCode::AnnotationGeometryNotStated,
                    format_args!(
                        "the points that a Type 402 relation states for the dimension are not \
                         stated: they are not finite in millimetres"
                    ),
                );
            }
        }
        let mut stated = PendingNote::new(self.entry, annotation, "the dimension".to_owned());
        if let Some(measured) = self.measured {
            stated.measured.clone_from(&measured.entities);
        }
        stated
    }

    /// The value of the number `written` in units of `unit`. It is what the
    /// dimension measures where the drawn lines measure it within the
    /// rounding of the number, and an assumption elsewhere.
    fn nominal(
        &self,
        written: Written,
        unit: f64,
        quantity: PmiQuantity,
        kind: &PmiDimensionKind,
        losses: &mut Vec<LossNote>,
    ) -> Option<PmiValue> {
        let value = written.value * unit;
        let nominal = PmiValue::new(value, quantity);
        if nominal.is_none() {
            self.loss(
                losses,
                IgesLossCode::DimensionValueNotStated,
                format_args!("the dimension states no value: its number is not finite"),
            );
            return None;
        }
        let Some(exponent) = written.decimals.checked_neg() else {
            self.loss(
                losses,
                IgesLossCode::DimensionValueNotStated,
                format_args!("the dimension states no value: its number is not finite"),
            );
            return None;
        };
        let rounding = 0.5 * 10.0_f64.powi(exponent) * unit;
        let tolerance = rounding + EPS_DRAWN_MEASURE_RELATIVE * value.abs();
        let drawn = self
            .drawn(kind)
            .iter()
            .any(|measure| (measure - value.abs()).abs() <= tolerance);
        if !drawn {
            self.loss(
                losses,
                IgesLossCode::DimensionValueAssumed,
                format_args!(
                    "the value of the dimension is read from the number of its note, {}, which \
                     its lines do not confirm",
                    written.value
                ),
            );
        }
        nominal
    }

    /// The tolerance that the Type 406 Form 29 and Form 31 properties state,
    /// in canonical units of the written unit `unit`.
    fn tolerance(
        &self,
        properties: &Properties,
        unit: Option<f64>,
        losses: &mut Vec<LossNote>,
    ) -> Option<Tolerance> {
        if properties.basic {
            return Some(Tolerance::Basic);
        }
        let (format, upper, lower) = properties.tolerance?;
        // Format 1 is the bilateral one, whose one value is `UTOL`.
        let (lower, upper) = if format == 1 {
            (-upper.abs(), upper.abs())
        } else {
            (lower, upper)
        };
        let deviations = unit
            .filter(|_| lower <= upper)
            .and_then(|unit| {
                Some(Deviations {
                    lower: FiniteReal::new(lower * unit)?,
                    upper: FiniteReal::new(upper * unit)?,
                })
            })
            .map(Tolerance::Deviations);
        if deviations.is_none() {
            self.loss(
                losses,
                IgesLossCode::DimensionPropertyNotStated,
                format_args!(
                    "the dimension's tolerance is not stated: its deviations {lower} and {upper} \
                     do not read in its unit"
                ),
            );
        }
        deviations
    }

    /// States what the callout draws besides its note and leaders, and
    /// returns whether all of it lies in its space.
    fn display(
        &self,
        semantics: Vec<PmiId>,
        properties: &Properties,
        pending: &mut Vec<PendingNote>,
        losses: &mut Vec<LossNote>,
    ) -> bool {
        let space = self.space.frame.as_ref().zip(self.space.factor);
        // A flag note and a label draw their note and leaders alone.
        if matches!(self.entry.entity_type, 208 | 210) {
            return space.is_some();
        }
        let Some((frame, factor)) = space else {
            self.loss(
                losses,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!("the lines of the annotation are not stated: no space places them"),
            );
            return false;
        };
        let leaders = self.leader_paths();
        let witnesses = self.witness_paths();
        let scale = |point: [f64; 2]| point.map(|value| value * factor);
        let mut lost = BTreeSet::new();
        let depths = leaders.iter().chain(&witnesses);
        let depths = depths.map(|path| path.depth * factor).collect::<Vec<_>>();
        let depth = depths.first().copied().unwrap_or(0.0);
        if depths.iter().any(|depth| !depth.is_finite()) {
            lost.insert("the depth of a leader or witness line");
        }
        let first = |path: &Path| {
            path.points
                .first()
                .and_then(|point| frame.point(scale(*point)))
        };
        let form = match self.entry.entity_type {
            220 => PresentationForm::Balloon {
                tip: leaders
                    .first()
                    .and_then(|path| kept(first(path), "its arrowhead", &mut lost)),
            },
            228 => PresentationForm::Symbol,
            _ => PresentationForm::Dimension(DimensionDisplay {
                number_format: properties.decimals.map(|decimals| NumberFormat {
                    decimals: Some(decimals),
                    ..NumberFormat::new()
                }),
                anchors: witnesses
                    .iter()
                    .filter_map(|path| kept(first(path), "the foot of a witness line", &mut lost))
                    .collect(),
                line_at: leaders
                    .first()
                    .and_then(|path| kept(first(path), "its arrowhead", &mut lost)),
                ..DimensionDisplay::new()
            }),
        };
        let placement = frame.placement(depth).filter(|_| depth.is_finite());
        if placement.is_none() {
            self.loss(
                losses,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!("the lines of the annotation lie in no finite plane"),
            );
            return false;
        }
        let mut presentation = Presentation::new(None, placement, semantics);
        presentation.form = Some(form);
        let mut annotation = PmiAnnotation::new(
            crate::ids::pmi(&Stem::directory(self.entry.sequence).slot(0_u32)),
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        );
        annotation.name.clone_from(&properties.name);
        annotation.visible = Some(self.entry.status.is_visible());
        annotation.native_options.clone_from(&properties.options);
        let point = |point: [f64; 2]| {
            let [x, y] = frame.point(scale(point))?.get();
            FinitePoint3::new(Point3::new(x, y, 0.0)).map(NativeOption::Point)
        };
        let lines = witnesses
            .iter()
            .map(|path| {
                path.points
                    .iter()
                    .map(|at| point(*at))
                    .collect::<Option<Vec<_>>>()
                    .map(NativeOption::List)
            })
            .collect::<Option<Vec<_>>>();
        let lines = kept(lines, "the points of a witness line", &mut lost);
        if let Some(lines) = lines.filter(|lines| !lines.is_empty()) {
            annotation
                .native_options
                .insert(codec_name!("iges:witness_lines"), NativeOption::List(lines));
        }
        if let Some(centre) = self
            .parts
            .centre
            .and_then(|index| pair(self.record, index))
            .and_then(|centre| kept(point(centre), "its arc centre", &mut lost))
        {
            annotation
                .native_options
                .insert(codec_name!("iges:arc_center"), centre);
        }
        if self.entry.entity_type == 202 {
            if let Some(radius) = self.record.number(6).and_then(|radius| {
                kept(
                    length_option(radius * factor),
                    "the radius of its leader arc",
                    &mut lost,
                )
            }) {
                annotation
                    .native_options
                    .insert(codec_name!("iges:leader_arc_radius"), radius);
            }
        }
        if self.entry.entity_type == 228 {
            annotation.native_options.insert(
                codec_name!("iges:symbol_form"),
                integer_option(self.entry.form),
            );
        }
        if !lost.is_empty() {
            self.loss(
                losses,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!(
                    "the display of the annotation leaves out what is not finite in millimetres: \
                     {}",
                    lost.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }
        let mut drawn = PendingNote::new(
            self.entry,
            annotation,
            "the display of the annotation".to_owned(),
        );
        // Presentation strokes lie in model space, so those of a sheet
        // cannot be named.
        let on_sheet = frame.on_sheet();
        if on_sheet && !self.parts.strokes.is_empty() {
            self.loss(
                losses,
                IgesLossCode::AnnotationGeometryNotStated,
                format_args!(
                    "the {} curve(s) that the annotation draws lie on a sheet and are not part \
                     of its presentation",
                    self.parts.strokes.len()
                ),
            );
        }
        if !on_sheet {
            drawn.strokes.clone_from(&self.parts.strokes);
            drawn.witnesses = self
                .parts
                .witnesses
                .iter()
                .copied()
                .filter(|sequence| {
                    self.source
                        .entries
                        .get(*sequence)
                        .is_some_and(|entry| entry.entity_type == 106)
                })
                .collect();
        }
        pending.push(drawn);
        !on_sheet || self.parts.strokes.is_empty()
    }
}

#[cfg(test)]
mod tests;
