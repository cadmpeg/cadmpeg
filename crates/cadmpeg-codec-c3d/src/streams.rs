// SPDX-License-Identifier: Apache-2.0
//! Bounded C3D Labs model body scanning: framed `C3DS` sections, ASCII section
//! inventory, embedded RFC 1950 zlib stream probing, C3D kernel class marker
//! detection (`MbModel`, `MbSolid`, `MbFace`, `MbSurface`, `MbCurve*`,
//! `MbMesh`, `MbAssembly`, `MbInstance`, `MbAttribute`), and header/model
//! metadata extraction under [`WorkBudget`] and [`DecodeContext`] bounds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeSet;

use cadmpeg_container::compression::{inflate_zlib_member_probe, ZlibMemberProbe};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    index_from_u32, ArenaClass, DecodeContext, ExpandSpec, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::header::{Endianness, StreamEncoding};
use crate::loss::C3dLossCode;

const SECTION_MAGIC: &[u8; 4] = b"C3DS";
const SECTION_HEADER_LEN: usize = 12;
const SECTION_FLAG_ZLIB: u16 = 0x0001;

// resource-cap: MAX_CONTAINER_WORK = 4
pub(crate) const MAX_CONTAINER_WORK: usize = 256 * 1024;

// resource-cap: MAX_BODY_SCAN_BYTES = 2
const MAX_BODY_SCAN_BYTES: usize = 16 * 1024 * 1024;

// resource-cap: MAX_SECTIONS = 2
const MAX_SECTIONS: usize = 256;

// resource-cap: MAX_ZLIB_STREAMS = 2
const MAX_ZLIB_STREAMS: usize = 128;

// resource-cap: MAX_ZLIB_INSPECT_BYTES = 2
const MAX_ZLIB_INSPECT_BYTES: usize = 256 * 1024;

// resource-cap: MAX_METADATA_VALUE_CHARS = 1
const MAX_METADATA_VALUE_CHARS: usize = 256;

// resource-cap: MAX_METADATA_LINE_CHARS = 1
const MAX_METADATA_LINE_CHARS: usize = MAX_METADATA_VALUE_CHARS + 64;

// resource-cap: MAX_UTF16_SCAN_BYTES = 2
const MAX_UTF16_SCAN_BYTES: usize = 256 * 1024;

// resource-cap: MAX_DISCOVERED_CLASSES = 1
const MAX_DISCOVERED_CLASSES: usize = 32;

/// C3D kernel object-family flags observed across sections, raw segments, and
/// inflated zlib payloads.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectFamilyFlags(u8);

impl ObjectFamilyFlags {
    const MODEL: u8 = 1 << 0;
    const BREP: u8 = 1 << 1;
    const CURVES: u8 = 1 << 2;
    const MESH: u8 = 1 << 3;
    const ASSEMBLY: u8 = 1 << 4;
    const ATTRIBUTES: u8 = 1 << 5;

    pub(crate) const fn has_model(self) -> bool {
        (self.0 & Self::MODEL) != 0
    }

    pub(crate) const fn has_brep(self) -> bool {
        (self.0 & Self::BREP) != 0
    }

    pub(crate) const fn has_curves(self) -> bool {
        (self.0 & Self::CURVES) != 0
    }

    pub(crate) const fn has_mesh(self) -> bool {
        (self.0 & Self::MESH) != 0
    }

    pub(crate) const fn has_assembly(self) -> bool {
        (self.0 & Self::ASSEMBLY) != 0
    }

    pub(crate) const fn has_attributes(self) -> bool {
        (self.0 & Self::ATTRIBUTES) != 0
    }

    fn set(&mut self, bit: u8) {
        self.0 |= bit;
    }

    fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Model-level metadata extracted from C3D headers, sections, or payload text.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelMetadata {
    pub(crate) model_name: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) application: Option<String>,
    pub(crate) units: Option<String>,
    pub(crate) schema: Option<String>,
    pub(crate) created: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) source_file: Option<String>,
}

/// One structured binary (`C3DS`) or ASCII (`SECTION`) record discovered in the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FramedSectionRecord {
    pub(crate) name: String,
    pub(crate) kind_code: Option<u16>,
    pub(crate) offset: usize,
    pub(crate) stored_len: usize,
    pub(crate) expanded_len: Option<usize>,
    pub(crate) compressed: bool,
    pub(crate) role: ContainerRole,
    pub(crate) label: &'static str,
}

/// One validated embedded RFC 1950 zlib stream discovered outside framed sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZlibStreamRecord {
    pub(crate) offset: usize,
    pub(crate) compressed_len: usize,
    pub(crate) uncompressed_len: usize,
    pub(crate) header_hex: String,
    pub(crate) role: ContainerRole,
    pub(crate) label: &'static str,
}

/// One raw uncompressed body segment located outside framed sections and zlib streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawSegmentRecord {
    pub(crate) offset: usize,
    pub(crate) len: usize,
    pub(crate) role: ContainerRole,
    pub(crate) label: &'static str,
}

/// Aggregated result of bounded body, section, zlib, class, and metadata scanning.
#[derive(Debug, Default)]
pub(crate) struct BodyScanResult {
    pub(crate) body_len: usize,
    pub(crate) sections: Vec<FramedSectionRecord>,
    pub(crate) zlib_streams: Vec<ZlibStreamRecord>,
    pub(crate) raw_segments: Vec<RawSegmentRecord>,
    pub(crate) families: ObjectFamilyFlags,
    pub(crate) discovered_classes: BTreeSet<&'static str>,
    pub(crate) metadata: ModelMetadata,
    pub(crate) scan_capped: bool,
    pub(crate) unreadable_sections: usize,
    pub(crate) corrupt_zlib_candidates: usize,
    pub(crate) given_up: Vec<GivenUpPart>,
}

const MODEL_MARKERS: &[(&[u8], &str)] = &[(b"MbModel", "MbModel"), (b"MbItem", "MbItem")];

const BREP_MARKERS: &[(&[u8], &str)] = &[
    (b"MbSolid", "MbSolid"),
    (b"MbFaceShell", "MbFaceShell"),
    (b"MbFace", "MbFace"),
    (b"MbSurface", "MbSurface"),
    (b"MbPlane", "MbPlane"),
    (b"MbCylinderSurface", "MbCylinderSurface"),
    (b"MbConeSurface", "MbConeSurface"),
    (b"MbSphereSurface", "MbSphereSurface"),
    (b"MbTorusSurface", "MbTorusSurface"),
    (b"MbSplineSurface", "MbSplineSurface"),
    (b"MbLoop", "MbLoop"),
    (b"MbCurveEdge", "MbCurveEdge"),
    (b"MbOrientedEdge", "MbOrientedEdge"),
    (b"MbVertex", "MbVertex"),
];

const CURVE_MARKERS: &[(&[u8], &str)] = &[
    (b"MbWireFrame", "MbWireFrame"),
    (b"MbPointFrame", "MbPointFrame"),
    (b"MbCurve3D", "MbCurve3D"),
    (b"MbCurve", "MbCurve"),
    (b"MbLineSegment3D", "MbLineSegment3D"),
    (b"MbArc3D", "MbArc3D"),
    (b"MbNurbs3D", "MbNurbs3D"),
    (b"MbNurbs", "MbNurbs"),
    (b"MbContour3D", "MbContour3D"),
    (b"MbContour", "MbContour"),
    (b"MbPolyCurve3D", "MbPolyCurve3D"),
];

const MESH_MARKERS: &[(&[u8], &str)] = &[
    (b"MbMesh", "MbMesh"),
    (b"MbGrid", "MbGrid"),
    (b"MbPolygon3D", "MbPolygon3D"),
    (b"MbApex3D", "MbApex3D"),
];

const ASSEMBLY_MARKERS: &[(&[u8], &str)] = &[
    (b"MbAssembly", "MbAssembly"),
    (b"MbInstance", "MbInstance"),
    (b"MbSpaceInstance", "MbSpaceInstance"),
    (b"MbPlaneInstance", "MbPlaneInstance"),
    (b"MbPlacement3D", "MbPlacement3D"),
    (b"MbCollection", "MbCollection"),
];

const ATTRIBUTE_MARKERS: &[(&[u8], &str)] = &[
    (b"MbAttribute", "MbAttribute"),
    (b"MbColor", "MbColor"),
    (b"MbVisual", "MbVisual"),
    (b"MbNameAttribute", "MbNameAttribute"),
    (b"MbSimpleName", "MbSimpleName"),
    (b"MbProperty", "MbProperty"),
    (b"MbPmi", "MbPmi"),
    (b"MbAnnotation", "MbAnnotation"),
    (b"MbLayer", "MbLayer"),
    (b"MbMaterial", "MbMaterial"),
];

/// Scans the C3D model body linearly under `WorkBudget` and `DecodeContext` bounds.
pub(crate) fn scan_body(
    ctx: &DecodeContext<'_>,
    payload_view: View<'_>,
    body_offset: usize,
    encoding: StreamEncoding,
    endianness: Endianness,
    expects_zlib: bool,
    losses: &mut Vec<LossNote>,
) -> Result<BodyScanResult, CodecError> {
    let full = payload_view.window();
    let body_start = body_offset.min(full.len());
    let total_body_len = full.get(body_start..).map_or(0, <[u8]>::len);
    let scan_len = total_body_len.min(MAX_BODY_SCAN_BYTES);
    let scan_end = body_start
        .checked_add(scan_len)
        .ok_or_else(|| CodecError::Malformed("C3D body offset overflows".to_owned()))?;

    let budget_floor = scan_len
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("C3D work budget overflows".to_owned()))?;
    let work = WorkBudget::new(MAX_CONTAINER_WORK.max(budget_floor));

    let mut result = BodyScanResult {
        body_len: total_body_len,
        scan_capped: total_body_len > MAX_BODY_SCAN_BYTES,
        ..BodyScanResult::default()
    };

    if encoding == StreamEncoding::Ascii {
        if let Some(ascii_body) = full.get(body_start..scan_end) {
            scan_ascii_body(ascii_body, body_start, &work, &mut result);
        }
    } else {
        scan_binary_body(
            ctx,
            payload_view,
            body_start,
            scan_end,
            endianness,
            &work,
            &mut result,
        )?;
    }

    if result.unreadable_sections > 0 {
        losses.push(C3dLossCode::SectionUnreadable.note(format!(
            "{} C3D section record(s) were truncated or exceeded body bounds",
            result.unreadable_sections
        )));
    }
    if result.corrupt_zlib_candidates > 0 {
        losses.push(C3dLossCode::CompressedStreamCorrupt.note(format!(
            "{} embedded zlib candidate(s) in C3D body failed decompression",
            result.corrupt_zlib_candidates
        )));
    } else if expects_zlib
        && result.zlib_streams.is_empty()
        && !result.sections.iter().any(|s| s.compressed)
        && result.body_len > 0
    {
        losses.push(C3dLossCode::CompressedStreamCorrupt.note(
            "C3D header declares zlib compression but no valid RFC 1950 zlib stream was decoded in the body",
        ));
    }
    if result.scan_capped {
        losses.push(C3dLossCode::ScanCapped.note(
            "C3D body scan reached bounded byte, section, zlib stream, or work budget limit",
        ));
    }

    Ok(result)
}

fn scan_ascii_body(
    body: &[u8],
    base_offset: usize,
    work: &WorkBudget,
    result: &mut BodyScanResult,
) {
    let mut section_start: Option<(String, usize)> = None;
    let mut line_start = 0usize;

    while line_start < body.len() {
        if !work.charge() {
            result.scan_capped = true;
            break;
        }
        let Some(tail) = body.get(line_start..) else {
            break;
        };
        let rel_end = match tail.iter().position(|&b| b == b'\n') {
            Some(pos) => match line_start.checked_add(pos).and_then(|v| v.checked_add(1)) {
                Some(next) => next,
                None => {
                    result.scan_capped = true;
                    break;
                }
            },
            None => body.len(),
        };
        let Some(raw_line) = body.get(line_start..rel_end) else {
            break;
        };
        let trimmed_line = trim_line(raw_line);

        if let Some(sec_name) = parse_ascii_section_open(trimmed_line) {
            if let Some((prev_name, prev_start)) = section_start.take() {
                push_ascii_section(body, base_offset, prev_name, prev_start, line_start, result);
            }
            if result.sections.len() >= MAX_SECTIONS {
                result.scan_capped = true;
                break;
            }
            section_start = Some((sec_name, line_start));
        } else if is_ascii_section_close(trimmed_line) {
            if let Some((prev_name, prev_start)) = section_start.take() {
                push_ascii_section(body, base_offset, prev_name, prev_start, rel_end, result);
            }
        }

        line_start = rel_end;
    }

    if let Some((prev_name, prev_start)) = section_start.take() {
        push_ascii_section(body, base_offset, prev_name, prev_start, body.len(), result);
    }

    let mut flags = ObjectFamilyFlags::default();
    scan_object_markers(body, &mut flags, &mut result.discovered_classes);
    result.families.merge(flags);
    extract_ascii_metadata(body, &mut result.metadata);

    if result.sections.is_empty() && !body.is_empty() {
        let (role, label) = classify_family_role(flags, false);
        result.raw_segments.push(RawSegmentRecord {
            offset: base_offset,
            len: body.len(),
            role,
            label,
        });
    }
}

fn push_ascii_section(
    body: &[u8],
    base_offset: usize,
    name: String,
    start: usize,
    end: usize,
    result: &mut BodyScanResult,
) {
    let slice = body.get(start..end).unwrap_or(&[]);
    let mut flags = ObjectFamilyFlags::default();
    scan_object_markers(slice, &mut flags, &mut result.discovered_classes);
    result.families.merge(flags);
    let (role, label) = classify_family_role(flags, false);
    let Some(offset) = base_offset.checked_add(start) else {
        return;
    };
    result.sections.push(FramedSectionRecord {
        name,
        kind_code: None,
        offset,
        stored_len: slice.len(),
        expanded_len: None,
        compressed: false,
        role,
        label,
    });
}

fn scan_binary_body(
    ctx: &DecodeContext<'_>,
    payload_view: View<'_>,
    body_start: usize,
    scan_end: usize,
    endianness: Endianness,
    work: &WorkBudget,
    result: &mut BodyScanResult,
) -> Result<(), CodecError> {
    let full = payload_view.window();
    let mut cursor = body_start;
    let mut raw_start = body_start;

    while cursor < scan_end {
        if !work.charge() {
            result.scan_capped = true;
            break;
        }

        let Some(remaining) = full.get(cursor..scan_end) else {
            break;
        };

        // 1. Check for a structured `C3DS` framed binary section record.
        if remaining.len() >= SECTION_HEADER_LEN
            && remaining.get(0..4) == Some(SECTION_MAGIC.as_slice())
        {
            if result.sections.len() >= MAX_SECTIONS {
                result.scan_capped = true;
                break;
            }
            let (Some(kind_code), Some(sec_flags), Some(payload_len_u32)) = (
                endianness.read_u16_at(remaining, 4),
                endianness.read_u16_at(remaining, 6),
                endianness.read_u32_at(remaining, 8),
            ) else {
                break;
            };
            let payload_len = index_from_u32(payload_len_u32);
            let Some(payload_start) = cursor.checked_add(SECTION_HEADER_LEN) else {
                if let Some(next_count) = result.unreadable_sections.checked_add(1) {
                    result.unreadable_sections = next_count;
                }
                break;
            };
            let Some(section_end) = payload_start.checked_add(payload_len) else {
                if let Some(next_count) = result.unreadable_sections.checked_add(1) {
                    result.unreadable_sections = next_count;
                }
                break;
            };

            if section_end <= scan_end {
                if cursor > raw_start {
                    record_raw_segment(full, raw_start, cursor, result);
                }
                let is_zlib = (sec_flags & SECTION_FLAG_ZLIB) != 0;
                let mut sec_flags_obj = ObjectFamilyFlags::default();
                let mut expanded_len = None;

                if is_zlib {
                    if let Some(sec_view) = payload_view.child(payload_start, section_end) {
                        match ctx.run_part(|| {
                            inflate_zlib_member_probe(ctx, sec_view, ExpandSpec::Unknown)
                        })? {
                            Ok(ZlibMemberProbe::Ok { inflated, .. }) => {
                                expanded_len = Some(inflated.len());
                                let inspect =
                                    inflated.get(..MAX_ZLIB_INSPECT_BYTES).unwrap_or(&inflated);
                                scan_object_markers(
                                    inspect,
                                    &mut sec_flags_obj,
                                    &mut result.discovered_classes,
                                );
                                extract_ascii_metadata(inspect, &mut result.metadata);
                                extract_utf16le_metadata(inspect, &mut result.metadata);
                            }
                            Ok(ZlibMemberProbe::Invalid { .. }) => {
                                if let Some(next_count) =
                                    result.corrupt_zlib_candidates.checked_add(1)
                                {
                                    result.corrupt_zlib_candidates = next_count;
                                }
                            }
                            Err(err) => {
                                let part =
                                    Part::new("c3d", "section", sec_view, [ArenaClass::Model]);
                                result.given_up.push(ctx.give_up_part(
                                    part,
                                    Cause::Unreadable,
                                    err,
                                )?);
                                if let Some(next_count) =
                                    result.corrupt_zlib_candidates.checked_add(1)
                                {
                                    result.corrupt_zlib_candidates = next_count;
                                }
                            }
                        }
                    }
                } else if let Some(sec_bytes) = full.get(payload_start..section_end) {
                    scan_object_markers(
                        sec_bytes,
                        &mut sec_flags_obj,
                        &mut result.discovered_classes,
                    );
                    extract_ascii_metadata(sec_bytes, &mut result.metadata);
                    extract_utf16le_metadata(sec_bytes, &mut result.metadata);
                }

                result.families.merge(sec_flags_obj);
                let (role, label) = classify_section_role(kind_code, sec_flags_obj, is_zlib);
                let idx = result.sections.len();
                result.sections.push(FramedSectionRecord {
                    name: format!("section/{idx:03}-{label}"),
                    kind_code: Some(kind_code),
                    offset: cursor,
                    stored_len: payload_len,
                    expanded_len,
                    compressed: is_zlib,
                    role,
                    label,
                });

                if !work.charge_by(payload_len.min(4096)) {
                    result.scan_capped = true;
                    break;
                }
                cursor = section_end;
                raw_start = cursor;
                continue;
            }
            // Section length extends past end of scanned body: record unreadable
            // section and continue linearly as raw payload.
            if let Some(next_count) = result.unreadable_sections.checked_add(1) {
                result.unreadable_sections = next_count;
            }
            let Some(next) = cursor.checked_add(4) else {
                break;
            };
            cursor = next;
            continue;
        }

        // 2. Probe embedded RFC 1950 zlib streams linearly.
        if let (Some(&cmf), Some(&flg)) = (remaining.first(), remaining.get(1)) {
            if remaining.len() >= 6 && is_candidate_zlib_header(cmf, flg) {
                if result.zlib_streams.len() >= MAX_ZLIB_STREAMS {
                    result.scan_capped = true;
                    break;
                }
                if let Some(slice_view) = payload_view.child(cursor, scan_end) {
                    match ctx.run_part(|| {
                        inflate_zlib_member_probe(ctx, slice_view, ExpandSpec::Unknown)
                    })? {
                        Ok(ZlibMemberProbe::Ok { inflated, consumed }) if consumed >= 6 => {
                            if cursor > raw_start {
                                record_raw_segment(full, raw_start, cursor, result);
                            }
                            let inspect =
                                inflated.get(..MAX_ZLIB_INSPECT_BYTES).unwrap_or(&inflated);
                            let mut stream_flags = ObjectFamilyFlags::default();
                            scan_object_markers(
                                inspect,
                                &mut stream_flags,
                                &mut result.discovered_classes,
                            );
                            result.families.merge(stream_flags);
                            extract_ascii_metadata(inspect, &mut result.metadata);
                            extract_utf16le_metadata(inspect, &mut result.metadata);

                            let (role, label) = classify_family_role(stream_flags, true);
                            let header_hex = format!("{cmf:02x}{flg:02x}");
                            result.zlib_streams.push(ZlibStreamRecord {
                                offset: cursor,
                                compressed_len: consumed,
                                uncompressed_len: inflated.len(),
                                header_hex,
                                role,
                                label,
                            });

                            if !work.charge_by(consumed.min(4096)) {
                                result.scan_capped = true;
                                break;
                            }
                            let Some(next) = cursor.checked_add(consumed) else {
                                result.scan_capped = true;
                                break;
                            };
                            cursor = next;
                            raw_start = cursor;
                            continue;
                        }
                        Ok(ZlibMemberProbe::Ok { consumed, .. }) => {
                            let step = consumed.max(1);
                            if !work.charge_by(step) {
                                result.scan_capped = true;
                                break;
                            }
                            let Some(next) = cursor.checked_add(step) else {
                                result.scan_capped = true;
                                break;
                            };
                            cursor = next;
                            continue;
                        }
                        Ok(ZlibMemberProbe::Invalid { consumed }) => {
                            if consumed >= 16 {
                                if let Some(next_count) =
                                    result.corrupt_zlib_candidates.checked_add(1)
                                {
                                    result.corrupt_zlib_candidates = next_count;
                                }
                            }
                            let cost = consumed.clamp(1, 4096);
                            if !work.charge_by(cost) {
                                result.scan_capped = true;
                                break;
                            }
                            let Some(next) = cursor.checked_add(1) else {
                                result.scan_capped = true;
                                break;
                            };
                            cursor = next;
                            continue;
                        }
                        Err(err) => {
                            let part =
                                Part::new("c3d", "zlib-stream", slice_view, [ArenaClass::Model]);
                            result
                                .given_up
                                .push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                            if let Some(next_count) = result.corrupt_zlib_candidates.checked_add(1)
                            {
                                result.corrupt_zlib_candidates = next_count;
                            }
                            let Some(next) = cursor.checked_add(1) else {
                                result.scan_capped = true;
                                break;
                            };
                            cursor = next;
                            continue;
                        }
                    }
                }
            }
        }

        let Some(next) = cursor.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    if raw_start < scan_end {
        record_raw_segment(full, raw_start, scan_end, result);
    }

    Ok(())
}

fn record_raw_segment(full: &[u8], start: usize, end: usize, result: &mut BodyScanResult) {
    let Some(slice) = full.get(start..end) else {
        return;
    };
    if slice.is_empty() {
        return;
    }
    let mut flags = ObjectFamilyFlags::default();
    scan_object_markers(slice, &mut flags, &mut result.discovered_classes);
    result.families.merge(flags);
    extract_ascii_metadata(slice, &mut result.metadata);
    extract_utf16le_metadata(slice, &mut result.metadata);

    let (role, label) = classify_family_role(flags, false);
    result.raw_segments.push(RawSegmentRecord {
        offset: start,
        len: slice.len(),
        role,
        label,
    });
}

fn is_candidate_zlib_header(cmf: u8, flg: u8) -> bool {
    let method = cmf & 0x0F;
    let cinfo = cmf >> 4;
    let fdict = (flg & 0x20) != 0;
    if method != 8 || cinfo > 7 || fdict {
        return false;
    }
    let check = (u16::from(cmf) << 8) | u16::from(flg);
    check.is_multiple_of(31)
}

fn classify_section_role(
    kind_code: u16,
    flags: ObjectFamilyFlags,
    compressed: bool,
) -> (ContainerRole, &'static str) {
    if flags.0 != 0 {
        return classify_family_role(flags, compressed);
    }
    match kind_code {
        1 => (ContainerRole::Metadata, "metadata"),
        2 => (ContainerRole::Brep, "brep"),
        3 => (ContainerRole::PartPayload, "curves"),
        4 => (ContainerRole::ModelData, "assembly"),
        5 => (ContainerRole::Paramesh, "mesh"),
        6 => (ContainerRole::PartAttributes, "attributes"),
        _ => (ContainerRole::Section, "section"),
    }
}

fn classify_family_role(
    flags: ObjectFamilyFlags,
    compressed: bool,
) -> (ContainerRole, &'static str) {
    if flags.has_brep() {
        (ContainerRole::Brep, "brep")
    } else if flags.has_assembly() {
        (ContainerRole::ModelData, "assembly")
    } else if flags.has_mesh() {
        (ContainerRole::Paramesh, "mesh")
    } else if flags.has_curves() {
        (ContainerRole::PartPayload, "curves")
    } else if flags.has_attributes() {
        (ContainerRole::PartAttributes, "attributes")
    } else if flags.has_model() {
        (ContainerRole::Document, "model")
    } else if compressed {
        (ContainerRole::PartPayload, "compressed")
    } else {
        (ContainerRole::PartPayload, "payload")
    }
}

fn scan_object_markers(
    slice: &[u8],
    flags: &mut ObjectFamilyFlags,
    discovered: &mut BTreeSet<&'static str>,
) {
    scan_marker_table(
        slice,
        MODEL_MARKERS,
        ObjectFamilyFlags::MODEL,
        flags,
        discovered,
    );
    scan_marker_table(
        slice,
        BREP_MARKERS,
        ObjectFamilyFlags::BREP,
        flags,
        discovered,
    );
    scan_marker_table(
        slice,
        CURVE_MARKERS,
        ObjectFamilyFlags::CURVES,
        flags,
        discovered,
    );
    scan_marker_table(
        slice,
        MESH_MARKERS,
        ObjectFamilyFlags::MESH,
        flags,
        discovered,
    );
    scan_marker_table(
        slice,
        ASSEMBLY_MARKERS,
        ObjectFamilyFlags::ASSEMBLY,
        flags,
        discovered,
    );
    scan_marker_table(
        slice,
        ATTRIBUTE_MARKERS,
        ObjectFamilyFlags::ATTRIBUTES,
        flags,
        discovered,
    );
}

fn scan_marker_table(
    haystack: &[u8],
    table: &[(&[u8], &'static str)],
    bit: u8,
    flags: &mut ObjectFamilyFlags,
    discovered: &mut BTreeSet<&'static str>,
) {
    for &(needle, name) in table {
        if contains_token(haystack, needle) {
            flags.set(bit);
            if discovered.len() < MAX_DISCOVERED_CLASSES {
                discovered.insert(name);
            }
        }
    }
}

fn contains_token(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else {
        return false;
    };
    if haystack.len() < needle.len() {
        return false;
    }
    let mut pos = 0usize;
    while pos
        .checked_add(needle.len())
        .is_some_and(|end| end <= haystack.len())
    {
        let Some(tail) = haystack.get(pos..) else {
            return false;
        };
        let Some(rel) = tail.iter().position(|&b| b == first) else {
            return false;
        };
        let Some(idx) = pos.checked_add(rel) else {
            return false;
        };
        let Some(right_idx) = idx
            .checked_add(needle.len())
            .filter(|&end| end <= haystack.len())
        else {
            return false;
        };
        if haystack.get(idx..right_idx) == Some(needle) {
            let left_ok = idx
                .checked_sub(1)
                .and_then(|prev| haystack.get(prev))
                .is_none_or(|&b| !is_ident_byte(b));
            let right_ok = haystack.get(right_idx).is_none_or(|&b| !is_ident_byte(b));
            if left_ok && right_ok {
                return true;
            }
        }
        let Some(next) = idx.checked_add(1) else {
            return false;
        };
        pos = next;
    }
    false
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn trim_line(line: &[u8]) -> &[u8] {
    let mut start = 0usize;
    let mut end = line.len();
    while start < end && line.get(start).is_some_and(u8::is_ascii_whitespace) {
        let Some(next) = start.checked_add(1) else {
            break;
        };
        start = next;
    }
    while end > start {
        let Some(prev) = end.checked_sub(1) else {
            break;
        };
        if line.get(prev).is_some_and(u8::is_ascii_whitespace) {
            end = prev;
        } else {
            break;
        }
    }
    line.get(start..end).unwrap_or(&[])
}

fn parse_ascii_section_open(line: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(line).ok()?;
    let rest = text
        .strip_prefix("SECTION ")
        .or_else(|| text.strip_prefix("BEGIN_SECTION "))
        .or_else(|| text.strip_prefix("BEGIN "))?;
    let name = rest.split_ascii_whitespace().next()?.trim();
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    if name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        Some(name.to_owned())
    } else {
        None
    }
}

fn is_ascii_section_close(line: &[u8]) -> bool {
    line == b"END_SECTION"
        || line == b"END"
        || line.starts_with(b"END_SECTION ")
        || line.starts_with(b"END ")
}

fn extract_ascii_metadata(slice: &[u8], meta: &mut ModelMetadata) {
    let mut i = 0usize;
    while let Some(&byte) = slice.get(i) {
        if !is_printable_text_byte(byte) {
            let Some(next) = i.checked_add(1) else {
                break;
            };
            i = next;
            continue;
        }
        let start = i;
        while slice.get(i).is_some_and(|&b| is_printable_text_byte(b)) {
            let Some(next) = i.checked_add(1) else {
                break;
            };
            i = next;
        }
        if let Some(span) = slice.get(start..i) {
            if let Ok(text) = std::str::from_utf8(span) {
                for line in text.lines() {
                    parse_metadata_line(line, meta);
                }
            }
        }
    }
}

fn extract_utf16le_metadata(slice: &[u8], meta: &mut ModelMetadata) {
    let limit = slice.len().min(MAX_UTF16_SCAN_BYTES);
    let bytes = slice.get(..limit).unwrap_or(slice);
    let mut i = 0usize;
    let mut buf = String::new();
    while let Some(next_byte) = i.checked_add(1).filter(|&n| n < bytes.len()) {
        let Some(unit) = View::u16_le_at(bytes, i) else {
            break;
        };
        let boundary_ok = !buf.is_empty()
            || i.checked_sub(1)
                .and_then(|prev| bytes.get(prev))
                .is_none_or(|&b| !b.is_ascii_alphanumeric());
        if boundary_ok && (0x20..=0x7E).contains(&unit) {
            if buf.len() < MAX_METADATA_LINE_CHARS {
                if let Some(ch) = char::from_u32(u32::from(unit)) {
                    buf.push(ch);
                }
            }
            let Some(next) = i.checked_add(2) else {
                break;
            };
            i = next;
        } else {
            if buf.len() >= 5 {
                parse_metadata_line(&buf, meta);
            }
            buf.clear();
            i = next_byte;
        }
    }
    if buf.len() >= 5 {
        parse_metadata_line(&buf, meta);
    }
}

const fn is_printable_text_byte(b: u8) -> bool {
    matches!(b, 0x20..=0x7E | b'\t' | b'\n' | b'\r')
}

fn parse_metadata_line(raw: &str, meta: &mut ModelMetadata) {
    let trimmed = raw.trim();
    if trimmed.len() < 3 || trimmed.len() > MAX_METADATA_LINE_CHARS {
        return;
    }
    let sep = trimmed.find('=').or_else(|| trimmed.find(':'));
    let Some(idx) = sep else {
        return;
    };
    let (Some(raw_key), Some(raw_val)) = (
        trimmed.get(..idx),
        idx.checked_add(1).and_then(|start| trimmed.get(start..)),
    ) else {
        return;
    };
    let key = raw_key.trim();
    let val = sanitize_value(raw_val.trim());
    if key.is_empty() || val.is_empty() {
        return;
    }

    match key.to_ascii_lowercase().as_str() {
        "model" | "modelname" | "model_name" | "name" | "title" => {
            meta.model_name.get_or_insert(val);
        }
        "author" | "creator" => {
            meta.author.get_or_insert(val);
        }
        "application" | "generator" | "product" | "originating_system" => {
            meta.application.get_or_insert(val);
        }
        "units" | "unit" | "lengthunit" | "length_unit" => {
            meta.units.get_or_insert(val);
        }
        "schema" | "c3d_schema" => {
            meta.schema.get_or_insert(val);
        }
        "created" | "timestamp" | "date" => {
            meta.created.get_or_insert(val);
        }
        "comments" | "comment" | "description" => {
            meta.comments.get_or_insert(val);
        }
        "sourcefile" | "source_file" => {
            meta.source_file.get_or_insert(val);
        }
        _ => {}
    }
}

fn sanitize_value(raw: &str) -> String {
    let unquoted = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    let mut out = String::with_capacity(unquoted.len().min(MAX_METADATA_VALUE_CHARS));
    for ch in unquoted.chars() {
        if out.len() >= MAX_METADATA_VALUE_CHARS {
            break;
        }
        if !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}
