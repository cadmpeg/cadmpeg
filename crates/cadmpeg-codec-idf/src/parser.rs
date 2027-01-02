// SPDX-License-Identifier: Apache-2.0
//! Detection and bounded ASCII parsing of IDF 2.0 / 3.0 / 4.0 (`.emn`, `.emp`)
//! files.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::{IdfFileKind, IdfUnits, IdfVersion};
use crate::loss::IdfLossCode;

/// Maximum bytes scanned from the file prefix during format detection.
// resource-cap: MAX_DETECT_BYTES = 1
const MAX_DETECT_BYTES: usize = 8192;

/// Maximum non-empty lines inspected during format detection.
// resource-cap: MAX_DETECT_LINES = 1
const MAX_DETECT_LINES: usize = 64;

/// Maximum bytes in a single IDF text line before treating it as noncanonical.
// resource-cap: MAX_LINE_BYTES = 2
const MAX_LINE_BYTES: usize = 65_536;

/// Maximum top-level sections accepted from one IDF file.
// resource-cap: MAX_SECTIONS = 2
const MAX_SECTIONS: usize = 100_000;

/// Maximum records parsed within a single section.
// resource-cap: MAX_RECORDS_PER_SECTION = 2
const MAX_RECORDS_PER_SECTION: usize = 500_000;

/// Base work-budget floor for scanning an IDF file.
// resource-cap: MAX_PARSE_WORK = 4
pub(crate) const MAX_PARSE_WORK: usize = 1_000_000;

/// Ownership tag introduced in IDF 3.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdfOwner {
    Mcad,
    Ecad,
    Unowned,
}

impl IdfOwner {
    fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("MCAD") {
            Some(Self::Mcad)
        } else if token.eq_ignore_ascii_case("ECAD") {
            Some(Self::Ecad)
        } else if token.eq_ignore_ascii_case("UNOWNED") {
            Some(Self::Unowned)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Mcad => "MCAD",
            Self::Ecad => "ECAD",
            Self::Unowned => "UNOWNED",
        }
    }
}

/// Board side tag (`TOP`, `BOTTOM`, `BOTH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardSide {
    Top,
    Bottom,
    Both,
}

impl BoardSide {
    fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("TOP") {
            Some(Self::Top)
        } else if token.eq_ignore_ascii_case("BOTTOM") {
            Some(Self::Bottom)
        } else if token.eq_ignore_ascii_case("BOTH") {
            Some(Self::Both)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Top => "TOP",
            Self::Bottom => "BOTTOM",
            Self::Both => "BOTH",
        }
    }
}

/// Routing layer selector (`TOP`, `BOTTOM`, `BOTH`, `INNER`, `ALL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoutingLayers {
    Top,
    Bottom,
    Both,
    Inner,
    All,
}

impl RoutingLayers {
    fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("TOP") {
            Some(Self::Top)
        } else if token.eq_ignore_ascii_case("BOTTOM") {
            Some(Self::Bottom)
        } else if token.eq_ignore_ascii_case("BOTH") {
            Some(Self::Both)
        } else if token.eq_ignore_ascii_case("INNER") {
            Some(Self::Inner)
        } else if token.eq_ignore_ascii_case("ALL") {
            Some(Self::All)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Top => "TOP",
            Self::Bottom => "BOTTOM",
            Self::Both => "BOTH",
            Self::Inner => "INNER",
            Self::All => "ALL",
        }
    }
}

/// Component placement status tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlacementStatus {
    Placed,
    Unplaced,
    Mcad,
    Ecad,
    Fixed,
}

impl PlacementStatus {
    fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("PLACED") {
            Some(Self::Placed)
        } else if token.eq_ignore_ascii_case("UNPLACED") {
            Some(Self::Unplaced)
        } else if token.eq_ignore_ascii_case("MCAD") {
            Some(Self::Mcad)
        } else if token.eq_ignore_ascii_case("ECAD") {
            Some(Self::Ecad)
        } else if token.eq_ignore_ascii_case("FIXED") {
            Some(Self::Fixed)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Placed => "PLACED",
            Self::Unplaced => "UNPLACED",
            Self::Mcad => "MCAD",
            Self::Ecad => "ECAD",
            Self::Fixed => "FIXED",
        }
    }
}

/// Hole plating tag (`PTH` or `NPTH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HolePlating {
    Pth,
    Npth,
}

impl HolePlating {
    fn from_token(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("PTH") {
            Some(Self::Pth)
        } else if token.eq_ignore_ascii_case("NPTH") {
            Some(Self::Npth)
        } else {
            None
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Pth => "PTH",
            Self::Npth => "NPTH",
        }
    }
}

/// Parsed `.HEADER` metadata.
#[derive(Debug, Clone)]
pub(crate) struct IdfHeader {
    pub(crate) file_kind: IdfFileKind,
    pub(crate) version: IdfVersion,
    pub(crate) version_raw: String,
    pub(crate) source_system: Option<String>,
    pub(crate) date: Option<String>,
    pub(crate) file_version: Option<u32>,
    pub(crate) board_name: Option<String>,
    pub(crate) units: Option<IdfUnits>,
}

/// One vertex record `(loop_label, x, y, included_angle_deg)` of a 2D IDF loop.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OutlineVertex {
    pub(crate) loop_label: i64,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) included_angle_deg: f64,
}

/// Kind of 2D outline section in a board/panel file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlineSectionKind {
    BoardOutline,
    PanelOutline,
    OtherOutline,
    RouteOutline,
    PlaceOutline,
    RouteKeepout,
    ViaKeepout,
    PlaceKeepout,
    PlaceRegion,
}

impl OutlineSectionKind {
    pub(crate) const fn section_name(self) -> &'static str {
        match self {
            Self::BoardOutline => "BOARD_OUTLINE",
            Self::PanelOutline => "PANEL_OUTLINE",
            Self::OtherOutline => "OTHER_OUTLINE",
            Self::RouteOutline => "ROUTE_OUTLINE",
            Self::PlaceOutline => "PLACE_OUTLINE",
            Self::RouteKeepout => "ROUTE_KEEPOUT",
            Self::ViaKeepout => "VIA_KEEPOUT",
            Self::PlaceKeepout => "PLACE_KEEPOUT",
            Self::PlaceRegion => "PLACE_REGION",
        }
    }

    pub(crate) const fn is_ecad_constraint(self) -> bool {
        matches!(
            self,
            Self::RouteOutline
                | Self::PlaceOutline
                | Self::RouteKeepout
                | Self::ViaKeepout
                | Self::PlaceKeepout
                | Self::PlaceRegion
        )
    }
}

/// Parsed outline section (board, panel, other, route, place, keepout, region).
#[derive(Debug, Clone)]
pub(crate) struct OutlineSection {
    pub(crate) kind: OutlineSectionKind,
    pub(crate) owner: Option<IdfOwner>,
    pub(crate) identifier: Option<String>,
    pub(crate) thickness_or_height: Option<f64>,
    pub(crate) side: Option<BoardSide>,
    pub(crate) routing_layers: Option<RoutingLayers>,
    pub(crate) vertices: Vec<OutlineVertex>,
}

/// Parsed `.DRILLED_HOLES` entry.
#[derive(Debug, Clone)]
pub(crate) struct DrilledHole {
    pub(crate) diameter: f64,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) plating: HolePlating,
    pub(crate) associated_part: String,
    pub(crate) hole_type: Option<String>,
    pub(crate) owner: Option<IdfOwner>,
}

/// Parsed `.PLACEMENT` entry.
#[derive(Debug, Clone)]
pub(crate) struct ComponentPlacement {
    pub(crate) package_name: String,
    pub(crate) part_number: String,
    pub(crate) refdes: String,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z_offset: f64,
    pub(crate) rotation_deg: f64,
    pub(crate) side: BoardSide,
    pub(crate) status: PlacementStatus,
}

/// Footprint class in a `.emp` library file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FootprintClass {
    Electrical,
    Mechanical,
}

impl FootprintClass {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Electrical => "electrical",
            Self::Mechanical => "mechanical",
        }
    }
}

/// Parsed `.ELECTRICAL` or `.MECHANICAL` library footprint.
#[derive(Debug, Clone)]
pub(crate) struct LibraryFootprint {
    pub(crate) class: FootprintClass,
    pub(crate) package_name: String,
    pub(crate) part_number: String,
    pub(crate) units: IdfUnits,
    pub(crate) height: f64,
    pub(crate) vertices: Vec<OutlineVertex>,
    pub(crate) properties: Vec<(String, String)>,
}

/// Parsed `.NOTES` entry.
#[derive(Debug, Clone)]
pub(crate) struct IdfNote {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) text_height: f64,
    pub(crate) text_length: f64,
    pub(crate) text: String,
}

/// Summary of one encountered top-level section in source order.
#[derive(Debug, Clone)]
pub(crate) struct SectionRecord {
    pub(crate) name: String,
    pub(crate) record_count: usize,
    pub(crate) closed: bool,
}

/// Complete parsed IDF document.
#[derive(Debug, Clone)]
pub(crate) struct ParsedIdf {
    pub(crate) header: IdfHeader,
    pub(crate) sections: Vec<SectionRecord>,
    pub(crate) outlines: Vec<OutlineSection>,
    pub(crate) drilled_holes: Vec<DrilledHole>,
    pub(crate) placements: Vec<ComponentPlacement>,
    pub(crate) footprints: Vec<LibraryFootprint>,
    pub(crate) notes: Vec<IdfNote>,
    pub(crate) unknown_sections: Vec<String>,
    pub(crate) losses: Vec<LossNote>,
}

impl ParsedIdf {
    pub(crate) fn board_thickness_source(&self) -> f64 {
        self.outlines
            .iter()
            .find(|o| {
                matches!(
                    o.kind,
                    OutlineSectionKind::BoardOutline | OutlineSectionKind::PanelOutline
                )
            })
            .and_then(|o| o.thickness_or_height)
            .unwrap_or(0.0)
    }

    pub(crate) fn declared_entries(&self) -> Vec<(NonBlankString, String)> {
        let mut declared = vec![
            (
                cadmpeg_core::nonblank_const!("file_type"),
                self.header.file_kind.label().to_owned(),
            ),
            (
                cadmpeg_core::nonblank_const!("idf_version"),
                self.header.version_raw.clone(),
            ),
        ];
        if let Some(units) = self.header.units {
            declared.push((
                cadmpeg_core::nonblank_const!("units"),
                units.label().to_owned(),
            ));
        }
        declared
    }
}

/// Strip an optional UTF-8 BOM.
fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

/// Detect an IDF `.emn` (`BOARD_FILE`/`PANEL_FILE`) or `.emp` (`LIBRARY_FILE`)
/// ASCII file from its leading bytes.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let raw = strip_bom(prefix.window());
    let limit = raw.len().min(MAX_DETECT_BYTES);
    let Some(slice) = raw.get(..limit) else {
        return Confidence::No;
    };
    if slice.is_empty() || slice.contains(&0) {
        return Confidence::No;
    }
    let Ok(text) = std::str::from_utf8(slice) else {
        return Confidence::No;
    };

    let mut seen_header = false;
    let mut non_empty = 0usize;
    for raw_line in split_lines(text) {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(next_non_empty) = non_empty.checked_add(1) else {
            break;
        };
        non_empty = next_non_empty;
        if non_empty > MAX_DETECT_LINES {
            break;
        }
        let Ok(tokens) = tokenize_line(trimmed) else {
            return Confidence::No;
        };
        let Some(first) = tokens.first() else {
            continue;
        };
        if !seen_header {
            if first.eq_ignore_ascii_case(".HEADER") && tokens.len() == 1 {
                seen_header = true;
                continue;
            }
            return Confidence::No;
        }
        if IdfFileKind::from_token(first).is_some() {
            let Some(ver) = tokens.get(1) else {
                return Confidence::No;
            };
            if looks_like_idf_version(ver) {
                return Confidence::High;
            }
        }
        return Confidence::No;
    }
    Confidence::No
}

fn looks_like_idf_version(token: &str) -> bool {
    let Some((major, minor)) = token.split_once('.') else {
        return false;
    };
    !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
}

/// Parse an IDF document under `WorkBudget` and `DecodeContext` entity caps.
pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    container_only: bool,
    work: &WorkBudget,
) -> Result<ParsedIdf, CodecError> {
    let raw = strip_bom(root.window());
    if raw.contains(&0) {
        return Err(CodecError::WrongFormat(
            "not an ASCII IDF file: input contains NUL bytes".to_owned(),
        ));
    }
    let text = std::str::from_utf8(raw).map_err(|_| {
        CodecError::WrongFormat("not an ASCII/UTF-8 IDF file: invalid UTF-8 bytes".to_owned())
    })?;

    let mut lines = split_lines(text).enumerate().peekable();
    let mut losses = Vec::new();

    // Locate opening `.HEADER` section.
    let header_opened = loop {
        let Some((line_idx, raw_line)) = lines.next() else {
            break false;
        };
        if !work.charge() {
            return Err(CodecError::WrongFormat(
                "IDF header not found within work budget".to_owned(),
            ));
        }
        if raw_line.len() > MAX_LINE_BYTES {
            let line_no = line_idx.checked_add(1).unwrap_or(line_idx);
            return Err(CodecError::WrongFormat(format!(
                "IDF header line {line_no} exceeds {MAX_LINE_BYTES} bytes"
            )));
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        match tokenize_line(trimmed) {
            Ok(tokens)
                if tokens.len() == 1
                    && tokens
                        .first()
                        .is_some_and(|tok| tok.eq_ignore_ascii_case(".HEADER")) =>
            {
                break true;
            }
            _ => break false,
        }
    };

    if !header_opened {
        return Err(CodecError::WrongFormat(
            "not an IDF file: expected opening .HEADER section".to_owned(),
        ));
    }

    let (header_records, header_closed, header_capped) =
        collect_section_records(&mut lines, "HEADER", work, &mut losses);
    let header = parse_header(&header_records, &mut losses)?;

    let mut sections = vec![SectionRecord {
        name: "HEADER".to_owned(),
        record_count: header_records.len(),
        closed: header_closed,
    }];
    if !header_closed {
        losses.push(IdfLossCode::ContainerNoncanonical.note("missing .END_HEADER terminator"));
    }
    if header.version == IdfVersion::Unknown {
        losses.push(IdfLossCode::HeaderUnknownVersion.note(format!(
            "unrecognized IDF version '{}' in .HEADER; decoded under idf:unknown",
            header.version_raw
        )));
    }

    let mut parsed = ParsedIdf {
        header,
        sections: Vec::new(),
        outlines: Vec::new(),
        drilled_holes: Vec::new(),
        placements: Vec::new(),
        footprints: Vec::new(),
        notes: Vec::new(),
        unknown_sections: Vec::new(),
        losses,
    };

    if header_capped {
        parsed.sections = sections;
        return Ok(parsed);
    }

    let mut noncanonical_lines = 0usize;
    let mut capped = false;

    while let Some((line_idx, raw_line)) = lines.next() {
        if !work.charge() {
            capped = true;
            break;
        }
        if raw_line.len() > MAX_LINE_BYTES {
            let Some(next) = noncanonical_lines.checked_add(1) else {
                capped = true;
                break;
            };
            noncanonical_lines = next;
            continue;
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Ok(tokens) = tokenize_line(trimmed) else {
            let Some(next) = noncanonical_lines.checked_add(1) else {
                capped = true;
                break;
            };
            noncanonical_lines = next;
            continue;
        };
        let Some(first) = tokens.first() else {
            continue;
        };
        let Some(rest) = first.strip_prefix('.') else {
            let Some(next) = noncanonical_lines.checked_add(1) else {
                capped = true;
                break;
            };
            noncanonical_lines = next;
            continue;
        };
        if rest.is_empty() {
            let Some(next) = noncanonical_lines.checked_add(1) else {
                capped = true;
                break;
            };
            noncanonical_lines = next;
            continue;
        }
        let section_name = rest.to_ascii_uppercase();
        if section_name.starts_with("END_") {
            let Some(next) = noncanonical_lines.checked_add(1) else {
                capped = true;
                break;
            };
            noncanonical_lines = next;
            continue;
        }
        if sections.len() >= MAX_SECTIONS {
            capped = true;
            break;
        }
        ctx.charge_entities(1, "idf section")?;

        let (records, closed, sec_capped) =
            collect_section_records(&mut lines, &section_name, work, &mut parsed.losses);
        sections.push(SectionRecord {
            name: section_name.clone(),
            record_count: records.len(),
            closed,
        });
        if !closed {
            let line_no = line_idx.checked_add(1).unwrap_or(line_idx);
            parsed
                .losses
                .push(IdfLossCode::ContainerNoncanonical.note(format!(
                    "section .{section_name} opened at line {line_no} without matching .END_{section_name}"
                )));
        }

        if !container_only {
            parse_section_body(ctx, &section_name, &records, &mut parsed)?;
        }

        if sec_capped {
            capped = true;
            break;
        }
    }

    if noncanonical_lines > 0 {
        parsed.losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            "skipped {noncanonical_lines} unexpected or malformed top-level line(s) outside IDF sections"
        )));
    }
    if capped {
        parsed.losses.push(IdfLossCode::BodyScanCapped.note(
            "IDF body scan stopped after reaching the section, record, or work budget ceiling",
        ));
    }
    if !parsed.unknown_sections.is_empty() {
        parsed.losses.push(IdfLossCode::SectionUnknown.note(format!(
            "skipped {} unrecognized IDF section(s): {}",
            parsed.unknown_sections.len(),
            parsed.unknown_sections.join(", ")
        )));
    }

    parsed.sections = sections;
    Ok(parsed)
}

fn collect_section_records<'a, I>(
    lines: &mut std::iter::Peekable<I>,
    section_name: &str,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> (Vec<Vec<String>>, bool, bool)
where
    I: Iterator<Item = (usize, &'a str)>,
{
    let end_tag = format!(".END_{section_name}");
    let mut records = Vec::new();
    let mut closed = false;
    let mut capped = false;
    let mut bad_lines = 0usize;

    for (_, raw_line) in lines.by_ref() {
        if !work.charge() {
            capped = true;
            break;
        }
        if raw_line.len() > MAX_LINE_BYTES {
            let Some(next) = bad_lines.checked_add(1) else {
                capped = true;
                break;
            };
            bad_lines = next;
            continue;
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        match tokenize_line(trimmed) {
            Ok(tokens) => {
                if let Some(first) = tokens.first() {
                    if first.eq_ignore_ascii_case(&end_tag) {
                        closed = true;
                        break;
                    }
                    if first.starts_with(".END_") {
                        let Some(next) = bad_lines.checked_add(1) else {
                            capped = true;
                            break;
                        };
                        bad_lines = next;
                        closed = true;
                        break;
                    }
                }
                if records.len() >= MAX_RECORDS_PER_SECTION {
                    capped = true;
                    break;
                }
                records.push(tokens);
            }
            Err(()) => {
                let Some(next) = bad_lines.checked_add(1) else {
                    capped = true;
                    break;
                };
                bad_lines = next;
            }
        }
    }

    if bad_lines > 0 {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            "section .{section_name} contained {bad_lines} malformed or overlong line(s)"
        )));
    }
    (records, closed, capped)
}

fn parse_header(
    records: &[Vec<String>],
    losses: &mut Vec<LossNote>,
) -> Result<IdfHeader, CodecError> {
    let Some(first) = records.first() else {
        return Err(CodecError::WrongFormat(
            "not an IDF file: .HEADER section is empty".to_owned(),
        ));
    };
    let Some(file_kind) = first.first().and_then(|tok| IdfFileKind::from_token(tok)) else {
        return Err(CodecError::WrongFormat(
            "not an IDF file: .HEADER record 2 must start with BOARD_FILE, PANEL_FILE, or LIBRARY_FILE".to_owned(),
        ));
    };
    let Some(version_raw) = first.get(1).cloned() else {
        return Err(CodecError::WrongFormat(
            "not an IDF file: .HEADER record 2 is missing the IDF version".to_owned(),
        ));
    };
    if !looks_like_idf_version(&version_raw) {
        return Err(CodecError::WrongFormat(format!(
            "not an IDF file: invalid IDF version token '{version_raw}'"
        )));
    }
    let version = IdfVersion::from_token(&version_raw);
    let source_system = first.get(2).cloned().filter(|s| !s.is_empty());
    let date = first.get(3).cloned().filter(|s| !s.is_empty());
    let file_version = match first.get(4) {
        Some(raw) => match raw.parse::<u32>() {
            Ok(v) => Some(v),
            Err(_) => {
                losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                    "non-integer file version '{raw}' in .HEADER record 2"
                )));
                None
            }
        },
        None => None,
    };

    let mut board_name = None;
    let mut units = None;

    if let Some(second) = records.get(1) {
        match file_kind {
            IdfFileKind::Board | IdfFileKind::Panel => {
                if let (Some(tok0), Some(tok1)) = (second.first(), second.get(1)) {
                    if tok0.eq_ignore_ascii_case("UNITS") {
                        units = IdfUnits::from_token(tok1);
                    } else {
                        if !tok0.is_empty() {
                            board_name = Some(tok0.clone());
                        }
                        units = IdfUnits::from_token(tok1);
                        if units.is_none() {
                            losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                                "unrecognized units token '{tok1}' in .HEADER record 3; assuming MM",
                            )));
                        }
                    }
                } else if let Some(tok0) = second.first().filter(|tok| !tok.is_empty()) {
                    board_name = Some(tok0.clone());
                    losses.push(
                        IdfLossCode::ContainerNoncanonical
                            .note(".HEADER record 3 is missing a units token; assuming MM"),
                    );
                }
            }
            IdfFileKind::Library => {
                // Canonical IDF 2.0/3.0 LIBRARY_FILE headers have only one record;
                // accept optional board/library name + units if present in 4.0 or
                // noncanonical files.
                if let (Some(tok0), Some(tok1)) = (second.first(), second.get(1)) {
                    if let Some(u) = IdfUnits::from_token(tok1) {
                        if !tok0.is_empty() && !tok0.eq_ignore_ascii_case("UNITS") {
                            board_name = Some(tok0.clone());
                        }
                        units = Some(u);
                    }
                }
            }
        }
    } else if matches!(file_kind, IdfFileKind::Board | IdfFileKind::Panel) {
        losses.push(
            IdfLossCode::ContainerNoncanonical
                .note(".HEADER is missing record 3 (board name and units); assuming MM"),
        );
    }

    // IDF 4.0 may include additional key-value lines inside `.HEADER` (e.g. `UNITS MM`).
    for extra in records.iter().skip(2) {
        if let (Some(tok0), Some(tok1)) = (extra.first(), extra.get(1)) {
            if tok0.eq_ignore_ascii_case("UNITS") && units.is_none() {
                units = IdfUnits::from_token(tok1);
            }
        }
    }

    Ok(IdfHeader {
        file_kind,
        version,
        version_raw,
        source_system,
        date,
        file_version,
        board_name,
        units,
    })
}

fn parse_section_body(
    ctx: &DecodeContext<'_>,
    name: &str,
    records: &[Vec<String>],
    parsed: &mut ParsedIdf,
) -> Result<(), CodecError> {
    match name {
        "BOARD_OUTLINE" => {
            parse_thickness_outline(
                ctx,
                OutlineSectionKind::BoardOutline,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "PANEL_OUTLINE" => {
            parse_thickness_outline(
                ctx,
                OutlineSectionKind::PanelOutline,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "OTHER_OUTLINE" => {
            parse_other_outline(ctx, records, &mut parsed.outlines, &mut parsed.losses)?;
        }
        "ROUTE_OUTLINE" => {
            parse_routing_outline(
                ctx,
                OutlineSectionKind::RouteOutline,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "ROUTE_KEEPOUT" => {
            parse_routing_outline(
                ctx,
                OutlineSectionKind::RouteKeepout,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "PLACE_OUTLINE" => {
            parse_place_height_outline(
                ctx,
                OutlineSectionKind::PlaceOutline,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "PLACE_KEEPOUT" => {
            parse_place_height_outline(
                ctx,
                OutlineSectionKind::PlaceKeepout,
                records,
                &mut parsed.outlines,
                &mut parsed.losses,
            )?;
        }
        "VIA_KEEPOUT" => {
            parse_via_keepout(ctx, records, &mut parsed.outlines, &mut parsed.losses)?;
        }
        "PLACE_REGION" => {
            parse_place_region(ctx, records, &mut parsed.outlines, &mut parsed.losses)?;
        }
        "DRILLED_HOLES" => {
            parse_drilled_holes(ctx, records, &mut parsed.drilled_holes, &mut parsed.losses)?;
        }
        "PLACEMENT" => {
            parse_placements(ctx, records, &mut parsed.placements, &mut parsed.losses)?;
        }
        "ELECTRICAL" => {
            parse_footprint(
                ctx,
                FootprintClass::Electrical,
                records,
                &mut parsed.footprints,
                &mut parsed.losses,
            )?;
        }
        "MECHANICAL" => {
            parse_footprint(
                ctx,
                FootprintClass::Mechanical,
                records,
                &mut parsed.footprints,
                &mut parsed.losses,
            )?;
        }
        "NOTES" => {
            parse_notes(ctx, records, &mut parsed.notes, &mut parsed.losses)?;
        }
        _ => {
            parsed.unknown_sections.push(name.to_owned());
        }
    }
    Ok(())
}

fn consume_optional_owner(records: &[Vec<String>]) -> (Option<IdfOwner>, usize) {
    if let Some(first) = records.first().filter(|rec| rec.len() == 1) {
        if let Some(owner) = first.first().and_then(|tok| IdfOwner::from_token(tok)) {
            return (Some(owner), 1);
        }
    }
    (None, 0)
}

fn checked_inc(counter: &mut usize) -> bool {
    let Some(next) = (*counter).checked_add(1) else {
        return false;
    };
    *counter = next;
    true
}

fn parse_thickness_outline(
    ctx: &DecodeContext<'_>,
    kind: OutlineSectionKind,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, mut idx) = consume_optional_owner(records);
    let thickness = match records.get(idx) {
        Some(rec) if rec.len() == 1 => match rec.first() {
            Some(tok) => match parse_finite_f64(tok) {
                Some(v) => {
                    checked_inc(&mut idx);
                    Some(v)
                }
                None => {
                    losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                        ".{} thickness '{tok}' is not a finite number",
                        kind.section_name(),
                    )));
                    checked_inc(&mut idx);
                    None
                }
            },
            None => None,
        },
        _ => {
            losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                ".{} is missing its board thickness record",
                kind.section_name()
            )));
            None
        }
    };
    let vertices = parse_outline_vertices(
        ctx,
        kind.section_name(),
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind,
        owner,
        identifier: None,
        thickness_or_height: thickness,
        side: None,
        routing_layers: None,
        vertices,
    });
    Ok(())
}

fn parse_other_outline(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, mut idx) = consume_optional_owner(records);
    let mut identifier = None;
    let mut thickness = None;
    let mut side = None;

    if let Some(rec) = records.get(idx) {
        if let (Some(tok0), Some(tok1)) = (rec.first(), rec.get(1)) {
            if rec.len() <= 3 {
                identifier = Some(tok0.clone());
                thickness = parse_finite_f64(tok1);
                if thickness.is_none() {
                    losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                        ".OTHER_OUTLINE thickness '{tok1}' is not a finite number",
                    )));
                }
                if let Some(side_tok) = rec.get(2) {
                    side = BoardSide::from_token(side_tok);
                    if side.is_none() {
                        losses.push(
                            IdfLossCode::ContainerNoncanonical
                                .note(format!(".OTHER_OUTLINE side '{side_tok}' is unrecognized")),
                        );
                    }
                }
                checked_inc(&mut idx);
            } else {
                losses.push(
                    IdfLossCode::ContainerNoncanonical
                        .note(".OTHER_OUTLINE is missing its identifier and thickness record"),
                );
            }
        } else {
            losses.push(
                IdfLossCode::ContainerNoncanonical
                    .note(".OTHER_OUTLINE is missing its identifier and thickness record"),
            );
        }
    }
    let vertices = parse_outline_vertices(
        ctx,
        "OTHER_OUTLINE",
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind: OutlineSectionKind::OtherOutline,
        owner,
        identifier,
        thickness_or_height: thickness,
        side,
        routing_layers: None,
        vertices,
    });
    Ok(())
}

fn parse_routing_outline(
    ctx: &DecodeContext<'_>,
    kind: OutlineSectionKind,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, mut idx) = consume_optional_owner(records);
    let mut routing_layers = None;
    if let Some(rec) = records.get(idx).filter(|rec| rec.len() == 1) {
        if let Some(tok0) = rec.first() {
            if let Some(layers) = RoutingLayers::from_token(tok0) {
                routing_layers = Some(layers);
                checked_inc(&mut idx);
            } else {
                losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                    ".{} routing layers '{tok0}' is unrecognized",
                    kind.section_name(),
                )));
                checked_inc(&mut idx);
            }
        }
    }
    let vertices = parse_outline_vertices(
        ctx,
        kind.section_name(),
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind,
        owner,
        identifier: None,
        thickness_or_height: None,
        side: None,
        routing_layers,
        vertices,
    });
    Ok(())
}

fn parse_place_height_outline(
    ctx: &DecodeContext<'_>,
    kind: OutlineSectionKind,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, mut idx) = consume_optional_owner(records);
    let mut side = None;
    let mut height = None;
    if let Some(rec) = records.get(idx) {
        if rec.len() == 2 {
            if let (Some(tok0), Some(tok1)) = (rec.first(), rec.get(1)) {
                side = BoardSide::from_token(tok0);
                height = parse_finite_f64(tok1);
                if side.is_none() || height.is_none() {
                    losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                        ".{} header record '{rec:?}' has invalid side or height",
                        kind.section_name(),
                    )));
                }
                checked_inc(&mut idx);
            }
        } else if rec.len() == 1 {
            side = rec.first().and_then(|tok| BoardSide::from_token(tok));
            if side.is_some() {
                checked_inc(&mut idx);
            }
        }
    }
    let vertices = parse_outline_vertices(
        ctx,
        kind.section_name(),
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind,
        owner,
        identifier: None,
        thickness_or_height: height,
        side,
        routing_layers: None,
        vertices,
    });
    Ok(())
}

fn parse_via_keepout(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, idx) = consume_optional_owner(records);
    let vertices = parse_outline_vertices(
        ctx,
        "VIA_KEEPOUT",
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind: OutlineSectionKind::ViaKeepout,
        owner,
        identifier: None,
        thickness_or_height: None,
        side: None,
        routing_layers: None,
        vertices,
    });
    Ok(())
}

fn parse_place_region(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<OutlineSection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (owner, mut idx) = consume_optional_owner(records);
    let mut side = None;
    let mut group_name = None;
    if let Some(rec) = records.get(idx).filter(|rec| rec.len() == 2) {
        if let (Some(tok0), Some(tok1)) = (rec.first(), rec.get(1)) {
            side = BoardSide::from_token(tok0);
            if !tok1.is_empty() {
                group_name = Some(tok1.clone());
            }
            if side.is_none() {
                losses.push(
                    IdfLossCode::ContainerNoncanonical
                        .note(format!(".PLACE_REGION side '{tok0}' is unrecognized")),
                );
            }
            checked_inc(&mut idx);
        }
    }
    let vertices = parse_outline_vertices(
        ctx,
        "PLACE_REGION",
        records.get(idx..).unwrap_or(&[]),
        losses,
    )?;
    out.push(OutlineSection {
        kind: OutlineSectionKind::PlaceRegion,
        owner,
        identifier: group_name,
        thickness_or_height: None,
        side,
        routing_layers: None,
        vertices,
    });
    Ok(())
}

fn parse_outline_vertices(
    ctx: &DecodeContext<'_>,
    section_name: &str,
    records: &[Vec<String>],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<OutlineVertex>, CodecError> {
    let mut vertices = Vec::new();
    let mut skipped = 0usize;
    for rec in records {
        let (Some(t0), Some(t1), Some(t2), Some(t3)) =
            (rec.first(), rec.get(1), rec.get(2), rec.get(3))
        else {
            checked_inc(&mut skipped);
            continue;
        };
        let Ok(loop_label) = t0.parse::<i64>() else {
            checked_inc(&mut skipped);
            continue;
        };
        let (Some(x), Some(y), Some(angle)) = (
            parse_finite_f64(t1),
            parse_finite_f64(t2),
            parse_finite_f64(t3),
        ) else {
            checked_inc(&mut skipped);
            continue;
        };
        ctx.charge_entities(1, "idf outline vertex")?;
        vertices.push(OutlineVertex {
            loop_label,
            x,
            y,
            included_angle_deg: angle,
        });
    }
    if skipped > 0 {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".{section_name} skipped {skipped} malformed outline vertex record(s)"
        )));
    }
    Ok(vertices)
}

fn parse_drilled_holes(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<DrilledHole>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut skipped = 0usize;
    for rec in records {
        let (Some(t0), Some(t1), Some(t2), Some(t3), Some(t4)) =
            (rec.first(), rec.get(1), rec.get(2), rec.get(3), rec.get(4))
        else {
            checked_inc(&mut skipped);
            continue;
        };
        let (Some(diameter), Some(x), Some(y), Some(plating)) = (
            parse_finite_f64(t0),
            parse_finite_f64(t1),
            parse_finite_f64(t2),
            HolePlating::from_token(t3),
        ) else {
            checked_inc(&mut skipped);
            continue;
        };
        if diameter <= 0.0 {
            checked_inc(&mut skipped);
            continue;
        }
        let associated_part = t4.clone();
        let hole_type = rec.get(5).cloned().filter(|s| !s.is_empty());
        let owner = rec.get(6).and_then(|tok| IdfOwner::from_token(tok));
        ctx.charge_entities(1, "idf drilled hole")?;
        out.push(DrilledHole {
            diameter,
            x,
            y,
            plating,
            associated_part,
            hole_type,
            owner,
        });
    }
    if skipped > 0 {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".DRILLED_HOLES skipped {skipped} malformed or non-positive hole record(s)"
        )));
    }
    Ok(())
}

fn parse_placements(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<ComponentPlacement>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut skipped = 0usize;
    let pairs = records.chunks_exact(2);
    let has_unpaired_tail = !pairs.remainder().is_empty();
    for pair in pairs {
        let [id_rec, pose_rec] = pair else {
            break;
        };
        let (Some(pkg), Some(part), Some(refdes)) = (id_rec.first(), id_rec.get(1), id_rec.get(2))
        else {
            checked_inc(&mut skipped);
            continue;
        };
        let Some((x, y, z_offset, rotation_deg, side, status)) = parse_placement_pose(pose_rec)
        else {
            checked_inc(&mut skipped);
            continue;
        };
        ctx.charge_entities(1, "idf component placement")?;
        out.push(ComponentPlacement {
            package_name: pkg.clone(),
            part_number: part.clone(),
            refdes: refdes.clone(),
            x,
            y,
            z_offset,
            rotation_deg,
            side,
            status,
        });
    }
    if has_unpaired_tail {
        checked_inc(&mut skipped);
    }
    if skipped > 0 {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".PLACEMENT skipped {skipped} malformed or unpaired component placement record(s)"
        )));
    }
    Ok(())
}

fn parse_placement_pose(
    rec: &[String],
) -> Option<(f64, f64, f64, f64, BoardSide, PlacementStatus)> {
    // IDF 3.0 / 4.0: X Y Z_offset rotation side status (6 fields)
    // IDF 2.0:       X Y rotation side status (5 fields)
    if let [t0, t1, t2, t3, t4, t5, ..] = rec {
        let x = parse_finite_f64(t0)?;
        let y = parse_finite_f64(t1)?;
        let z_offset = parse_finite_f64(t2)?;
        let rotation_deg = parse_finite_f64(t3)?;
        let side = BoardSide::from_token(t4)?;
        let status = PlacementStatus::from_token(t5)?;
        Some((x, y, z_offset, rotation_deg, side, status))
    } else if let [t0, t1, t2, t3, t4] = rec {
        let x = parse_finite_f64(t0)?;
        let y = parse_finite_f64(t1)?;
        let rotation_deg = parse_finite_f64(t2)?;
        let side = BoardSide::from_token(t3)?;
        let status = PlacementStatus::from_token(t4)?;
        Some((x, y, 0.0, rotation_deg, side, status))
    } else {
        None
    }
}

fn parse_footprint(
    ctx: &DecodeContext<'_>,
    class: FootprintClass,
    records: &[Vec<String>],
    out: &mut Vec<LibraryFootprint>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let section_name = match class {
        FootprintClass::Electrical => "ELECTRICAL",
        FootprintClass::Mechanical => "MECHANICAL",
    };
    let Some(header) = records.first() else {
        losses.push(
            IdfLossCode::ContainerNoncanonical.note(format!(".{section_name} section is empty")),
        );
        return Ok(());
    };
    let (Some(h0), Some(h1), Some(h2), Some(h3)) =
        (header.first(), header.get(1), header.get(2), header.get(3))
    else {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".{section_name} header record requires package name, part number, units, and height"
        )));
        return Ok(());
    };
    let package_name = h0.clone();
    let part_number = h1.clone();
    let units = IdfUnits::from_token(h2).unwrap_or_else(|| {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".{section_name} '{h0}' has unrecognized units '{h2}'; assuming MM",
        )));
        IdfUnits::Mm
    });
    let Some(height) = parse_finite_f64(h3) else {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".{section_name} '{h0}' has non-finite height '{h3}'",
        )));
        return Ok(());
    };

    let mut vertex_records = Vec::new();
    let mut properties = Vec::new();
    let mut skipped_props = 0usize;
    for rec in records.iter().skip(1) {
        if rec
            .first()
            .is_some_and(|tok| tok.eq_ignore_ascii_case("PROP"))
        {
            if let (Some(key), Some(val_tail)) = (rec.get(1), rec.get(2..)) {
                if !val_tail.is_empty() {
                    ctx.charge_entities(1, "idf footprint property")?;
                    properties.push((key.clone(), val_tail.join(" ")));
                } else {
                    checked_inc(&mut skipped_props);
                }
            } else {
                checked_inc(&mut skipped_props);
            }
        } else {
            vertex_records.push(rec.clone());
        }
    }
    if skipped_props > 0 {
        losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
            ".{section_name} '{package_name}' skipped {skipped_props} malformed PROP record(s)"
        )));
    }

    let vertices = parse_outline_vertices(ctx, section_name, &vertex_records, losses)?;
    out.push(LibraryFootprint {
        class,
        package_name,
        part_number,
        units,
        height,
        vertices,
        properties,
    });
    Ok(())
}

fn parse_notes(
    ctx: &DecodeContext<'_>,
    records: &[Vec<String>],
    out: &mut Vec<IdfNote>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut skipped = 0usize;
    for rec in records {
        let (Some(t0), Some(t1), Some(t2), Some(t3), Some(rest)) = (
            rec.first(),
            rec.get(1),
            rec.get(2),
            rec.get(3),
            rec.get(4..),
        ) else {
            checked_inc(&mut skipped);
            continue;
        };
        if rest.is_empty() {
            checked_inc(&mut skipped);
            continue;
        }
        let (Some(x), Some(y), Some(text_height), Some(text_length)) = (
            parse_finite_f64(t0),
            parse_finite_f64(t1),
            parse_finite_f64(t2),
            parse_finite_f64(t3),
        ) else {
            checked_inc(&mut skipped);
            continue;
        };
        ctx.charge_entities(1, "idf note")?;
        out.push(IdfNote {
            x,
            y,
            text_height,
            text_length,
            text: rest.join(" "),
        });
    }
    if skipped > 0 {
        losses.push(
            IdfLossCode::ContainerNoncanonical
                .note(format!(".NOTES skipped {skipped} malformed note record(s)")),
        );
    }
    Ok(())
}

fn parse_finite_f64(raw: &str) -> Option<f64> {
    let value = raw.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

/// Split text on LF, CRLF, or standalone CR line endings.
fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    LineSplitter { rest: text }
}

struct LineSplitter<'a> {
    rest: &'a str,
}

impl<'a> Iterator for LineSplitter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let bytes = self.rest.as_bytes();
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                let line = self.rest.get(..idx).unwrap_or(self.rest);
                self.rest = idx
                    .checked_add(1)
                    .and_then(|next| self.rest.get(next..))
                    .unwrap_or("");
                return Some(line);
            }
            if b == b'\r' {
                let line = self.rest.get(..idx).unwrap_or(self.rest);
                let skip = if idx.checked_add(1).and_then(|next| bytes.get(next)) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                self.rest = idx
                    .checked_add(skip)
                    .and_then(|next| self.rest.get(next..))
                    .unwrap_or("");
                return Some(line);
            }
        }
        let line = self.rest;
        self.rest = "";
        Some(line)
    }
}

/// Tokenize one trimmed IDF record line into whitespace-separated tokens,
/// honoring double-quoted strings (`"..."`).
pub(crate) fn tokenize_line(line: &str) -> Result<Vec<String>, ()> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        if ch == '"' {
            chars.next();
            let mut value = String::new();
            let mut closed = false;
            for c in chars.by_ref() {
                if c == '"' {
                    closed = true;
                    break;
                }
                value.push(c);
            }
            if !closed {
                return Err(());
            }
            tokens.push(value);
        } else {
            let mut value = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_whitespace() {
                    break;
                }
                value.push(c);
                chars.next();
            }
            tokens.push(value);
        }
    }
    Ok(tokens)
}
