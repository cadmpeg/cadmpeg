// SPDX-License-Identifier: Apache-2.0
//! Directory Entry pairs and fixed status fields.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::card::{CardScan, PhysicalLine, Section};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeMap;
use std::fmt;
use std::io::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum DirectoryFieldSlot {
    EntityType,
    Structure,
    LineFont,
    Level,
    View,
    Transform,
    LabelDisplay,
    Status,
    LineWeight,
    Color,
    Form,
    ReservedFirst,
    ReservedSecond,
    Label,
    Subscript,
}

impl DirectoryFieldSlot {
    pub(crate) const fn slot(self) -> usize {
        match self {
            Self::EntityType => 0,
            Self::Structure => 1,
            Self::LineFont => 2,
            Self::Level => 3,
            Self::View => 4,
            Self::Transform => 5,
            Self::LabelDisplay => 6,
            Self::Status => 7,
            Self::LineWeight => 8,
            Self::Color => 9,
            Self::Form => 10,
            Self::ReservedFirst => 11,
            Self::ReservedSecond => 12,
            Self::Label => 13,
            Self::Subscript => 14,
        }
    }
}

pub(crate) fn render_field(bytes: &[u8]) -> Result<[u8; 8], CodecError> {
    if bytes.len() > 8 {
        return Err(CodecError::malformed(
            "IGES Directory field exceeds eight columns",
        ));
    }
    let mut output = [b' '; 8];
    let start = 8_usize
        .checked_sub(bytes.len())
        .ok_or_else(|| CodecError::malformed("IGES Directory field exceeds eight columns"))?;
    output[start..].copy_from_slice(bytes);
    Ok(output)
}

pub(crate) fn integer_field(value: i64) -> Result<[u8; 8], CodecError> {
    let mut field = [b' '; 8];
    write!(&mut field[..], "{value:>8}")
        .map_err(|_| CodecError::malformed("IGES Directory field exceeds eight columns"))?;
    Ok(field)
}

pub(crate) fn entry_fields(
    parameter_start: [u8; 8],
    parameter_count: [u8; 8],
    mut field: impl FnMut(DirectoryFieldSlot) -> Result<[u8; 8], CodecError>,
) -> Result<[[u8; 8]; 18], CodecError> {
    let entity_type = field(DirectoryFieldSlot::EntityType)?;
    Ok([
        entity_type,
        parameter_start,
        field(DirectoryFieldSlot::Structure)?,
        field(DirectoryFieldSlot::LineFont)?,
        field(DirectoryFieldSlot::Level)?,
        field(DirectoryFieldSlot::View)?,
        field(DirectoryFieldSlot::Transform)?,
        field(DirectoryFieldSlot::LabelDisplay)?,
        field(DirectoryFieldSlot::Status)?,
        entity_type,
        field(DirectoryFieldSlot::LineWeight)?,
        field(DirectoryFieldSlot::Color)?,
        parameter_count,
        field(DirectoryFieldSlot::Form)?,
        field(DirectoryFieldSlot::ReservedFirst)?,
        field(DirectoryFieldSlot::ReservedSecond)?,
        field(DirectoryFieldSlot::Label)?,
        field(DirectoryFieldSlot::Subscript)?,
    ])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceStatus {
    blank: u8,
    subordinate: u8,
    use_flag: u8,
    hierarchy: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hierarchy {
    GlobalTopDown,
    GlobalDefer,
    Property,
}

impl Hierarchy {
    pub(crate) fn parse(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::GlobalTopDown),
            1 => Some(Self::GlobalDefer),
            2 => Some(Self::Property),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subordinate {
    Independent,
    Physically,
    Logically,
    Both,
}

impl Subordinate {
    fn parse(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Independent),
            1 => Some(Self::Physically),
            2 => Some(Self::Logically),
            3 => Some(Self::Both),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UseFlag {
    Geometry,
    Annotation,
    Definition,
    Other,
    LogicalPositional,
    Parametric,
    Construction,
}

impl UseFlag {
    pub(crate) fn parse(value: u8, global_table: GlobalTable) -> Option<Self> {
        match value {
            0 => Some(Self::Geometry),
            1 => Some(Self::Annotation),
            2 => Some(Self::Definition),
            3 => Some(Self::Other),
            4 => Some(Self::LogicalPositional),
            5 => Some(Self::Parametric),
            6 if !matches!(global_table, GlobalTable::V4_0) => Some(Self::Construction),
            _ => None,
        }
    }
}

impl SourceStatus {
    pub(crate) const fn codes(self) -> [u8; 4] {
        [self.blank, self.subordinate, self.use_flag, self.hierarchy]
    }

    pub(crate) fn is_visible(self) -> bool {
        self.blank == 0
    }

    pub(crate) fn subordinate(self) -> Option<Subordinate> {
        Subordinate::parse(self.subordinate)
    }

    pub(crate) fn use_flag(self, global_table: GlobalTable) -> Option<UseFlag> {
        UseFlag::parse(self.use_flag, global_table)
    }

    pub(crate) fn hierarchy(self) -> Option<Hierarchy> {
        Hierarchy::parse(self.hierarchy)
    }

    pub(crate) fn use_flag_code(self) -> u8 {
        self.use_flag
    }

    pub(crate) fn is_physically_dependent(self) -> bool {
        matches!(
            self.subordinate(),
            Some(Subordinate::Physically | Subordinate::Both)
        )
    }

    pub(crate) fn is_logically_dependent(self) -> bool {
        matches!(
            self.subordinate(),
            Some(Subordinate::Logically | Subordinate::Both)
        )
    }

    #[cfg(test)]
    pub(crate) fn from_codes([blank, subordinate, use_flag, hierarchy]: [u8; 4]) -> Self {
        Self {
            blank,
            subordinate,
            use_flag,
            hierarchy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectoryEntry {
    pub(crate) source_offset: u64,
    pub(crate) source_length: Option<u64>,
    pub(crate) sequence: u32,
    pub(crate) entity_type: i64,
    pub(crate) parameter_start: i64,
    pub(crate) structure: i64,
    pub(crate) line_font: Option<i64>,
    pub(crate) level: Option<i64>,
    pub(crate) view: Option<i64>,
    pub(crate) transform: i64,
    pub(crate) label_display: Option<i64>,
    pub(crate) status: SourceStatus,
    pub(crate) status_padding_recovered: bool,
    pub(crate) line_weight: Option<i64>,
    pub(crate) color: Option<i64>,
    pub(crate) parameter_line_count: i64,
    pub(crate) form: i64,
    pub(crate) reserved: [[u8; 8]; 2],
    pub(crate) label: [u8; 8],
    pub(crate) subscript: Option<i64>,
}

impl DirectoryEntry {
    pub(crate) fn loss_provenance(&self) -> cadmpeg_ir::SourceProvenance {
        cadmpeg_ir::SourceProvenance::in_stream(
            "iges",
            cadmpeg_ir::stream_name!("iges"),
            self.source_offset,
        )
        .with_tag(format!("{ENTRY_TAG}{}", self.sequence))
    }
}

const ENTRY_TAG: &str = "directory_entry:D";

fn tag(loss: &LossNote) -> Option<&str> {
    loss.provenance.as_ref()?.tag.as_deref()
}

fn printed_sequence(text: &str) -> Option<u32> {
    let sequence = text.parse::<u32>().ok()?;
    (sequence.to_string() == text).then_some(sequence)
}

/// The Directory entry whose [`DirectoryEntry::loss_provenance`] `loss` has.
pub(crate) fn entry_of(loss: &LossNote) -> Option<u32> {
    printed_sequence(tag(loss)?.strip_prefix(ENTRY_TAG)?)
}

/// The Directory entry that `loss` names, as an entry or as the place of one of
/// its fields, `D<sequence>:<place>`.
pub(crate) fn entry_named_by(loss: &LossNote) -> Option<u32> {
    entry_of(loss).or_else(|| {
        let (entry, _) = tag(loss)?.split_once(':')?;
        printed_sequence(entry.strip_prefix('D')?)
    })
}

pub(crate) fn metadata_losses(entries: &[DirectoryEntry]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for entry in entries {
        if entry.status_padding_recovered {
            let message = format!("Directory D{} status number used unambiguous leading blank padding; retained its dependency and use codes", entry.sequence);
            losses.push(
                IgesLossCode::DirectoryMetadataNoncanonical
                    .note(message)
                    .with_provenance(entry.loss_provenance()),
            );
        }
        for (name, value) in [
            ("line font", entry.line_font),
            ("level", entry.level),
            ("view", entry.view),
            ("label display", entry.label_display),
            ("line weight", entry.line_weight),
            ("color", entry.color),
            ("subscript", entry.subscript),
        ] {
            if value.is_none() {
                let note = IgesLossCode::DirectoryMetadataUnreadable
                    .note(format!(
                        "Directory D{} {name} is unreadable; interpretation fields and exact \
                         source cards remain available",
                        entry.sequence
                    ))
                    .with_provenance(entry.loss_provenance());
                losses.push(note);
            }
        }
    }
    losses
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectoryDefect {
    FieldNotAscii(&'static str),
    FieldNotAnInteger(&'static str),
    FieldBlankNotAllowed(&'static str),
    StatusNumberInvalid,
    RepeatedEntityTypeMismatch { declared: i64, repeated: i64 },
    UnpairedCard,
}

impl fmt::Display for DirectoryDefect {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::FieldNotAscii(name) => write!(formatter, "the {name} field is not ASCII"),
            Self::FieldNotAnInteger(name) => {
                write!(formatter, "the {name} field is not a decimal integer")
            }
            Self::FieldBlankNotAllowed(name) => write!(
                formatter,
                "the {name} field is blank and IGES 4.0 defines no default"
            ),
            Self::StatusNumberInvalid => formatter
                .write_str("the status number is neither blank nor an eight-digit decimal integer"),
            Self::RepeatedEntityTypeMismatch { declared, repeated } => write!(
                formatter,
                "the repeated entity type {repeated} does not equal the entity type {declared}"
            ),
            Self::UnpairedCard => {
                formatter.write_str("the Directory Entry section ends with an unpaired card")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuarantinedDirectoryRecord {
    pub(crate) sequence: u32,
    pub(crate) source_offset: u64,
    pub(crate) source_length: Option<u64>,
    pub(crate) bytes: Vec<u8>,
    pub(crate) defect: DirectoryDefect,
}

impl QuarantinedDirectoryRecord {
    pub(crate) fn cards(&self) -> usize {
        self.bytes.len() / crate::card::CARD_WIDTH
    }

    pub(crate) fn defect_message(&self) -> String {
        format!(
            "IGES directory-entry record D{} is quarantined because {}; its {} raw card(s) are \
             retained and no typed field was interpreted",
            self.sequence,
            self.defect,
            self.cards()
        )
    }
}

fn fields(line: &PhysicalLine<'_>) -> [[u8; 8]; 9] {
    let mut fields = [[b' '; 8]; 9];
    for (target, source) in fields.iter_mut().zip(line.payload.chunks_exact(8)) {
        target.copy_from_slice(source);
    }
    fields
}

const DIRECTORY_PARSE_CHUNK: usize = 1024;
// resource-cap: MAX_DENSE_SEQ_SLOTS = N
const MAX_DENSE_SEQ_SLOTS: usize = 4_000_000;

/// Dense odd-sequence lookup table (`1, 3, 5, ...`) with `BTreeMap` fallback
/// for even, duplicate-overflow, or sparse high sequences.
#[derive(Debug, Clone)]
pub(crate) struct SeqIndex<T> {
    dense: Vec<Option<T>>,
    overflow: BTreeMap<u32, T>,
}

impl<T> Default for SeqIndex<T> {
    fn default() -> Self {
        Self {
            dense: Vec::new(),
            overflow: BTreeMap::new(),
        }
    }
}

impl<T> SeqIndex<T> {
    fn dense_slot(sequence: u32) -> Option<usize> {
        if sequence % 2 == 1 {
            usize::try_from(sequence.checked_sub(1)? / 2).ok()
        } else {
            None
        }
    }

    pub(crate) fn from_pairs(len_hint: usize, pairs: impl IntoIterator<Item = (u32, T)>) -> Self {
        let max_dense = len_hint
            .checked_add(len_hint / 4)
            .unwrap_or(len_hint)
            .clamp(64, MAX_DENSE_SEQ_SLOTS);
        let mut dense: Vec<Option<T>> = Vec::new();
        let mut overflow = BTreeMap::new();
        for (sequence, value) in pairs {
            if let Some(slot) = Self::dense_slot(sequence).filter(|slot| *slot < max_dense) {
                if slot >= dense.len() {
                    let Some(needed) = slot.checked_add(1) else {
                        overflow.insert(sequence, value);
                        continue;
                    };
                    if dense.capacity() < needed {
                        let target = max_dense.min(needed.max(len_hint));
                        if let Some(extra) = target.checked_sub(dense.len()) {
                            dense.reserve(extra);
                        }
                    }
                    dense.resize_with(needed, || None);
                }
                dense[slot] = Some(value);
            } else {
                overflow.insert(sequence, value);
            }
        }
        Self { dense, overflow }
    }

    pub(crate) fn get(&self, sequence: u32) -> Option<&T> {
        if let Some(slot) = Self::dense_slot(sequence) {
            if let Some(entry) = self.dense.get(slot) {
                return entry.as_ref();
            }
        }
        self.overflow.get(&sequence)
    }

    pub(crate) fn contains_key(&self, sequence: u32) -> bool {
        self.get(sequence).is_some()
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &T> {
        self.dense.iter().flatten().chain(self.overflow.values())
    }
}

pub(crate) fn seq_index<'a>(
    entries: impl IntoIterator<Item = &'a DirectoryEntry>,
) -> SeqIndex<&'a DirectoryEntry> {
    let items: Vec<&'a DirectoryEntry> = entries.into_iter().collect();
    SeqIndex::from_pairs(
        items.len(),
        items.into_iter().map(|entry| (entry.sequence, entry)),
    )
}

fn is_ascii_trim_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn integer(field: [u8; 8], name: &'static str) -> Result<i64, DirectoryDefect> {
    if field.is_ascii() {
        let start = field
            .iter()
            .position(|byte| !is_ascii_trim_whitespace(*byte))
            .unwrap_or(field.len());
        if start == field.len() {
            return Ok(0);
        }
        let end = match field
            .iter()
            .rposition(|byte| !is_ascii_trim_whitespace(*byte))
        {
            Some(pos) => pos
                .checked_add(1)
                .ok_or(DirectoryDefect::FieldNotAnInteger(name))?,
            None => start,
        };
        let trimmed = &field[start..end];
        let (negative, digits) = match trimmed[0] {
            b'-' => (true, &trimmed[1..]),
            b'+' => (false, &trimmed[1..]),
            _ => (false, trimmed),
        };
        if digits.is_empty() || digits.iter().any(|byte| !byte.is_ascii_digit()) {
            return Err(DirectoryDefect::FieldNotAnInteger(name));
        }
        let mut value = 0_i64;
        for &digit in digits {
            let digit_value = digit
                .checked_sub(b'0')
                .ok_or(DirectoryDefect::FieldNotAnInteger(name))?;
            value = value
                .checked_mul(10)
                .and_then(|scaled| scaled.checked_add(i64::from(digit_value)))
                .ok_or(DirectoryDefect::FieldNotAnInteger(name))?;
        }
        return if negative {
            value
                .checked_neg()
                .ok_or(DirectoryDefect::FieldNotAnInteger(name))
        } else {
            Ok(value)
        };
    }
    let text = std::str::from_utf8(&field)
        .map_err(|_| DirectoryDefect::FieldNotAscii(name))?
        .trim();
    if text.is_empty() {
        return Ok(0);
    }
    text.parse::<i64>()
        .map_err(|_| DirectoryDefect::FieldNotAnInteger(name))
}

fn directory_integer(
    field: [u8; 8],
    name: &'static str,
    number: u8,
    global_table: GlobalTable,
) -> Result<i64, DirectoryDefect> {
    if matches!(global_table, GlobalTable::V4_0)
        && matches!(number, 1 | 2 | 11 | 14)
        && field.iter().all(|byte| *byte == b' ')
    {
        return Err(DirectoryDefect::FieldBlankNotAllowed(name));
    }
    integer(field, name)
}

fn status(field: [u8; 8]) -> Result<SourceStatus, DirectoryDefect> {
    if field.iter().all(|byte| *byte == b' ') {
        return Ok(SourceStatus {
            blank: 0,
            subordinate: 0,
            use_flag: 0,
            hierarchy: 0,
        });
    }
    let mut digits = [b'0'; 8];
    let first_digit = field
        .iter()
        .position(u8::is_ascii_digit)
        .ok_or(DirectoryDefect::StatusNumberInvalid)?;
    if field[..first_digit].iter().any(|byte| *byte != b' ')
        || field[first_digit..]
            .iter()
            .any(|byte| !byte.is_ascii_digit())
    {
        return Err(DirectoryDefect::StatusNumberInvalid);
    }
    digits[first_digit..].copy_from_slice(&field[first_digit..]);
    let digit = |at: usize| -> Result<u8, DirectoryDefect> {
        digits[at]
            .checked_sub(b'0')
            .ok_or(DirectoryDefect::StatusNumberInvalid)
    };
    let pair = |at: usize| -> Result<u8, DirectoryDefect> {
        let next = at
            .checked_add(1)
            .ok_or(DirectoryDefect::StatusNumberInvalid)?;
        let high = digit(at)?
            .checked_mul(10)
            .ok_or(DirectoryDefect::StatusNumberInvalid)?;
        high.checked_add(digit(next)?)
            .ok_or(DirectoryDefect::StatusNumberInvalid)
    };
    Ok(SourceStatus {
        blank: pair(0)?,
        subordinate: pair(2)?,
        use_flag: pair(4)?,
        hierarchy: pair(6)?,
    })
}

fn parse_pair(
    sequence: u32,
    first: &PhysicalLine<'_>,
    second: &PhysicalLine<'_>,
    global_table: GlobalTable,
) -> Result<DirectoryEntry, DirectoryDefect> {
    let first_fields = fields(first);
    let second_fields = fields(second);
    let entity_type = directory_integer(first_fields[0], "entity type", 1, global_table)?;
    let repeated_type =
        directory_integer(second_fields[0], "repeated entity type", 11, global_table)?;
    if entity_type != repeated_type {
        return Err(DirectoryDefect::RepeatedEntityTypeMismatch {
            declared: entity_type,
            repeated: repeated_type,
        });
    }
    Ok(DirectoryEntry {
        source_offset: first.offset,
        source_length: card_span(first, second),
        sequence,
        entity_type,
        parameter_start: directory_integer(
            first_fields[1],
            "Parameter Data start",
            2,
            global_table,
        )?,
        structure: directory_integer(first_fields[2], "structure", 3, global_table)?,
        line_font: directory_integer(first_fields[3], "line font", 4, global_table).ok(),
        level: directory_integer(first_fields[4], "level", 5, global_table).ok(),
        view: directory_integer(first_fields[5], "view", 6, global_table).ok(),
        transform: directory_integer(first_fields[6], "transformation", 7, global_table)?,
        label_display: directory_integer(first_fields[7], "label display", 8, global_table).ok(),
        status: status(first_fields[8])?,
        status_padding_recovered: !matches!(
            global_table,
            GlobalTable::Legacy | GlobalTable::V4_0 | GlobalTable::V5_0
        ) && first_fields[8][0] == b' '
            && first_fields[8].iter().any(u8::is_ascii_digit),
        line_weight: directory_integer(second_fields[1], "line weight", 12, global_table).ok(),
        color: directory_integer(second_fields[2], "color", 13, global_table).ok(),
        parameter_line_count: directory_integer(
            second_fields[3],
            "Parameter Data count",
            14,
            global_table,
        )?,
        form: directory_integer(second_fields[4], "form", 15, global_table)?,
        reserved: [second_fields[5], second_fields[6]],
        label: second_fields[7],
        subscript: directory_integer(second_fields[8], "entity subscript", 19, global_table).ok(),
    })
}

pub(crate) fn card_span(first: &PhysicalLine<'_>, last: &PhysicalLine<'_>) -> Option<u64> {
    last.offset
        .checked_add(cadmpeg_core::decode::u64_from_index(last.payload.len()))?
        .checked_sub(first.offset)
}

fn quarantine(
    first: (u32, &PhysicalLine<'_>),
    rest: &[(u32, &PhysicalLine<'_>)],
    defect: DirectoryDefect,
) -> QuarantinedDirectoryRecord {
    let mut bytes = Vec::new();
    let mut last = first.1;
    for line in std::iter::once(first.1).chain(rest.iter().map(|(_, line)| *line)) {
        bytes.extend_from_slice(line.payload);
        last = line;
    }
    QuarantinedDirectoryRecord {
        sequence: first.0,
        source_offset: first.1.offset,
        source_length: card_span(first.1, last),
        bytes,
        defect,
    }
}

pub(crate) fn parse(
    scan: &CardScan,
    global_table: GlobalTable,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<DirectoryEntry>, Vec<QuarantinedDirectoryRecord>), CodecError> {
    let lines: Vec<_> = scan.section(Section::Directory).collect();
    let pair_count = lines.len() / 2;
    let paired_len = pair_count
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("IGES Directory pair count overflows"))?;
    let paired_lines = &lines[..paired_len];
    let remainder = &lines[paired_len..];
    let chunks: Vec<_> = paired_lines.chunks(DIRECTORY_PARSE_CHUNK * 2).collect();
    let parsed = ctx.try_map_ordered(&chunks, |ctx, chunk| {
        let mut chunk_entries = Vec::with_capacity(chunk.len() / 2);
        let mut chunk_quarantined = Vec::new();
        for pair in chunk.chunks_exact(2) {
            ctx.charge_entities(1, "iges_directory_entries")?;
            match parse_pair(pair[0].0, pair[0].1, pair[1].1, global_table) {
                Ok(entry) => chunk_entries.push(entry),
                Err(defect) => {
                    chunk_quarantined.push(quarantine(pair[0], &pair[1..], defect));
                }
            }
        }
        Ok::<_, CodecError>((chunk_entries, chunk_quarantined))
    })?;
    let mut entries = Vec::with_capacity(pair_count);
    let mut quarantined = Vec::new();
    for (chunk_entries, chunk_quarantined) in parsed {
        entries.extend(chunk_entries);
        quarantined.extend(chunk_quarantined);
    }
    if let Some(unpaired) = remainder.first() {
        ctx.charge_entities(1, "iges_directory_entries")?;

        quarantined.push(quarantine(*unpaired, &[], DirectoryDefect::UnpairedCard));
    }
    Ok((entries, quarantined))
}

// resource-cap: MAX_POINTER_SEQUENCE = 1
pub(crate) const MAX_POINTER_SEQUENCE: u32 = 9_999_999;

/// The number of a Directory card that a field can state. A Directory Entry
/// has two cards.
pub(crate) fn card_sequence(value: i64) -> Option<u32> {
    u32::try_from(value)
        .ok()
        .filter(|sequence| (1..=MAX_POINTER_SEQUENCE).contains(sequence))
}

/// The Directory sequence that a pointer field states, which is the odd number
/// of the first card of an entry.
pub(crate) fn stated_sequence(value: i64) -> Option<u32> {
    card_sequence(value).filter(|sequence| sequence % 2 == 1)
}

/// The Directory sequence that a field states as its negative.
pub(crate) fn negated_sequence(value: i64) -> Option<u32> {
    stated_sequence(value.checked_neg()?)
}

/// The Directory Entry that a pointer field states.
pub(crate) fn stated_target<'a>(
    value: i64,
    entries: &SeqIndex<&'a DirectoryEntry>,
) -> Option<&'a DirectoryEntry> {
    entries.get(stated_sequence(value)?).copied()
}

/// The Directory Entry whose sequence a field states as its negative.
pub(crate) fn negated_target<'a>(
    value: i64,
    entries: &SeqIndex<&'a DirectoryEntry>,
) -> Option<&'a DirectoryEntry> {
    entries.get(negated_sequence(value)?).copied()
}

/// Whether a field states the negative of a text font definition's sequence.
pub(crate) fn negated_text_font(value: i64, entries: &SeqIndex<&DirectoryEntry>) -> bool {
    negated_target(value, entries)
        .is_some_and(|target| target.entity_type == 310 && target.form == 0)
}

pub(crate) fn summary_notes(entries: &[DirectoryEntry]) -> Vec<String> {
    let mut census = BTreeMap::<(i64, i64), usize>::new();
    for entry in entries {
        let count = census.entry((entry.entity_type, entry.form)).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }
    let mut notes = vec![format!("entities={}", entries.len())];
    for ((entity_type, form), count) in census {
        notes.push(format!("entity.{entity_type}.form.{form}={count}"));
    }
    notes
}

#[cfg(test)]
mod quarantine_tests;
#[cfg(test)]
mod tests;
