// SPDX-License-Identifier: Apache-2.0
//! Bounded decode of standalone Siemens JT (`.jt`, ISO 14306) files into
//! [`cadmpeg_ir::document::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::{Admission, DialectLayers};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal, UnitBinary32};
use cadmpeg_ir::tessellation::{
    ChannelAddressing, Tessellation, TessellationChannel, TessellationMesh,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::Exactness;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{SourceFidelity, SourceObjectAssociation};
use cadmpeg_jt::container::{
    format_guid_hex, inflate_segment_payload, parse_file_header, parse_segment_header, parse_toc,
    ByteOrder, JtCompressionEnvelope, JtFileHeader, JtSegmentType, COMPRESSION_ENVELOPE_LEN,
    SEGMENT_HEADER_LEN,
};
use cadmpeg_jt::elements::{
    parse_base_node_body, parse_element_sequence, parse_element_sequence_lenient,
    parse_jt10_group_data, parse_jt10_instance_node_body, parse_jt8_base_node_body,
    parse_jt8_geometric_transform_body, parse_jt8_group_data, parse_jt8_instance_node_body,
    parse_jt8_late_loaded_property_atom_body, parse_jt8_material_body,
    parse_jt8_partition_node_body, parse_jt9_geometric_transform_body, parse_jt9_group_data,
    parse_jt9_instance_node_body, parse_jt9_late_loaded_property_atom_body,
    parse_jt9_material_body, parse_jt9_partition_node_body, parse_jt9_tri_strip_shape_node_body,
    parse_jt_string_property_atom_any_flags, parse_property_table, read_object_ids,
    JtMaterialVersion, JtTransformMatrix, ParsedJtElement, ParsedLateLoadedProperty,
    GEOMETRIC_TRANSFORM_TYPE, GROUP_NODE_TYPE, INSTANCE_NODE_TYPE, LATE_LOADED_PROPERTY_ATOM_TYPE,
    LOD_NODE_TYPE, MATERIAL_ATTRIBUTE_TYPE, META_DATA_NODE_TYPE, PARTITION_NODE_TYPE,
    PART_NODE_TYPE, RANGE_LOD_NODE_TYPE, SHAPE_IMPLEMENTATION_KEY, STRING_PROPERTY_ATOM_TYPE,
    TRI_STRIP_LOD_TYPE, TRI_STRIP_SHAPE_NODE_TYPE,
};
use cadmpeg_jt::mesh::decode_jt9_tri_strip_mesh;
use cadmpeg_jt::packets::{ArithmeticWorkBound, MAX_ARITHMETIC_WORK};

use crate::dialect::classify;
use crate::loss::JtLossCode;

// resource-cap: MAX_JT_SCENE_VISITS = 4
const MAX_JT_SCENE_VISITS: usize = 1 << 16;

const DEFAULT_MM_PER_UNIT: f64 = 1000.0;

#[derive(Clone, Copy)]
struct SegmentSlice {
    ordinal: u32,
    segment_id: [u8; 16],
    segment_type: u32,
    segment_offset: u64,
    payload_start: usize,
    payload_end: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LsgNodeKind {
    Group,
    Partition,
    Instance,
    Lod,
    TriStripShape,
}

#[derive(Clone)]
struct LsgNode {
    object_id: u32,
    flags: u32,
    attribute_ids: Vec<u32>,
    children: Vec<u32>,
    external_file: Option<String>,
    kind: LsgNodeKind,
}

#[derive(Clone, Copy)]
struct ParsedTransformAttr {
    state_flags: u8,
    matrix: JtTransformMatrix,
}

#[derive(Clone, Copy)]
struct ParsedMaterialAttr {
    state_flags: u8,
    field_inhibit_flags: u32,
    version: JtMaterialVersion,
    data_flags: u16,
    diffuse: [UnitBinary32; 4],
}

#[derive(Clone)]
struct WalkState {
    placement: Transform,
    final_transform: bool,
    diffuse: [Option<UnitBinary32>; 4],
    override_vertex_colors: Option<bool>,
    final_material: bool,
    node_path: Vec<u32>,
    instance_path: Vec<String>,
}

impl WalkState {
    fn root() -> Self {
        Self {
            placement: Transform::identity(),
            final_transform: false,
            diffuse: [None; 4],
            override_vertex_colors: None,
            final_material: false,
            node_path: Vec::new(),
            instance_path: Vec::new(),
        }
    }

    fn apply_material(&mut self, attr: &ParsedMaterialAttr) {
        const LEGACY_DIFFUSE: u32 = 1 << 1;
        const OVERRIDE_VERTEX_COLORS: u32 = 1 << 5;
        const DIFFUSE_RGB: u32 = 1 << 7;
        const DIFFUSE_ALPHA: u32 = 1 << 8;
        if attr.state_flags & 0x04 != 0 || self.final_material && attr.state_flags & 0x02 == 0 {
            return;
        }
        let rgb_inhibited = match attr.version {
            JtMaterialVersion::One => attr.field_inhibit_flags & LEGACY_DIFFUSE != 0,
            JtMaterialVersion::Two(_) => attr.field_inhibit_flags & DIFFUSE_RGB != 0,
        };
        let alpha_inhibited = match attr.version {
            JtMaterialVersion::One => attr.field_inhibit_flags & LEGACY_DIFFUSE != 0,
            JtMaterialVersion::Two(_) => attr.field_inhibit_flags & DIFFUSE_ALPHA != 0,
        };
        if !rgb_inhibited {
            for (target, component) in self.diffuse[..3].iter_mut().zip(attr.diffuse) {
                *target = Some(component);
            }
        }
        if !alpha_inhibited {
            self.diffuse[3] = Some(attr.diffuse[3]);
        }
        if attr.field_inhibit_flags & OVERRIDE_VERTEX_COLORS == 0 {
            self.override_vertex_colors = Some(attr.data_flags & 0x20 != 0);
        }
        self.final_material |= attr.state_flags & 0x01 != 0;
    }

    fn effective_color(&self) -> Option<Color> {
        Some(Color::from_unit_binary32([
            self.diffuse[0]?,
            self.diffuse[1]?,
            self.diffuse[2]?,
            self.diffuse[3]?,
        ]))
    }
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let bytes = root.window();
    let Some(header) = parse_file_header(bytes) else {
        return Err(CodecError::WrongFormat("not a Siemens JT file".to_owned()));
    };
    let dialect = classify(&header.version);
    if matches!(dialect.admission(), Admission::Refused) {
        return Err(CodecError::UnsupportedDialect {
            dialects: Box::new(DialectLayers::of(dialect)),
            message: format!(
                "JT major version {} is outside the supported JT 8, 9, and 10 range",
                header.version.major()
            ),
        });
    }
    let mut attributes = BTreeMap::new();
    attributes.insert(
        cadmpeg_core::nonblank_const!("jt_version"),
        format!("{}.{}", header.version.major(), header.version.minor()),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("byte_order"),
        header.byte_order.label().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("lsg_segment_id"),
        format_guid_hex(&header.lsg_segment_id),
    );

    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(dialect),
        attributes,
    ));
    let mut losses = Vec::new();
    let mut annotations = AnnotationBuilder::default();
    let mut given_up = Vec::new();

    let toc = match ctx.run_part(|| parse_toc(ctx, bytes, &header))? {
        Ok(Some(toc)) => Some(toc),
        Ok(None) => {
            given_up.push(ctx.give_up_part(
                toc_part(bytes, &header),
                Cause::Unreadable,
                CodecError::malformed(
                    "JT file header has a missing or out-of-bounds table of contents",
                ),
            )?);
            None
        }
        Err(error) => {
            given_up.push(ctx.give_up_part(toc_part(bytes, &header), Cause::Unreadable, error)?);
            None
        }
    };

    let mut segments = Vec::new();
    if let Some(toc) = toc {
        let mut seen_segments = BTreeSet::new();
        let mut duplicate_count = 0usize;
        for entry in &toc.entries {
            let dedup_key = (
                entry.segment_id,
                entry.segment_offset,
                entry.segment_byte_len,
            );
            if !seen_segments.insert(dedup_key) {
                duplicate_count = duplicate_count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("JT duplicate TOC entry count overflow")
                })?;
                continue;
            }
            let framed = ctx.run_part(|| {
                let seg_start = usize::try_from(entry.segment_offset).map_err(|_| {
                    CodecError::malformed("JT segment offset exceeds address space")
                })?;
                let seg_len = cadmpeg_core::decode::index_from_u32(entry.segment_byte_len);
                let seg_end = seg_start
                    .checked_add(seg_len)
                    .ok_or_else(|| CodecError::malformed("JT segment span overflows"))?;
                let seg_bytes = bytes
                    .get(seg_start..seg_end)
                    .ok_or_else(|| CodecError::malformed("JT segment extends past end of file"))?;
                let seg_hdr = parse_segment_header(seg_bytes, header.byte_order)
                    .ok_or_else(|| CodecError::malformed("JT segment header is truncated"))?;
                let payload_start = seg_start
                    .checked_add(SEGMENT_HEADER_LEN)
                    .ok_or_else(|| CodecError::malformed("JT segment payload offset overflows"))?;
                Ok((seg_hdr, payload_start, seg_end))
            })?;
            let (seg_hdr, payload_start, payload_end) = match framed {
                Ok(values) => values,
                Err(error) => {
                    given_up.push(ctx.give_up_part(
                        segment_entry_part(bytes, entry, &header),
                        Cause::Unreadable,
                        error,
                    )?);
                    continue;
                }
            };
            let toc_type = entry.segment_type(header.byte_order);
            if seg_hdr.segment_id != entry.segment_id
                || seg_hdr.segment_type != toc_type
                || seg_hdr.segment_byte_len != entry.segment_byte_len
            {
                losses.push(JtLossCode::ContainerSegmentHeaderMismatch.note(format!(
                    "TOC entry {} disagreed with the 24-byte header of segment {} at offset {}.",
                    entry.ordinal,
                    format_guid_hex(&entry.segment_id),
                    entry.segment_offset
                )));
                continue;
            }
            segments.push(SegmentSlice {
                ordinal: entry.ordinal,
                segment_id: seg_hdr.segment_id,
                segment_type: seg_hdr.segment_type,
                segment_offset: entry.segment_offset,
                payload_start,
                payload_end,
            });
        }
        if duplicate_count > 0 {
            losses.push(JtLossCode::ContainerDuplicateTocEntry.note(format!(
                "Skipped {duplicate_count} duplicate table-of-contents entries addressing already-indexed JT segments."
            )));
        }

        if !ctx.container_only() {
            let output = DocOutput {
                ir: &mut ir,
                annotations: &mut annotations,
                losses: &mut losses,
                given_up: &mut given_up,
            };
            decode_document(ctx, root, &header, &segments, output)?;
            ir.state_root_definition(ctx, definition_id(0)?, ExternalDocument::default())?;
        }
    } else if !ctx.container_only() {
        ir.state_root_definition(ctx, definition_id(0)?, ExternalDocument::default())?;
    }

    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations.build(), Sha256Digest::digest(bytes));
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let geometry_transferred = ir.has_transferred_geometry();
    Ok(Decoded {
        ir,
        body: {
            let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
            body.losses = losses;
            body
        },
        source_fidelity,
    })
}

fn toc_part<'a>(bytes: &'a [u8], header: &JtFileHeader) -> Part<'a> {
    let header_len = header.header_byte_len.min(bytes.len());
    match usize::try_from(header.toc_offset)
        .ok()
        .filter(|&start| start < bytes.len())
    {
        Some(toc_start) => Part::at(
            "jt",
            "toc",
            header.toc_offset,
            bytes.get(toc_start..).unwrap_or_default(),
            [ArenaClass::Model],
        )
        .named("toc"),
        None => Part::at(
            "jt",
            "toc",
            0,
            bytes.get(..header_len).unwrap_or_default(),
            [ArenaClass::Model],
        )
        .named("toc"),
    }
}

fn segment_entry_part<'a>(
    bytes: &'a [u8],
    entry: &cadmpeg_jt::container::JtTocEntry,
    header: &JtFileHeader,
) -> Part<'a> {
    let entry_len = if header.version.major() < 10 {
        28usize
    } else {
        32usize
    };
    let seg_span = usize::try_from(entry.segment_offset)
        .ok()
        .and_then(|start| {
            let end =
                start.checked_add(cadmpeg_core::decode::index_from_u32(entry.segment_byte_len))?;
            bytes
                .get(start..end)
                .map(|slice| (entry.segment_offset, slice))
        });
    let (offset, slice) = match seg_span {
        Some((off, s)) => (off, s),
        None => {
            let ent_start = usize::try_from(entry.entry_offset).ok();
            let ent_slice = ent_start
                .and_then(|s| s.checked_add(entry_len).and_then(|e| bytes.get(s..e)))
                .unwrap_or_default();
            let off = if ent_slice.is_empty() {
                0
            } else {
                ent_start.map_or(0, u64_from_index)
            };
            (off, ent_slice)
        }
    };
    Part::at("jt", "segment", offset, slice, [ArenaClass::Model]).named(format!(
        "segment/{:03}-{}",
        entry.ordinal,
        format_guid_hex(&entry.segment_id)
    ))
}

fn segment_part<'a>(bytes: &'a [u8], seg: &SegmentSlice) -> Part<'a> {
    let slice = bytes
        .get(seg.payload_start..seg.payload_end)
        .unwrap_or_default();
    let seg_type = JtSegmentType::from_raw(seg.segment_type);
    Part::at(
        "jt",
        "segment",
        seg.segment_offset
            .checked_add(u64_from_index(SEGMENT_HEADER_LEN))
            .unwrap_or(seg.segment_offset),
        slice,
        [ArenaClass::Model],
    )
    .named(format!(
        "segment/{:03}-{}-{}",
        seg.ordinal,
        seg_type.slug(),
        format_guid_hex(&seg.segment_id)
    ))
}

fn lsg_element_part<'a>(
    bytes: &'a [u8],
    seg: &SegmentSlice,
    base_offset: usize,
    element: &ParsedJtElement,
    kind: &'static str,
) -> Part<'a> {
    let slice = bytes.get(element.body.clone()).unwrap_or_default();
    let rel_offset = SEGMENT_HEADER_LEN
        .checked_add(base_offset)
        .and_then(|v| v.checked_add(element.offset))
        .unwrap_or(SEGMENT_HEADER_LEN);
    let offset = seg
        .segment_offset
        .checked_add(u64_from_index(rel_offset))
        .unwrap_or(seg.segment_offset);
    Part::at("jt", kind, offset, slice, [ArenaClass::Model]).named(format!(
        "segment/{:03}/element-{}",
        seg.ordinal, element.object_id
    ))
}

struct DocOutput<'a> {
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder,
    losses: &'a mut Vec<LossNote>,
    given_up: &'a mut Vec<GivenUpPart>,
}

fn decode_document(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    header: &JtFileHeader,
    segments: &[SegmentSlice],
    out: DocOutput<'_>,
) -> Result<(), CodecError> {
    let DocOutput {
        ir,
        annotations,
        losses,
        given_up,
    } = out;
    if header.byte_order == ByteOrder::Big {
        losses.push(JtLossCode::SourceBigEndianPartial.note(format!(
            "JT {}.{} file uses big-endian byte order; header and {} table-of-contents segments were framed, \
             but big-endian inner element bodies are not yet decoded.",
            header.version.major(),
            header.version.minor(),
            segments.len()
        )));
        return Ok(());
    }

    // Report non-LSG, non-shape segments truthfully.
    let mut xt_brep_count = 0usize;
    let mut unread_segments = BTreeMap::<&'static str, usize>::new();
    for seg in segments {
        let kind = JtSegmentType::from_raw(seg.segment_type);
        match kind {
            JtSegmentType::LogicalSceneGraph
            | JtSegmentType::Shape
            | JtSegmentType::ShapeLod(_) => {}
            JtSegmentType::XtBrep => {
                xt_brep_count = xt_brep_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("JT XT B-Rep segment count overflow"))?;
            }
            other => {
                let count = unread_segments.entry(other.slug()).or_insert(0);
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("JT unread segment count overflow"))?;
            }
        }
    }
    if xt_brep_count > 0 {
        losses.push(JtLossCode::ContainerXtBrepUndecoded.note(format!(
            "{xt_brep_count} XT B-Rep (type 17) segment(s) were not decoded into exact B-rep geometry."
        )));
    }
    for (slug, count) in unread_segments {
        losses.push(
            JtLossCode::ContainerSegmentUndecoded
                .note(format!("{count} JT `{slug}` segment(s) were not decoded.")),
        );
    }

    let lsg_segment = segments
        .iter()
        .find(|seg| seg.segment_id == header.lsg_segment_id && seg.segment_type == 1)
        .or_else(|| segments.iter().find(|seg| seg.segment_type == 1));
    let Some(lsg_segment) = lsg_segment else {
        losses.push(JtLossCode::SceneLsgMissing.note(
            "No readable type-1 logical scene-graph segment was present in the JT table of contents.",
        ));
        return Ok(());
    };

    let Some(lsg_bytes) =
        read_segment_payload(ctx, root, header.byte_order, lsg_segment, losses, given_up)?
    else {
        return Ok(());
    };
    let Some((lsg_elements, lsg_end)) = parse_element_sequence(&lsg_bytes) else {
        losses.push(JtLossCode::SceneLsgMalformed.note(
            "Logical scene-graph segment did not frame a valid end-terminated element sequence.",
        ));
        return Ok(());
    };

    // Parse property atoms and property table following the LSG end marker.
    let mut string_props = BTreeMap::<u32, String>::new();
    let mut late_loaded_props = BTreeMap::<u32, ParsedLateLoadedProperty>::new();
    let mut element_props = BTreeMap::<u32, Vec<(u32, u32)>>::new();
    let mut duplicates = Vec::<String>::new();
    let tail = lsg_bytes.get(lsg_end..).unwrap_or_default();
    if !tail.is_empty() {
        if let Some((prop_atoms, prop_table_offset)) = parse_element_sequence(tail) {
            for atom in &prop_atoms {
                let Some(body) = tail.get(atom.body.clone()) else {
                    continue;
                };
                let span = lsg_end
                    .checked_add(atom.body.start)
                    .zip(lsg_end.checked_add(atom.body.end))
                    .map_or_else(
                        || format!("tail bytes {}..{}", atom.body.start, atom.body.end),
                        |(s, e)| format!("decompressed LSG bytes {s}..{e}"),
                    );
                if atom.object_type_id == STRING_PROPERTY_ATOM_TYPE && atom.object_base_type == 5 {
                    match ctx.run_part(|| {
                        parse_jt_string_property_atom_any_flags(ctx, body, header.version.major())
                    })? {
                        Ok(Some(value)) => {
                            keep_first(
                                &mut string_props,
                                atom.object_id,
                                value,
                                format!("string property #{} at {span}", atom.object_id),
                                &mut duplicates,
                            );
                        }
                        Ok(None) => {}
                        Err(error) => {
                            given_up.push(ctx.give_up_part(
                                lsg_element_part(tail, lsg_segment, lsg_end, atom, "property-atom"),
                                Cause::Unreadable,
                                error,
                            )?);
                        }
                    }
                } else if atom.object_type_id == LATE_LOADED_PROPERTY_ATOM_TYPE
                    && atom.object_base_type == 8
                {
                    let parsed = if header.version.major() < 9 {
                        parse_jt8_late_loaded_property_atom_body(body)
                    } else {
                        parse_jt9_late_loaded_property_atom_body(body)
                    };
                    if let Some(prop) = parsed {
                        keep_first(
                            &mut late_loaded_props,
                            atom.object_id,
                            prop,
                            format!("late-loaded property #{} at {span}", atom.object_id),
                            &mut duplicates,
                        );
                    }
                }
            }
            let table_slice = tail.get(prop_table_offset..).unwrap_or_default();
            match ctx.run_part(|| parse_property_table(ctx, table_slice))? {
                Ok(Some(table)) => {
                    for entry in table.entries {
                        let id = entry.element_object_id;
                        keep_first(
                            &mut element_props,
                            id,
                            entry.pairs,
                            format!("property-table entry for element #{id}"),
                            &mut duplicates,
                        );
                    }
                }
                Ok(None) => {
                    losses.push(JtLossCode::SceneLsgMalformed.note(
                        "Logical scene-graph trailing property table did not parse cleanly.",
                    ));
                }
                Err(error) => {
                    let table_off = lsg_segment
                        .segment_offset
                        .checked_add(u64_from_index(
                            SEGMENT_HEADER_LEN
                                .checked_add(lsg_end)
                                .and_then(|v| v.checked_add(prop_table_offset))
                                .unwrap_or(SEGMENT_HEADER_LEN),
                        ))
                        .unwrap_or(lsg_segment.segment_offset);
                    given_up.push(
                        ctx.give_up_part(
                            Part::at(
                                "jt",
                                "property-table",
                                table_off,
                                table_slice,
                                [ArenaClass::Model],
                            )
                            .named(format!("segment/{:03}/property-table", lsg_segment.ordinal)),
                            Cause::Unreadable,
                            error,
                        )?,
                    );
                }
            }
        } else {
            losses.push(JtLossCode::SceneLsgMalformed.note(
                "Logical scene-graph property-atom sequence after the scene end marker was malformed.",
            ));
        }
    }

    let (mm_per_unit, unit_system) = detect_document_units(&string_props, &element_props, losses);
    if header.version.major() != 9 {
        losses.push(JtLossCode::SourceVersionPartial.note(format!(
            "JT {}.{} scene-graph structure is decoded, while JT 9 topological tri-strip mesh decoding applies to JT 9 shape LODs.",
            header.version.major(),
            header.version.minor()
        )));
    }

    let mut nodes = BTreeMap::<u32, LsgNode>::new();
    let mut transforms = BTreeMap::<u32, ParsedTransformAttr>::new();
    let mut materials = BTreeMap::<u32, ParsedMaterialAttr>::new();
    let mut undecoded_elements = 0usize;
    let mut invalid_transforms = 0usize;
    let mut invalid_materials = 0usize;

    for element in &lsg_elements {
        let Some(body) = lsg_bytes.get(element.body.clone()) else {
            undecoded_elements = undecoded_elements
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("JT undecoded element counter overflow"))?;
            continue;
        };
        let span = format!(
            "decompressed LSG bytes {}..{}",
            element.body.start, element.body.end
        );
        if element.object_base_type == 3 {
            if element.object_type_id == GEOMETRIC_TRANSFORM_TYPE {
                let parsed = if header.version.major() < 9 {
                    parse_jt8_geometric_transform_body(body)
                } else {
                    parse_jt9_geometric_transform_body(body)
                };
                if let Some((state_flags, _, _, matrix)) = parsed {
                    keep_first(
                        &mut transforms,
                        element.object_id,
                        ParsedTransformAttr {
                            state_flags,
                            matrix,
                        },
                        format!("transform #{} at {span}", element.object_id),
                        &mut duplicates,
                    );
                } else {
                    invalid_transforms = invalid_transforms.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("JT invalid transform counter overflow")
                    })?;
                }
            } else if element.object_type_id == MATERIAL_ATTRIBUTE_TYPE {
                let parsed = if header.version.major() < 9 {
                    parse_jt8_material_body(body)
                } else {
                    parse_jt9_material_body(body)
                };
                if let Some((state_flags, field_inhibit_flags, version, data_flags, colors, _)) =
                    parsed
                {
                    keep_first(
                        &mut materials,
                        element.object_id,
                        ParsedMaterialAttr {
                            state_flags,
                            field_inhibit_flags,
                            version,
                            data_flags,
                            diffuse: colors[1],
                        },
                        format!("material #{} at {span}", element.object_id),
                        &mut duplicates,
                    );
                } else {
                    invalid_materials = invalid_materials.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("JT invalid material counter overflow")
                    })?;
                }
            } else {
                undecoded_elements = undecoded_elements.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("JT undecoded element counter overflow")
                })?;
            }
            continue;
        }
        if element.object_base_type > 2 {
            undecoded_elements = undecoded_elements
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("JT undecoded element counter overflow"))?;
            continue;
        }
        match ctx.run_part(|| parse_lsg_node(ctx, element, body, header.version.major()))? {
            Ok(Some(node)) => {
                let id = node.object_id;
                keep_first(
                    &mut nodes,
                    id,
                    node,
                    format!("node #{id} at {span}"),
                    &mut duplicates,
                );
            }
            Ok(None) => {
                undecoded_elements = undecoded_elements.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("JT undecoded element counter overflow")
                })?;
            }
            Err(error) => {
                given_up.push(ctx.give_up_part(
                    lsg_element_part(&lsg_bytes, lsg_segment, 0, element, "lsg-element"),
                    Cause::Unreadable,
                    error,
                )?);
                undecoded_elements = undecoded_elements.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("JT undecoded element counter overflow")
                })?;
            }
        }
    }

    if invalid_transforms > 0 {
        losses.push(JtLossCode::SceneTransformInvalid.note(format!(
            "{invalid_transforms} JT geometric transform attribute(s) failed validation and were ignored."
        )));
    }
    if invalid_materials > 0 {
        losses.push(JtLossCode::SceneMaterialInvalid.note(format!(
            "{invalid_materials} JT material attribute(s) failed validation and were ignored."
        )));
    }
    if undecoded_elements > 0 {
        losses.push(JtLossCode::SceneElementUndecoded.note(format!(
            "{undecoded_elements} logical scene-graph element(s) were not projected."
        )));
    }

    // Build shape-node -> (segment_id, segment_type, payload_object_id) map via JT_LLPROP_SHAPEIMPL.
    let mut shape_bindings = BTreeMap::<u32, ParsedLateLoadedProperty>::new();
    for (&elem_id, pairs) in &element_props {
        for &(key_id, val_id) in pairs {
            if string_props.get(&key_id).map(String::as_str) == Some(SHAPE_IMPLEMENTATION_KEY) {
                if let Some(&prop) = late_loaded_props.get(&val_id) {
                    keep_first(
                        &mut shape_bindings,
                        elem_id,
                        prop,
                        format!("shape binding for element #{elem_id} (property #{val_id})"),
                        &mut duplicates,
                    );
                }
            }
        }
    }

    // Build node name lookup from property table (`JT_PROP_NAME` or `JT_PROP_SIMP_NAME`).
    let node_names = collect_node_names(&string_props, &element_props);

    // Locate root nodes (nodes with no incoming parent edge).
    let mut has_parent = BTreeSet::new();
    for node in nodes.values() {
        for &child in &node.children {
            has_parent.insert(child);
        }
    }
    let root_ids: Vec<u32> = nodes
        .keys()
        .copied()
        .filter(|id| !has_parent.contains(id))
        .collect();

    // Prepare root ProductDefinition.
    let root_def_id = definition_id(0)?;
    let mut root_def = ProductDefinition::root(root_def_id.clone(), ExternalDocument::default());
    root_def.units = unit_system;
    if let Some(&first_root) = root_ids.first() {
        if let Some(name) = node_names.get(&first_root) {
            root_def.source_name = Some(name.clone());
        } else if let Some(file_name) = nodes
            .get(&first_root)
            .and_then(|n| n.external_file.as_ref())
        {
            root_def.source_name = Some(file_name.clone());
        }
    }

    let mut segments_by_id = BTreeMap::<[u8; 16], &SegmentSlice>::new();
    for seg in segments {
        keep_first(
            &mut segments_by_id,
            seg.segment_id,
            seg,
            format!("segment {}", cadmpeg_core::text::lower_hex(&seg.segment_id)),
            &mut duplicates,
        );
    }

    if !duplicates.is_empty() {
        losses.push(JtLossCode::SceneLsgMalformed.note(format!(
            "Kept the first copy and omitted duplicate JT record(s): {}.",
            duplicates.join(", ")
        )));
    }

    let mut walk_ctx = SceneWalkContext {
        ctx,
        bytes: root.window(),
        header,
        nodes: &nodes,
        transforms: &transforms,
        materials: &materials,
        shape_bindings: &shape_bindings,
        node_names: &node_names,
        segments_by_id: &segments_by_id,
        mm_per_unit,
        visits: WorkBudget::new(MAX_JT_SCENE_VISITS),
        work_bound: ArithmeticWorkBound::default(),
        ir,
        annotations,
        given_up,
        root_def: &mut root_def,
        external_defs: BTreeMap::new(),
        next_def_ordinal: 1,
        next_occ_ordinal: 0,
        omitted_coarser_lods: 0,
        cycles_detected: 0,
        external_partitions: 0,
        undecoded_shapes: 0,
        emitted_tessellations: 0,
        missing_node_ids: BTreeSet::new(),
    };

    for root_id in root_ids {
        let mut visiting = BTreeSet::new();
        walk_ctx.walk(root_id, WalkState::root(), true, &mut visiting)?;
    }

    let omitted_coarser_lods = walk_ctx.omitted_coarser_lods;
    let cycles_detected = walk_ctx.cycles_detected;
    let walk_exhausted = walk_ctx.visits.exhausted();
    let external_partitions = walk_ctx.external_partitions;
    let undecoded_shapes = walk_ctx.undecoded_shapes;
    let arithmetic_bounded = walk_ctx.work_bound.reached();
    let emitted_tessellations = walk_ctx.emitted_tessellations;
    let missing_node_ids = walk_ctx.missing_node_ids;

    if root_def.occurrences.is_empty() {
        root_def.kind = Some(ProductDefinitionKind::Part);
    } else {
        root_def.kind = Some(ProductDefinitionKind::Assembly);
    }
    ctx.charge_entities(1, "JT root product definition")?;
    ir.model.product_definitions.insert(0, root_def);

    if omitted_coarser_lods > 0 {
        losses.push(JtLossCode::SceneCoarserLodOmitted.note(format!(
            "Selected the finest child of each LOD node and omitted {omitted_coarser_lods} coarser alternate LOD branch(es)."
        )));
    }
    if cycles_detected > 0 {
        losses.push(JtLossCode::SceneGraphCycle.note(format!(
            "Stopped {cycles_detected} cyclic edge(s) in the JT logical scene graph."
        )));
    }
    if walk_exhausted {
        losses.push(JtLossCode::SceneWalkBounded.note(format!(
            "Logical scene-graph traversal reached its visit bound of {MAX_JT_SCENE_VISITS}; remaining branches were skipped."
        )));
    }
    if external_partitions > 0 {
        losses.push(JtLossCode::SceneExternalPartitionUnresolved.note(format!(
            "{external_partitions} external JT partition reference(s) were recorded as Storage::External links without loading external files."
        )));
    }
    if arithmetic_bounded {
        losses.push(JtLossCode::GeometryArithmeticLaneBounded.note(format!(
            "An arithmetic-coded Int32CDP2 lane exceeded its work bound of {MAX_ARITHMETIC_WORK} lookups."
        )));
    }
    if undecoded_shapes > 0 {
        losses.push(JtLossCode::GeometryShapeLodUndecoded.note(format!(
            "{undecoded_shapes} shape-LOD reference(s) did not decode to a mesh."
        )));
    }
    if emitted_tessellations > 0 {
        losses.push(JtLossCode::GeometryTessellationOnly.note(format!(
            "Decoded {emitted_tessellations} tessellated mesh(es) without exact B-rep solids."
        )));
    }
    if !missing_node_ids.is_empty() {
        let missing = missing_node_ids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(JtLossCode::SceneLsgMalformed.note(format!(
            "Logical scene graph references missing child object id(s): {missing}."
        )));
    }

    Ok(())
}

struct SceneWalkContext<'a, 'ctx> {
    ctx: &'ctx DecodeContext<'ctx>,
    bytes: &'a [u8],
    header: &'a JtFileHeader,
    nodes: &'a BTreeMap<u32, LsgNode>,
    transforms: &'a BTreeMap<u32, ParsedTransformAttr>,
    materials: &'a BTreeMap<u32, ParsedMaterialAttr>,
    shape_bindings: &'a BTreeMap<u32, ParsedLateLoadedProperty>,
    node_names: &'a HashMap<u32, String>,
    segments_by_id: &'a BTreeMap<[u8; 16], &'a SegmentSlice>,
    mm_per_unit: f64,
    visits: WorkBudget,
    work_bound: ArithmeticWorkBound,
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder,
    given_up: &'a mut Vec<GivenUpPart>,
    root_def: &'a mut ProductDefinition,
    external_defs: BTreeMap<String, ProductDefinitionId>,
    next_def_ordinal: u32,
    next_occ_ordinal: u32,
    omitted_coarser_lods: usize,
    cycles_detected: usize,
    external_partitions: usize,
    undecoded_shapes: usize,
    emitted_tessellations: usize,
    missing_node_ids: BTreeSet<u32>,
}

impl SceneWalkContext<'_, '_> {
    fn walk(
        &mut self,
        object_id: u32,
        mut state: WalkState,
        is_root_level: bool,
        visiting: &mut BTreeSet<u32>,
    ) -> Result<(), CodecError> {
        let _depth = self.ctx.enter_nested("walk JT logical scene graph")?;
        if !self.visits.charge() {
            return Ok(());
        }
        let Some(node) = self.nodes.get(&object_id) else {
            self.missing_node_ids.insert(object_id);
            return Ok(());
        };
        if node.flags & 1 != 0 {
            return Ok(());
        }
        if !visiting.insert(object_id) {
            self.cycles_detected = self
                .cycles_detected
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("JT cycle counter overflow"))?;
            return Ok(());
        }

        for &attr_id in &node.attribute_ids {
            if let Some(transform) = self.transforms.get(&attr_id) {
                if transform.state_flags & 0x04 == 0
                    && (!state.final_transform || transform.state_flags & 0x02 != 0)
                {
                    if let Some(local) = transform.matrix.placement() {
                        if let Ok(composed) = state.placement.compose(local) {
                            state.placement = composed;
                            state.final_transform |= transform.state_flags & 0x01 != 0;
                        }
                    }
                }
            }
            if let Some(material) = self.materials.get(&attr_id) {
                state.apply_material(material);
            }
        }

        if node.kind == LsgNodeKind::Instance {
            state.instance_path.push(format!("jt:instance#{object_id}"));
        }
        state.node_path.push(object_id);

        // External partition node (childless non-root partition with filename).
        if !is_root_level && node.kind == LsgNodeKind::Partition && node.children.is_empty() {
            if let Some(file_name) = &node.external_file {
                self.emit_external_occurrence(object_id, file_name, &state)?;
                visiting.remove(&object_id);
                return Ok(());
            }
        }

        if node.kind == LsgNodeKind::TriStripShape {
            self.emit_tri_strip_shape(object_id, &state)?;
            visiting.remove(&object_id);
            return Ok(());
        }

        if node.kind == LsgNodeKind::Lod {
            if let Some(&finest) = node.children.first() {
                if let Some(omitted) = node.children.len().checked_sub(1) {
                    if omitted > 0 {
                        self.omitted_coarser_lods = self
                            .omitted_coarser_lods
                            .checked_add(omitted)
                            .ok_or_else(|| {
                                CodecError::malformed("JT omitted LOD counter overflow")
                            })?;
                    }
                }
                self.walk(finest, state, false, visiting)?;
            }
            visiting.remove(&object_id);
            return Ok(());
        }

        for &child in &node.children {
            self.walk(child, state.clone(), false, visiting)?;
        }

        visiting.remove(&object_id);
        Ok(())
    }

    fn emit_external_occurrence(
        &mut self,
        object_id: u32,
        file_name: &str,
        state: &WalkState,
    ) -> Result<(), CodecError> {
        let def_id = if let Some(existing) = self.external_defs.get(file_name) {
            existing.clone()
        } else {
            let ordinal = self.next_def_ordinal;
            self.next_def_ordinal = self
                .next_def_ordinal
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("JT product definition ordinal overflow"))?;
            let id = definition_id(ordinal)?;
            let mut def = ProductDefinition::new(
                id.clone(),
                Storage::External(ExternalDocument::path(file_name)),
            );
            def.kind = Some(ProductDefinitionKind::Part);
            def.source_name = Some(file_name.to_owned());
            self.ctx
                .charge_entities(1, "JT external product definition")?;
            self.ir.model.product_definitions.push(def);
            self.external_defs.insert(file_name.to_owned(), id.clone());
            self.external_partitions = self
                .external_partitions
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("JT external partition counter overflow"))?;
            id
        };

        let occ_ordinal = self.next_occ_ordinal;
        self.next_occ_ordinal = self
            .next_occ_ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("JT occurrence ordinal overflow"))?;
        let occ_id = occurrence_id(occ_ordinal)?;
        let placement = PositiveReal::new(self.mm_per_unit)
            .and_then(|scale| state.placement.scaled_translation(scale));
        let mut occurrence = Occurrence::new(occ_id.clone(), def_id, placement);
        if let Some(name) = self.node_names.get(&object_id) {
            occurrence.name = Some(name.clone());
        } else {
            occurrence.name = Some(file_name.to_owned());
        }
        self.ctx.charge_entities(1, "JT external occurrence")?;
        self.root_def.occurrences.push(occ_id);
        self.ir.model.occurrences.push(occurrence);
        Ok(())
    }

    fn note_undecoded_shape(&mut self) -> Result<(), CodecError> {
        self.undecoded_shapes = self
            .undecoded_shapes
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("JT undecoded shape counter overflow"))?;
        Ok(())
    }

    fn emit_tri_strip_shape(
        &mut self,
        shape_object_id: u32,
        state: &WalkState,
    ) -> Result<(), CodecError> {
        let Some(binding) = self.shape_bindings.get(&shape_object_id) else {
            return self.note_undecoded_shape();
        };
        let Some(seg) = self.segments_by_id.get(&binding.segment_id) else {
            return self.note_undecoded_shape();
        };
        if self.header.version.major() != 9 {
            return self.note_undecoded_shape();
        }
        let Some(payload) = self.bytes.get(seg.payload_start..seg.payload_end) else {
            return self.note_undecoded_shape();
        };
        let Some((elements, _)) = parse_element_sequence_lenient(payload, self.header.byte_order)
        else {
            return self.note_undecoded_shape();
        };
        let target = elements
            .iter()
            .find(|e| {
                e.object_type_id == TRI_STRIP_LOD_TYPE && e.object_id == binding.payload_object_id
            })
            .or_else(|| {
                elements
                    .iter()
                    .find(|e| e.object_type_id == TRI_STRIP_LOD_TYPE)
            });
        let Some(element) = target else {
            return self.note_undecoded_shape();
        };
        let Some(lod_body) = payload.get(element.body.clone()) else {
            return self.note_undecoded_shape();
        };
        let decoded_mesh = match self
            .ctx
            .run_part(|| decode_jt9_tri_strip_mesh(self.ctx, &self.work_bound, lod_body))?
        {
            Ok(Some(mesh)) => mesh,
            Ok(None) => return self.note_undecoded_shape(),
            Err(error) => {
                self.given_up.push(self.ctx.give_up_part(
                    lsg_element_part(payload, seg, 0, element, "shape-lod"),
                    Cause::Unreadable,
                    error,
                )?);
                return self.note_undecoded_shape();
            }
        };

        let mut rendered = Vec::new();
        for polygon in &decoded_mesh.polygons {
            if polygon.group < 0 {
                continue;
            }
            let Ok(corners): Result<&[(u32, Option<u32>); 3], _> =
                polygon.corners.as_slice().try_into()
            else {
                return self.note_undecoded_shape();
            };
            rendered.push((
                corners.map(|(vertex, _)| vertex),
                corners.map(|(_, attr)| attr),
            ));
        }
        if rendered.is_empty() {
            return self.note_undecoded_shape();
        }

        let Some(placement) = PositiveReal::new(self.mm_per_unit)
            .and_then(|scale| state.placement.scaled_translation(scale))
        else {
            return self.note_undecoded_shape();
        };
        let mm_per_unit = self.mm_per_unit;
        let convert_point = |index: u32| -> Option<FinitePoint3> {
            let [x, y, z] = *decoded_mesh.points_m.get(usize::try_from(index).ok()?)?;
            FinitePoint3::new(Point3::new(
                f64::from(x.get()) * mm_per_unit,
                f64::from(y.get()) * mm_per_unit,
                f64::from(z.get()) * mm_per_unit,
            ))
        };

        let has_vertex_attributes = decoded_mesh.normals.is_some()
            || decoded_mesh.colors.is_some()
            || !decoded_mesh.texture_channels.is_empty()
            || decoded_mesh.vertex_flags.is_some();

        let (vertices, triangles, normal_vectors, channels) = if has_vertex_attributes {
            let mut vertices = Vec::new();
            let mut triangles = Vec::new();
            let mut normal_vectors = decoded_mesh.normals.as_ref().map(|_| Vec::new());
            let mut color_data = Vec::new();
            let mut tex_counts = Vec::new();
            for ch in &decoded_mesh.texture_channels {
                let Some(first) = ch.values.first() else {
                    return self.note_undecoded_shape();
                };
                let count = first.len();
                if !(1..=4).contains(&count) || !ch.values.iter().all(|v| v.len() == count) {
                    return self.note_undecoded_shape();
                }
                tex_counts.push(count);
            }
            let mut tex_data: Vec<Vec<u8>> = tex_counts.iter().map(|_| Vec::new()).collect();
            let mut flag_data = Vec::new();

            for (tri, attrs) in rendered {
                let Ok(base) = u32::try_from(vertices.len()) else {
                    return self.note_undecoded_shape();
                };
                for (coord_idx, attr_opt) in tri.into_iter().zip(attrs) {
                    let Some(pt) = convert_point(coord_idx) else {
                        return self.note_undecoded_shape();
                    };
                    vertices.push(pt);
                    let Some(attr_idx) = attr_opt.and_then(|a| usize::try_from(a).ok()) else {
                        return self.note_undecoded_shape();
                    };
                    if let (Some(normals), Some(out)) =
                        (decoded_mesh.normals.as_ref(), normal_vectors.as_mut())
                    {
                        let Some(n) = normals.get(attr_idx) else {
                            return self.note_undecoded_shape();
                        };
                        let [nx, ny, nz] = n.map(FiniteReal::from);
                        out.push(FiniteVector3::from_components(nx, ny, nz));
                    }
                    if let Some(colors) = decoded_mesh.colors.as_ref() {
                        let Some(c) = colors.get(attr_idx) else {
                            return self.note_undecoded_shape();
                        };
                        for comp in c {
                            color_data.extend_from_slice(&comp.get().to_le_bytes());
                        }
                    }
                    for (ch, data) in decoded_mesh.texture_channels.iter().zip(&mut tex_data) {
                        let Some(vals) = ch.values.get(attr_idx) else {
                            return self.note_undecoded_shape();
                        };
                        for comp in vals {
                            data.extend_from_slice(&comp.get().to_le_bytes());
                        }
                    }
                    if let Some(vflags) = decoded_mesh.vertex_flags.as_ref() {
                        let Some(f) = vflags.get(attr_idx) else {
                            return self.note_undecoded_shape();
                        };
                        flag_data.extend_from_slice(&f.to_le_bytes());
                    }
                }
                let (Some(b1), Some(b2)) = (base.checked_add(1), base.checked_add(2)) else {
                    return self.note_undecoded_shape();
                };
                triangles.push([base, b1, b2]);
            }

            let mut channels = Vec::new();
            if decoded_mesh.colors.is_some() {
                if let Some(kind) = jt_channel_kind(&format!(
                    "color-binding-{}",
                    (decoded_mesh.vertex_bindings >> 4) & 0x3
                )) {
                    if let Ok(ch) = TessellationChannel::new(
                        ChannelAddressing::Vertex {},
                        16,
                        kind,
                        None,
                        color_data,
                    ) {
                        channels.push(ch);
                    }
                }
            }
            for (((ch, comp_count), data), ordinal) in decoded_mesh
                .texture_channels
                .iter()
                .zip(tex_counts)
                .zip(tex_data)
                .zip(0u32..)
            {
                if let (Some(item_size), Some(kind)) = (
                    comp_count
                        .checked_mul(4)
                        .and_then(|n| u32::try_from(n).ok()),
                    jt_channel_kind(&format!(
                        "texture-{ordinal}-channel-{}-binding-{}",
                        ch.channel, ch.binding_nibble
                    )),
                ) {
                    if let Ok(tc) = TessellationChannel::new(
                        ChannelAddressing::Vertex {},
                        item_size,
                        kind,
                        None,
                        data,
                    ) {
                        channels.push(tc);
                    }
                }
            }
            if decoded_mesh.vertex_flags.is_some() {
                if let Ok(tc) = TessellationChannel::new(
                    ChannelAddressing::Vertex {},
                    4,
                    cadmpeg_ir::codec_name!("jt:vertex-flags"),
                    None,
                    flag_data,
                ) {
                    channels.push(tc);
                }
            }
            (vertices, triangles, normal_vectors, channels)
        } else {
            let mut vertices = Vec::with_capacity(decoded_mesh.points_m.len());
            for idx in 0..decoded_mesh.points_m.len() {
                let Ok(idx_u32) = u32::try_from(idx) else {
                    return self.note_undecoded_shape();
                };
                let Some(pt) = convert_point(idx_u32) else {
                    return self.note_undecoded_shape();
                };
                vertices.push(pt);
            }
            let triangles = rendered.into_iter().map(|(tri, _)| tri).collect();
            (vertices, triangles, None, Vec::new())
        };

        let lane_bytes = tessellation_lane_bytes(
            vertices.len(),
            triangles.len(),
            normal_vectors.as_ref().map(Vec::len),
            channels.iter().map(|c| c.data().len()),
        )?;
        self.ctx
            .retain_bytes(lane_bytes, "retain JT tessellation")?;

        let node_path = state
            .node_path
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join("-");
        let tess_id = TessellationId::mint(format!(
            "jt:model:tessellation#{}-{}-path-{node_path}",
            seg.ordinal, element.object_id
        ))
        .map_err(|error| CodecError::malformed(format_args!("jt tessellation id: {error}")))?;

        let mesh = TessellationMesh::from_list_lanes(vertices, triangles, normal_vectors).map_err(
            |error| CodecError::malformed(format_args!("jt tessellation mesh: {error}")),
        )?;
        let tessellation = Tessellation::from_parts(tess_id.clone(), mesh, channels)
            .map_err(|error| CodecError::malformed(format_args!("jt tessellation: {error}")))?;
        let Some(tessellation) = tessellation.placed(placement).ok() else {
            return self.note_undecoded_shape();
        };
        let Some(object_id_str) = NonBlankString::new(format!("jt:shape-node#{shape_object_id}"))
        else {
            return self.note_undecoded_shape();
        };
        let tessellation = tessellation.with_source_object(Some(SourceObjectAssociation {
            instance_path: state.instance_path.clone(),
            ..SourceObjectAssociation::new(cadmpeg_ir::codec_id!("jt"), object_id_str)
        }));

        let annotation_stream = StreamHandle::new(cadmpeg_ir::stream_name!("jt:container"));
        let element_rel = SEGMENT_HEADER_LEN
            .checked_add(element.offset)
            .ok_or_else(|| CodecError::malformed("JT element annotation offset overflows"))?;
        let source_offset = seg
            .segment_offset
            .checked_add(u64_from_index(element_rel))
            .ok_or_else(|| CodecError::malformed("JT source annotation offset overflows"))?;
        self.annotations.note(
            &tess_id,
            &annotation_stream,
            source_offset,
            Some("JT_TESSELLATION"),
        );
        self.annotations.exactness(&tess_id, Exactness::Derived);

        if decoded_mesh.colors.is_none() || state.override_vertex_colors == Some(true) {
            if let Some(color) = state.effective_color() {
                attach_tessellation_color(
                    self.ctx,
                    self.ir,
                    self.annotations,
                    &annotation_stream,
                    &tess_id,
                    source_offset,
                    color,
                )?;
            }
        }

        self.ctx.charge_entities(1, "JT tessellation")?;
        self.ir.model.tessellations.push(tessellation);
        self.emitted_tessellations = self
            .emitted_tessellations
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("JT tessellation counter overflow"))?;
        Ok(())
    }
}

fn tessellation_lane_bytes(
    vertex_count: usize,
    triangle_count: usize,
    normal_count: Option<usize>,
    channel_lens: impl IntoIterator<Item = usize>,
) -> Result<u64, CodecError> {
    let point_bytes = u64_from_index(vertex_count)
        .checked_mul(u64_from_index(std::mem::size_of::<FinitePoint3>()))
        .ok_or_else(|| CodecError::malformed("JT vertex lane byte size overflow"))?;
    let tri_bytes = u64_from_index(triangle_count)
        .checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()))
        .ok_or_else(|| CodecError::malformed("JT triangle lane byte size overflow"))?;
    let normal_bytes = match normal_count {
        Some(count) => u64_from_index(count)
            .checked_mul(u64_from_index(std::mem::size_of::<FiniteVector3>()))
            .ok_or_else(|| CodecError::malformed("JT normal lane byte size overflow"))?,
        None => 0,
    };
    let channel_bytes = channel_lens.into_iter().try_fold(0_u64, |acc, len| {
        acc.checked_add(u64_from_index(len))
            .ok_or_else(|| CodecError::malformed("JT channel lane byte size overflow"))
    })?;
    point_bytes
        .checked_add(tri_bytes)
        .and_then(|n| n.checked_add(normal_bytes))
        .and_then(|n| n.checked_add(channel_bytes))
        .ok_or_else(|| CodecError::malformed("JT tessellation lane byte size overflow"))
}

fn attach_tessellation_color(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    stream: &StreamHandle,
    tess_id: &TessellationId,
    source_offset: u64,
    color: Color,
) -> Result<(), CodecError> {
    let key = tess_id
        .as_str()
        .split_once('#')
        .map(|(_, key)| key)
        .ok_or_else(|| CodecError::malformed("JT tessellation id lacks key"))?;
    let app_id = AppearanceId::mint(format!("jt:model:appearance#{key}"))
        .map_err(|error| CodecError::malformed(format_args!("jt appearance: {error}")))?;
    let binding_id = AppearanceBindingId::mint(format!("jt:model:appearance-binding#{key}"))
        .map_err(|error| CodecError::malformed(format_args!("jt appearance binding: {error}")))?;
    annotations.note(&app_id, stream, source_offset, Some("JT_MATERIAL"));
    annotations.note(&binding_id, stream, source_offset, Some("JT_MATERIAL"));
    ctx.charge_entities(2, "JT material appearance and binding")?;
    ir.model.appearances.push(Appearance {
        base_color: Some(color),
        ..Appearance::new(app_id.clone())
    });
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        binding_id,
        AppearanceTarget::Tessellation(tess_id.clone()),
        app_id,
    ));
    Ok(())
}

fn parse_lsg_node(
    ctx: &DecodeContext<'_>,
    element: &ParsedJtElement,
    body: &[u8],
    format_major: u16,
) -> Result<Option<LsgNode>, CodecError> {
    let (flags, attr_bytes, family) = if format_major < 9 {
        let Some((flags, attrs, family)) = parse_jt8_base_node_body(body) else {
            return Ok(None);
        };
        (flags, attrs, family)
    } else {
        let Some((_ver, flags, attrs, family)) = parse_base_node_body(body, format_major) else {
            return Ok(None);
        };
        (flags, attrs, family)
    };
    let attribute_ids = read_object_ids(attr_bytes);

    let kind = if element.object_type_id == PARTITION_NODE_TYPE {
        LsgNodeKind::Partition
    } else if element.object_type_id == INSTANCE_NODE_TYPE {
        LsgNodeKind::Instance
    } else if element.object_type_id == RANGE_LOD_NODE_TYPE
        || element.object_type_id == LOD_NODE_TYPE
    {
        LsgNodeKind::Lod
    } else if element.object_type_id == TRI_STRIP_SHAPE_NODE_TYPE {
        LsgNodeKind::TriStripShape
    } else {
        LsgNodeKind::Group
    };

    let mut children = Vec::new();
    let mut external_file = None;

    match kind {
        LsgNodeKind::Partition => {
            let parsed = match format_major {
                ..=8 => parse_jt8_partition_node_body(ctx, body)?,
                9 => parse_jt9_partition_node_body(ctx, body)?,
                _ => None,
            };
            if let Some(partition) = parsed {
                children = partition.child_object_ids;
                external_file = Some(partition.file_name);
            } else if let Some(child_ids) = parse_group_children(family, format_major) {
                children = child_ids;
            }
        }
        LsgNodeKind::Instance => {
            let child = match format_major {
                ..=8 => parse_jt8_instance_node_body(body),
                9 => parse_jt9_instance_node_body(body).map(|(_, id)| id),
                _ => parse_jt10_instance_node_body(body).map(|(_, id)| id),
            };
            if let Some(child_id) = child {
                children.push(child_id);
            }
        }
        LsgNodeKind::TriStripShape => {
            if format_major == 9 && parse_jt9_tri_strip_shape_node_body(body).is_none() {
                return Ok(None);
            }
        }
        LsgNodeKind::Lod => {
            if let Some(child_ids) = parse_group_children(family, format_major) {
                children = child_ids;
            }
        }
        LsgNodeKind::Group => {
            if element.object_base_type == 1
                || element.object_type_id == GROUP_NODE_TYPE
                || element.object_type_id == PART_NODE_TYPE
                || element.object_type_id == META_DATA_NODE_TYPE
            {
                if let Some(child_ids) = parse_group_children(family, format_major) {
                    children = child_ids;
                }
            }
        }
    }

    Ok(Some(LsgNode {
        object_id: element.object_id,
        flags,
        attribute_ids,
        children,
        external_file,
        kind,
    }))
}

fn parse_group_children(family: &[u8], format_major: u16) -> Option<Vec<u32>> {
    let child_bytes = match format_major {
        ..=8 => parse_jt8_group_data(family).map(|(c, _)| c)?,
        9 => parse_jt9_group_data(family).map(|(_, c, _)| c)?,
        _ => parse_jt10_group_data(family).map(|(_, c, _)| c)?,
    };
    Some(read_object_ids(child_bytes))
}

fn read_segment_payload(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    byte_order: ByteOrder,
    seg: &SegmentSlice,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(payload) = root.window().get(seg.payload_start..seg.payload_end) else {
        return Ok(None);
    };
    let seg_type = JtSegmentType::from_raw(seg.segment_type);
    if !seg_type.supports_envelope_compression() {
        return Ok(Some(payload.to_vec()));
    }
    match JtCompressionEnvelope::parse_payload(payload, byte_order) {
        Ok(Some(env)) => {
            let compressed_start = seg
                .payload_start
                .checked_add(COMPRESSION_ENVELOPE_LEN)
                .ok_or_else(|| CodecError::malformed("JT compressed payload offset overflow"))?;
            let Some(compressed_view) = root.child(compressed_start, seg.payload_end) else {
                return Ok(None);
            };
            match ctx.run_part(|| inflate_segment_payload(ctx, compressed_view, env.algorithm))? {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error @ CodecError::ResourceLimit(_)) => {
                    given_up.push(ctx.give_up_part(
                        segment_part(root.window(), seg),
                        Cause::Undecoded,
                        error,
                    )?);
                    Ok(None)
                }
                Err(error) => {
                    losses.push(JtLossCode::ContainerSegmentDecompressFailed.note(format!(
                        "Segment {} ({}) failed decompression: {error}.",
                        seg.ordinal,
                        seg_type.slug()
                    )));
                    given_up.push(ctx.give_up_part(
                        segment_part(root.window(), seg),
                        Cause::Unreadable,
                        error,
                    )?);
                    Ok(None)
                }
            }
        }
        Ok(None) => Ok(Some(payload.to_vec())),
        Err(reason) => {
            losses.push(
                JtLossCode::ContainerSegmentCompressionUnsupported.note(format!(
                    "Segment {} ({}) has an unsupported compression envelope: {reason}.",
                    seg.ordinal,
                    seg_type.slug()
                )),
            );
            Ok(None)
        }
    }
}

fn detect_document_units(
    string_props: &BTreeMap<u32, String>,
    element_props: &BTreeMap<u32, Vec<(u32, u32)>>,
    losses: &mut Vec<LossNote>,
) -> (f64, Option<UnitSystem>) {
    let unit_from_label = |label: &str| -> Option<(f64, UnitSymbol)> {
        let symbol = match label.trim().to_ascii_lowercase().as_str() {
            "millimeters" | "millimetres" | "mm" => UnitSymbol::Mm,
            "centimeters" | "centimetres" | "cm" => UnitSymbol::Cm,
            "meters" | "metres" | "m" => UnitSymbol::M,
            "inches" | "inch" | "in" => UnitSymbol::In,
            "feet" | "foot" | "ft" => UnitSymbol::Ft,
            "micrometers" | "micrometres" | "um" => UnitSymbol::Um,
            _ => return None,
        };
        Some((symbol.canonical().0, symbol))
    };
    for pairs in element_props.values() {
        for &(key_id, val_id) in pairs {
            if let Some(key) = string_props.get(&key_id) {
                let key_upper = key.trim().to_ascii_uppercase();
                if matches!(
                    key_upper.as_str(),
                    "JT_PROP_MEASUREMENT_UNITS" | "JT_PROP_UNITS" | "UNITS"
                ) {
                    if let Some((scale, length)) =
                        string_props.get(&val_id).and_then(|v| unit_from_label(v))
                    {
                        return (scale, Some(UnitSystem::new(length)));
                    }
                }
            }
        }
    }
    losses.push(JtLossCode::DocumentUnitsAssumed.note(
        "The JT file did not declare measurement units in its scene-graph property table; metres (1000 mm/m) were assumed.",
    ));
    (DEFAULT_MM_PER_UNIT, None)
}

fn collect_node_names(
    string_props: &BTreeMap<u32, String>,
    element_props: &BTreeMap<u32, Vec<(u32, u32)>>,
) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    for (&elem_id, pairs) in element_props {
        for &(key_id, val_id) in pairs {
            if let Some(key) = string_props.get(&key_id) {
                if matches!(key.as_str(), "JT_PROP_NAME" | "JT_PROP_SIMP_NAME") {
                    if let Some(val) = string_props.get(&val_id) {
                        if !val.trim().is_empty() {
                            names.entry(elem_id).or_insert_with(|| val.clone());
                        }
                    }
                }
            }
        }
    }
    names
}

fn jt_channel_kind(name: &str) -> Option<cadmpeg_ir::design::names::CodecName> {
    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("jt"), name)
}

fn keep_first<K: Ord, V>(
    map: &mut BTreeMap<K, V>,
    key: K,
    value: V,
    label: String,
    duplicates: &mut Vec<String>,
) {
    match map.entry(key) {
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(value);
        }
        std::collections::btree_map::Entry::Occupied(_) => duplicates.push(label),
    }
}

fn definition_id(ordinal: u32) -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(format!("jt:model:product#{ordinal}"))
        .map_err(|error| CodecError::malformed(format_args!("jt definition id: {error}")))
}

fn occurrence_id(ordinal: u32) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(format!("jt:model:occurrence#{ordinal}"))
        .map_err(|error| CodecError::malformed(format_args!("jt occurrence id: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tessellation_lane_bytes_uses_checked_u64_arithmetic() {
        let point_size = u64_from_index(std::mem::size_of::<FinitePoint3>());
        let tri_size = u64_from_index(std::mem::size_of::<[u32; 3]>());
        let normal_size = u64_from_index(std::mem::size_of::<FiniteVector3>());
        assert_eq!(
            tessellation_lane_bytes(2, 1, Some(2), [8]).ok(),
            Some(2 * point_size + tri_size + 2 * normal_size + 8)
        );
        if let Ok(big) = usize::try_from(u32::MAX) {
            assert_eq!(
                tessellation_lane_bytes(big, 0, None, []).ok(),
                Some(u64::from(u32::MAX) * point_size)
            );
        }
        #[cfg(target_pointer_width = "64")]
        assert!(matches!(
            tessellation_lane_bytes(usize::MAX, 0, None, []),
            Err(CodecError::Malformed(_))
        ));
    }
}
