// SPDX-License-Identifier: Apache-2.0
//! `SolveSpace` `.slvs` plain-text header detection, bounded record parsing,
//! and container summary construction.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, SlvsRevision};
use crate::loss::SlvsLossCode;

/// Binary magic prefix followed by the ASCII revision tag in `.slvs` files.
pub(crate) const MAGIC_REVA: &[u8] = b"\xb1\xb2\xb3SolveSpaceREVa";

/// Maximum non-header lines scanned from a single `.slvs` document.
// resource-cap: MAX_LINES = 2
const MAX_LINES: usize = 2_000_000;

/// Maximum records retained across all sections in a single `.slvs` document.
// resource-cap: MAX_RECORDS = 2
const MAX_RECORDS: usize = 500_000;

/// Maximum entries retained inside one `Group.remap={...}` block.
// resource-cap: MAX_REMAP_LINES = 2
const MAX_REMAP_LINES: usize = 200_000;

/// Base work allowance for scanning `.slvs` lines; larger inputs scale with
/// input byte length.
// resource-cap: MAX_PARSE_WORK = 4
pub(crate) const MAX_PARSE_WORK: usize = 256 * 1024;

/// Maximum distinct unknown line labels captured into diagnostics.
// resource-cap: MAX_UNKNOWN_SAMPLES = 2
const MAX_UNKNOWN_SAMPLES: usize = 8;

/// Entity type code observed for workplane entities.
pub(crate) const ENTITY_WORKPLANE: u32 = 10_000;
/// Entity type code observed for line-segment entities.
pub(crate) const ENTITY_LINE_SEGMENT: u32 = 11_000;
/// Entity type code observed for circle entities.
pub(crate) const ENTITY_CIRCLE: u32 = 13_000;
/// Entity type code observed for circular-arc entities.
pub(crate) const ENTITY_ARC: u32 = 14_000;

/// Group type code observed for linked external `.slvs` file groups.
pub(crate) const GROUP_LINKED: u32 = 5_300;

/// One parsed `Group` record (`AddGroup`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GroupRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) group_type: Option<u32>,
    pub(crate) subtype: Option<u32>,
    pub(crate) name: Option<String>,
    pub(crate) order: Option<i64>,
    pub(crate) active_workplane: Option<u32>,
    pub(crate) op_a: Option<u32>,
    pub(crate) visible: Option<bool>,
    pub(crate) suppress: Option<bool>,
    pub(crate) remap_count: usize,
    pub(crate) imp_file: Option<String>,
    pub(crate) imp_file_rel: Option<String>,
}

/// One parsed `Param` record (`AddParam`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParamRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) value: Option<f64>,
}

/// One parsed `Request` record (`AddRequest`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RequestRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) request_type: Option<u32>,
    pub(crate) group: Option<u32>,
    pub(crate) workplane: Option<u32>,
    pub(crate) construction: bool,
    pub(crate) style: Option<u32>,
}

/// One parsed `Entity` record (`AddEntity`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct EntityRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) entity_type: Option<u32>,
    pub(crate) construction: bool,
    pub(crate) act_visible: Option<bool>,
    pub(crate) workplane: Option<u32>,
    pub(crate) style: Option<u32>,
    pub(crate) point_refs: [Option<u32>; 3],
    pub(crate) normal_ref: Option<u32>,
    pub(crate) distance_ref: Option<u32>,
    pub(crate) act_point: [Option<f64>; 3],
    pub(crate) act_normal: [Option<f64>; 4],
    pub(crate) act_distance: Option<f64>,
}

/// One parsed `Constraint` record (`AddConstraint`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ConstraintRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) constraint_type: Option<u32>,
    pub(crate) group: Option<u32>,
    pub(crate) workplane: Option<u32>,
    pub(crate) pt_a: Option<u32>,
    pub(crate) pt_b: Option<u32>,
    pub(crate) entity_a: Option<u32>,
    pub(crate) entity_b: Option<u32>,
    pub(crate) val_a: Option<f64>,
    pub(crate) other: Option<bool>,
    pub(crate) reference: Option<bool>,
}

/// One parsed `Style` record (`AddStyle`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct StyleRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) name: Option<String>,
    pub(crate) width: Option<f64>,
    pub(crate) color: Option<u32>,
    pub(crate) visible: Option<bool>,
    pub(crate) exportable: Option<bool>,
}

/// One parsed cached `Surface` block (`AddSurface`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) color: Option<u32>,
    pub(crate) face_id: Option<u32>,
    pub(crate) deg_m: Option<u32>,
    pub(crate) deg_n: Option<u32>,
    pub(crate) ctrl_count: usize,
    pub(crate) trim_count: usize,
}

/// One parsed cached `Curve` block (`AddCurve`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CurveRecord {
    pub(crate) handle: Option<u32>,
    pub(crate) is_exact: Option<bool>,
    pub(crate) degree: Option<u32>,
    pub(crate) surf_a: Option<u32>,
    pub(crate) surf_b: Option<u32>,
    pub(crate) ctrl_count: usize,
    pub(crate) point_count: usize,
}

/// Parsed `.slvs` document contents and inventory counters.
#[derive(Debug, Clone)]
pub(crate) struct ParsedSlvs {
    pub(crate) revision: SlvsRevision,
    pub(crate) header_len: usize,
    pub(crate) line_count: usize,
    pub(crate) groups: Vec<GroupRecord>,
    pub(crate) params: Vec<ParamRecord>,
    pub(crate) requests: Vec<RequestRecord>,
    pub(crate) entities: Vec<EntityRecord>,
    pub(crate) entity_index: BTreeMap<u32, usize>,
    pub(crate) constraints: Vec<ConstraintRecord>,
    pub(crate) styles: Vec<StyleRecord>,
    pub(crate) surfaces: Vec<SurfaceRecord>,
    pub(crate) curves: Vec<CurveRecord>,
    pub(crate) total_surface_ctrls: usize,
    pub(crate) total_surface_trims: usize,
    pub(crate) total_curve_ctrls: usize,
    pub(crate) total_curve_points: usize,
    pub(crate) unknown_line_count: usize,
    pub(crate) unknown_record_count: usize,
    pub(crate) noncanonical_count: usize,
    pub(crate) losses: Vec<LossNote>,
}

/// Classifies the file header bytes for format detection.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    if parse_header(prefix.window()).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Parses the opening `SolveSpaceREVa` signature and line terminator.
pub(crate) fn parse_header(bytes: &[u8]) -> Option<(SlvsRevision, usize)> {
    let rest = bytes.strip_prefix(MAGIC_REVA)?;
    if rest.starts_with(b"\r\n") {
        Some((SlvsRevision::RevA, MAGIC_REVA.len() + 2))
    } else if rest.starts_with(b"\n") {
        Some((SlvsRevision::RevA, MAGIC_REVA.len() + 1))
    } else {
        None
    }
}

/// Returns the dialect declared-field list for a parsed revision.
pub(crate) fn declared_entries(revision: SlvsRevision) -> Vec<(NonBlankString, String)> {
    vec![
        (
            cadmpeg_core::nonblank_const!("revision"),
            revision.tag().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("header"),
            revision.header_label().to_owned(),
        ),
    ]
}

/// Parses a `.slvs` document under bounded line, record, and work limits.
pub(crate) fn parse(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
    work: &WorkBudget,
) -> Result<ParsedSlvs, CodecError> {
    let bytes = root.window();
    let Some((revision, header_len)) = parse_header(bytes) else {
        return Err(CodecError::WrongFormat(
            "missing SolveSpaceREVa header".to_owned(),
        ));
    };

    let mut state = ParserState {
        revision,
        header_len,
        line_count: 0,
        groups: Vec::new(),
        params: Vec::new(),
        requests: Vec::new(),
        entities: Vec::new(),
        entity_index: BTreeMap::new(),
        constraints: Vec::new(),
        styles: Vec::new(),
        surfaces: Vec::new(),
        curves: Vec::new(),
        total_surface_ctrls: 0,
        total_surface_trims: 0,
        total_curve_ctrls: 0,
        total_curve_points: 0,
        unknown_line_count: 0,
        unknown_record_count: 0,
        noncanonical_count: 0,
        invalid_utf8_count: 0,
        duplicate_entity_handles: 0,
        capped: false,
        unknown_samples: BTreeSet::new(),
        losses: Vec::new(),
        cur_group: None,
        cur_param: None,
        cur_request: None,
        cur_entity: None,
        cur_constraint: None,
        cur_style: None,
        cur_surface: None,
        cur_curve: None,
        in_remap: false,
        remap_lines: 0,
        total_records: 0,
    };

    let body = bytes.get(header_len..).unwrap_or(&[]);
    let mut offset = 0usize;
    while offset < body.len() {
        if state.line_count >= MAX_LINES {
            state.capped = true;
            state.losses.push(SlvsLossCode::BodyScanCapped.note(format!(
                "stopped scanning after {MAX_LINES} lines (line cap)"
            )));
            break;
        }
        let Some(next_nl) = body[offset..].iter().position(|&b| b == b'\n') else {
            let line_bytes = strip_cr(&body[offset..]);
            if !work.charge() {
                state.capped = true;
                state.losses.push(
                    SlvsLossCode::BodyScanCapped
                        .note("stopped scanning after reaching parse work budget"),
                );
                break;
            }
            state.line_count += 1;
            state.process_line(line_bytes);
            break;
        };
        let line_bytes = strip_cr(&body[offset..offset + next_nl]);
        offset += next_nl + 1;
        if !work.charge() {
            state.capped = true;
            state.losses.push(
                SlvsLossCode::BodyScanCapped
                    .note("stopped scanning after reaching parse work budget"),
            );
            break;
        }
        state.line_count += 1;
        state.process_line(line_bytes);
        if state.capped {
            break;
        }
    }

    state.finish();
    Ok(state.into_parsed())
}

/// Builds a [`ContainerSummary`] for `cadmpeg inspect` and `Codec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work_bytes = root
        .window()
        .len()
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("SLVS input length overflow".to_owned()))?;
    let work = WorkBudget::new(MAX_PARSE_WORK.max(work_bytes));
    let parsed = parse(ctx, root, &work)?;

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert("revision".to_owned(), parsed.revision.tag().to_owned());
    header_attrs.insert(
        "header".to_owned(),
        parsed.revision.header_label().to_owned(),
    );
    header_attrs.insert("units".to_owned(), "mm".to_owned());
    header_attrs.insert("lines".to_owned(), parsed.line_count.to_string());

    let mut entries = vec![ContainerEntry {
        name: "header".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(parsed.header_len)),
        attributes: header_attrs,
    }];

    push_count_entry(
        &mut entries,
        "groups",
        ContainerRole::Document,
        parsed.groups.len(),
    );
    push_count_entry(
        &mut entries,
        "params",
        ContainerRole::Metadata,
        parsed.params.len(),
    );
    push_count_entry(
        &mut entries,
        "requests",
        ContainerRole::EntityRecords,
        parsed.requests.len(),
    );
    push_count_entry(
        &mut entries,
        "entities",
        ContainerRole::EntityRecords,
        parsed.entities.len(),
    );
    push_count_entry(
        &mut entries,
        "constraints",
        ContainerRole::ModelData,
        parsed.constraints.len(),
    );
    push_count_entry(
        &mut entries,
        "styles",
        ContainerRole::Properties,
        parsed.styles.len(),
    );
    if !parsed.surfaces.is_empty() {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), parsed.surfaces.len().to_string());
        attrs.insert(
            "control_points".to_owned(),
            parsed.total_surface_ctrls.to_string(),
        );
        attrs.insert("trims".to_owned(), parsed.total_surface_trims.to_string());
        entries.push(ContainerEntry {
            name: "surfaces".to_owned(),
            role: ContainerRole::Brep,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }
    if !parsed.curves.is_empty() {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), parsed.curves.len().to_string());
        attrs.insert(
            "control_points".to_owned(),
            parsed.total_curve_ctrls.to_string(),
        );
        attrs.insert(
            "sampled_points".to_owned(),
            parsed.total_curve_points.to_string(),
        );
        entries.push(ContainerEntry {
            name: "curves".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }

    let links = collect_linked_files(&parsed.groups);
    for (handle, uri) in &links {
        let mut attrs = BTreeMap::new();
        attrs.insert("group_handle".to_owned(), format!("{handle:08x}"));
        entries.push(ContainerEntry {
            name: uri.clone(),
            role: ContainerRole::ExternalReference,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }

    let notes = vec![format!(
        "SolveSpace {} ({} group(s), {} param(s), {} request(s), {} entity(ies), {} constraint(s), {} surface(s), {} curve(s))",
        parsed.revision.header_label(),
        parsed.groups.len(),
        parsed.params.len(),
        parsed.requests.len(),
        parsed.entities.len(),
        parsed.constraints.len(),
        parsed.surfaces.len(),
        parsed.curves.len(),
    )];

    Ok(ContainerSummary::classified(
        dialect::layers(parsed.revision, declared_entries(parsed.revision)),
        ContainerKind::Flat,
        entries,
        parsed.losses,
        notes,
    ))
}

/// Collects unique external link targets from parsed groups in encounter order.
pub(crate) fn collect_linked_files(groups: &[GroupRecord]) -> Vec<(u32, String)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (idx, group) in groups.iter().enumerate() {
        let candidate = group
            .imp_file_rel
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| group.imp_file.as_deref().filter(|s| !s.trim().is_empty()));
        if let Some(uri) = candidate {
            if seen.insert(uri.to_owned()) {
                let fallback = idx.checked_add(1).and_then(|v| u32::try_from(v).ok());
                if let Some(handle) = group.handle.or(fallback) {
                    out.push((handle, uri.to_owned()));
                }
            }
        }
    }
    out
}

fn push_count_entry(
    entries: &mut Vec<ContainerEntry>,
    name: &str,
    role: ContainerRole,
    count: usize,
) {
    if count == 0 {
        return;
    }
    let mut attrs = BTreeMap::new();
    attrs.insert("records".to_owned(), count.to_string());
    entries.push(ContainerEntry {
        name: name.to_owned(),
        role,
        storage: EntryStorage::Directory,
        attributes: attrs,
    });
}

fn strip_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

struct ParserState {
    revision: SlvsRevision,
    header_len: usize,
    line_count: usize,
    groups: Vec<GroupRecord>,
    params: Vec<ParamRecord>,
    requests: Vec<RequestRecord>,
    entities: Vec<EntityRecord>,
    entity_index: BTreeMap<u32, usize>,
    constraints: Vec<ConstraintRecord>,
    styles: Vec<StyleRecord>,
    surfaces: Vec<SurfaceRecord>,
    curves: Vec<CurveRecord>,
    total_surface_ctrls: usize,
    total_surface_trims: usize,
    total_curve_ctrls: usize,
    total_curve_points: usize,
    unknown_line_count: usize,
    unknown_record_count: usize,
    noncanonical_count: usize,
    invalid_utf8_count: usize,
    duplicate_entity_handles: usize,
    capped: bool,
    unknown_samples: BTreeSet<String>,
    losses: Vec<LossNote>,
    cur_group: Option<GroupRecord>,
    cur_param: Option<ParamRecord>,
    cur_request: Option<RequestRecord>,
    cur_entity: Option<EntityRecord>,
    cur_constraint: Option<ConstraintRecord>,
    cur_style: Option<StyleRecord>,
    cur_surface: Option<SurfaceRecord>,
    cur_curve: Option<CurveRecord>,
    in_remap: bool,
    remap_lines: usize,
    total_records: usize,
}

impl ParserState {
    fn bump_record(&mut self) -> bool {
        if self.total_records >= MAX_RECORDS {
            self.capped = true;
            self.losses.push(SlvsLossCode::BodyScanCapped.note(format!(
                "stopped parsing after {MAX_RECORDS} records (record cap)"
            )));
            return false;
        }
        self.total_records += 1;
        true
    }

    fn process_line(&mut self, raw: &[u8]) {
        let Ok(line) = std::str::from_utf8(raw) else {
            self.invalid_utf8_count += 1;
            self.noncanonical_count += 1;
            return;
        };

        if self.in_remap {
            if line.trim() == "}" {
                self.in_remap = false;
                return;
            }
            if self.remap_lines >= MAX_REMAP_LINES {
                self.capped = true;
                self.losses.push(SlvsLossCode::BodyScanCapped.note(format!(
                    "stopped parsing Group.remap block after {MAX_REMAP_LINES} entries"
                )));
                return;
            }
            self.remap_lines += 1;
            if let Some(group) = self.cur_group.as_mut() {
                group.remap_count += 1;
            }
            return;
        }

        if line.is_empty() {
            return;
        }

        if let Some(rest) = line.strip_prefix("Group.") {
            self.parse_group_field(rest);
        } else if let Some(rest) = line.strip_prefix("Param.") {
            self.parse_param_field(rest);
        } else if let Some(rest) = line.strip_prefix("Request.") {
            self.parse_request_field(rest);
        } else if let Some(rest) = line.strip_prefix("Entity.") {
            self.parse_entity_field(rest);
        } else if let Some(rest) = line.strip_prefix("Constraint.") {
            self.parse_constraint_field(rest);
        } else if let Some(rest) = line.strip_prefix("Style.") {
            self.parse_style_field(rest);
        } else if let Some(rest) = line.strip_prefix("Surface ") {
            self.parse_surface_header(rest);
        } else if line.starts_with("SCtrl ") {
            if let Some(surf) = self.cur_surface.as_mut() {
                surf.ctrl_count += 1;
                self.total_surface_ctrls += 1;
            } else {
                self.noncanonical_count += 1;
            }
        } else if line.starts_with("TrimBy ") {
            if let Some(surf) = self.cur_surface.as_mut() {
                surf.trim_count += 1;
                self.total_surface_trims += 1;
            } else {
                self.noncanonical_count += 1;
            }
        } else if let Some(rest) = line.strip_prefix("Curve ") {
            self.parse_curve_header(rest);
        } else if line.starts_with("CCtrl ") {
            if let Some(curve) = self.cur_curve.as_mut() {
                curve.ctrl_count += 1;
                self.total_curve_ctrls += 1;
            } else {
                self.noncanonical_count += 1;
            }
        } else if line.starts_with("CurvePt ") {
            if let Some(curve) = self.cur_curve.as_mut() {
                curve.point_count += 1;
                self.total_curve_points += 1;
            } else {
                self.noncanonical_count += 1;
            }
        } else {
            self.process_commit_or_unknown(line);
        }
    }

    fn process_commit_or_unknown(&mut self, line: &str) {
        match line {
            "AddGroup" => {
                if let Some(group) = self.cur_group.take() {
                    if self.bump_record() {
                        self.groups.push(group);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddParam" => {
                if let Some(param) = self.cur_param.take() {
                    if self.bump_record() {
                        self.params.push(param);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddRequest" => {
                if let Some(req) = self.cur_request.take() {
                    if self.bump_record() {
                        self.requests.push(req);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddEntity" => {
                if let Some(ent) = self.cur_entity.take() {
                    if self.bump_record() {
                        let idx = self.entities.len();
                        if let Some(handle) = ent.handle {
                            if let std::collections::btree_map::Entry::Vacant(slot) =
                                self.entity_index.entry(handle)
                            {
                                slot.insert(idx);
                            } else {
                                self.duplicate_entity_handles += 1;
                                self.noncanonical_count += 1;
                            }
                        }
                        self.entities.push(ent);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddConstraint" => {
                if let Some(con) = self.cur_constraint.take() {
                    if self.bump_record() {
                        self.constraints.push(con);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddStyle" => {
                if let Some(style) = self.cur_style.take() {
                    if self.bump_record() {
                        self.styles.push(style);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddSurface" => {
                if let Some(surf) = self.cur_surface.take() {
                    if self.bump_record() {
                        self.surfaces.push(surf);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            "AddCurve" => {
                if let Some(curve) = self.cur_curve.take() {
                    if self.bump_record() {
                        self.curves.push(curve);
                    }
                } else {
                    self.noncanonical_count += 1;
                }
            }
            other if other.starts_with("Add") => {
                self.unknown_record_count += 1;
                if self.unknown_samples.len() < MAX_UNKNOWN_SAMPLES {
                    self.unknown_samples.insert(other.to_owned());
                }
            }
            other => {
                self.unknown_line_count += 1;
                if self.unknown_samples.len() < MAX_UNKNOWN_SAMPLES {
                    let prefix = other
                        .split_once('=')
                        .map(|(k, _)| k)
                        .or_else(|| other.split_once(' ').map(|(k, _)| k))
                        .unwrap_or(other);
                    let truncated: String = prefix.chars().take(32).collect();
                    self.unknown_samples.insert(truncated);
                }
            }
        }
    }

    fn parse_group_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let group = self.cur_group.get_or_insert_with(GroupRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v" => group.handle = parse_hex_u32(val, nc),
            "type" => group.group_type = parse_u32(val, nc),
            "subtype" => group.subtype = parse_u32(val, nc),
            "name" => group.name = Some(val.to_owned()),
            "order" => group.order = parse_i64(val, nc),
            "activeWorkplane.v" => group.active_workplane = parse_hex_u32(val, nc),
            "opA.v" => group.op_a = parse_hex_u32(val, nc),
            "visible" => group.visible = parse_bool(val, nc),
            "suppress" => group.suppress = parse_bool(val, nc),
            "impFile" => {
                if !val.is_empty() {
                    group.imp_file = Some(val.to_owned());
                }
            }
            "impFileRel" => {
                if !val.is_empty() {
                    group.imp_file_rel = Some(val.to_owned());
                }
            }
            "remap" => {
                if val.trim() == "{" {
                    self.in_remap = true;
                    self.remap_lines = 0;
                } else {
                    *nc += 1;
                }
            }
            _ => {}
        }
    }

    fn parse_param_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let param = self.cur_param.get_or_insert_with(ParamRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v." => param.handle = parse_hex_u32(val, nc),
            "h.v" => {
                *nc += 1;
                param.handle = parse_hex_u32(val, nc);
            }
            "val" => param.value = parse_f64(val, nc),
            _ => {}
        }
    }

    fn parse_request_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let req = self.cur_request.get_or_insert_with(RequestRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v" => req.handle = parse_hex_u32(val, nc),
            "type" => req.request_type = parse_u32(val, nc),
            "group.v" => req.group = parse_hex_u32(val, nc),
            "workplane.v" => req.workplane = parse_hex_u32(val, nc),
            "construction" => req.construction = parse_bool(val, nc).unwrap_or(false),
            "style" => req.style = parse_hex_u32(val, nc),
            _ => {}
        }
    }

    fn parse_entity_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let ent = self.cur_entity.get_or_insert_with(EntityRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v" => ent.handle = parse_hex_u32(val, nc),
            "type" => ent.entity_type = parse_u32(val, nc),
            "construction" => ent.construction = parse_bool(val, nc).unwrap_or(false),
            "actVisible" => ent.act_visible = parse_bool(val, nc),
            "workplane.v" => ent.workplane = parse_hex_u32(val, nc),
            "style" => ent.style = parse_hex_u32(val, nc),
            "point[0].v" => ent.point_refs[0] = parse_hex_u32(val, nc),
            "point[1].v" => ent.point_refs[1] = parse_hex_u32(val, nc),
            "point[2].v" => ent.point_refs[2] = parse_hex_u32(val, nc),
            "normal.v" => ent.normal_ref = parse_hex_u32(val, nc),
            "distance.v" => ent.distance_ref = parse_hex_u32(val, nc),
            "actPoint.x" => ent.act_point[0] = parse_f64(val, nc),
            "actPoint.y" => ent.act_point[1] = parse_f64(val, nc),
            "actPoint.z" => ent.act_point[2] = parse_f64(val, nc),
            "actNormal.w" => ent.act_normal[0] = parse_f64(val, nc),
            "actNormal.vx" => ent.act_normal[1] = parse_f64(val, nc),
            "actNormal.vy" => ent.act_normal[2] = parse_f64(val, nc),
            "actNormal.vz" => ent.act_normal[3] = parse_f64(val, nc),
            "actDistance" => ent.act_distance = parse_f64(val, nc),
            _ => {}
        }
    }

    fn parse_constraint_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let con = self
            .cur_constraint
            .get_or_insert_with(ConstraintRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v" => con.handle = parse_hex_u32(val, nc),
            "type" => con.constraint_type = parse_u32(val, nc),
            "group.v" => con.group = parse_hex_u32(val, nc),
            "workplane.v" => con.workplane = parse_hex_u32(val, nc),
            "ptA.v" => con.pt_a = parse_hex_u32(val, nc),
            "ptB.v" => con.pt_b = parse_hex_u32(val, nc),
            "entityA.v" => con.entity_a = parse_hex_u32(val, nc),
            "entityB.v" => con.entity_b = parse_hex_u32(val, nc),
            "valA" => con.val_a = parse_f64(val, nc),
            "other" => con.other = parse_bool(val, nc),
            "reference" => con.reference = parse_bool(val, nc),
            _ => {}
        }
    }

    fn parse_style_field(&mut self, rest: &str) {
        let Some((key, val)) = rest.split_once('=') else {
            self.noncanonical_count += 1;
            return;
        };
        let style = self.cur_style.get_or_insert_with(StyleRecord::default);
        let nc = &mut self.noncanonical_count;
        match key {
            "h.v" => style.handle = parse_hex_u32(val, nc),
            "name" => style.name = Some(val.to_owned()),
            "width" => style.width = parse_f64(val, nc),
            "color" => style.color = parse_hex_u32(val, nc),
            "visible" => style.visible = parse_bool(val, nc),
            "exportable" => style.exportable = parse_bool(val, nc),
            _ => {}
        }
    }

    fn parse_surface_header(&mut self, rest: &str) {
        let mut parts = rest.split_whitespace();
        let nc = &mut self.noncanonical_count;
        let surf = SurfaceRecord {
            handle: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            color: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            face_id: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            deg_m: parts.next().and_then(|s| parse_u32(s, nc)),
            deg_n: parts.next().and_then(|s| parse_u32(s, nc)),
            ctrl_count: 0,
            trim_count: 0,
        };
        if self.cur_surface.is_some() {
            *nc += 1;
        }
        self.cur_surface = Some(surf);
    }

    fn parse_curve_header(&mut self, rest: &str) {
        let mut parts = rest.split_whitespace();
        let nc = &mut self.noncanonical_count;
        let curve = CurveRecord {
            handle: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            is_exact: parts.next().and_then(|s| parse_bool(s, nc)),
            degree: parts.next().and_then(|s| parse_u32(s, nc)),
            surf_a: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            surf_b: parts.next().and_then(|s| parse_hex_u32(s, nc)),
            ctrl_count: 0,
            point_count: 0,
        };
        if self.cur_curve.is_some() {
            *nc += 1;
        }
        self.cur_curve = Some(curve);
    }
}

fn parse_hex_u32(val: &str, noncanonical_count: &mut usize) -> Option<u32> {
    let parsed = u32::from_str_radix(val.trim(), 16).ok();
    if parsed.is_none() {
        *noncanonical_count += 1;
    }
    parsed
}

fn parse_u32(val: &str, noncanonical_count: &mut usize) -> Option<u32> {
    let parsed = val.trim().parse::<u32>().ok();
    if parsed.is_none() {
        *noncanonical_count += 1;
    }
    parsed
}

fn parse_i64(val: &str, noncanonical_count: &mut usize) -> Option<i64> {
    let parsed = val.trim().parse::<i64>().ok();
    if parsed.is_none() {
        *noncanonical_count += 1;
    }
    parsed
}

fn parse_f64(val: &str, noncanonical_count: &mut usize) -> Option<f64> {
    let parsed = val.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    if parsed.is_none() {
        *noncanonical_count += 1;
    }
    parsed
}

fn parse_bool(val: &str, noncanonical_count: &mut usize) -> Option<bool> {
    match val.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => {
            *noncanonical_count += 1;
            None
        }
    }
}

impl ParserState {
    fn finish(&mut self) {
        let dangling = self.in_remap
            || self.cur_group.is_some()
            || self.cur_param.is_some()
            || self.cur_request.is_some()
            || self.cur_entity.is_some()
            || self.cur_constraint.is_some()
            || self.cur_style.is_some()
            || self.cur_surface.is_some()
            || self.cur_curve.is_some();
        if dangling && !self.capped {
            self.noncanonical_count += 1;
        }

        if self.noncanonical_count > 0 {
            let mut details = vec![format!(
                "{} noncanonical token(s) or frame issue(s)",
                self.noncanonical_count
            )];
            if self.in_remap {
                details.push("unterminated Group.remap block".to_owned());
            } else if dangling {
                details.push("uncommitted record fields at EOF".to_owned());
            }
            if self.invalid_utf8_count > 0 {
                details.push(format!("{} non-UTF-8 line(s)", self.invalid_utf8_count));
            }
            if self.duplicate_entity_handles > 0 {
                details.push(format!(
                    "{} duplicate entity handle(s)",
                    self.duplicate_entity_handles
                ));
            }
            self.losses
                .push(SlvsLossCode::ContainerNoncanonical.note(details.join("; ")));
        }

        if self.unknown_line_count > 0 || self.unknown_record_count > 0 {
            let sample = if self.unknown_samples.is_empty() {
                String::new()
            } else {
                let items: Vec<&str> = self.unknown_samples.iter().map(String::as_str).collect();
                format!(" (samples: {})", items.join(", "))
            };
            self.losses.push(SlvsLossCode::RecordUnknown.note(format!(
                "{} unrecognized line(s) and {} unrecognized Add* record(s){sample}",
                self.unknown_line_count, self.unknown_record_count
            )));
        }
    }

    fn into_parsed(self) -> ParsedSlvs {
        ParsedSlvs {
            revision: self.revision,
            header_len: self.header_len,
            line_count: self.line_count,
            groups: self.groups,
            params: self.params,
            requests: self.requests,
            entities: self.entities,
            entity_index: self.entity_index,
            constraints: self.constraints,
            styles: self.styles,
            surfaces: self.surfaces,
            curves: self.curves,
            total_surface_ctrls: self.total_surface_ctrls,
            total_surface_trims: self.total_surface_trims,
            total_curve_ctrls: self.total_curve_ctrls,
            total_curve_points: self.total_curve_points,
            unknown_line_count: self.unknown_line_count,
            unknown_record_count: self.unknown_record_count,
            noncanonical_count: self.noncanonical_count,
            losses: self.losses,
        }
    }
}
