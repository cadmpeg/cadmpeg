// SPDX-License-Identifier: Apache-2.0
//! Bounded Autodesk FBX binary (v7.1–v7.4 32-bit and v7.5+ 64-bit) node-tree parser.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_container::compression::inflate_zlib_member_owned;
use cadmpeg_core::decode::{
    index_from_u32, index_from_u64, u64_from_index, ArenaClass, DecodeContext, ExpandSpec, View,
    WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::ast::{FbxDocument, FbxNode, FbxProperty};
use crate::detect::{FBX_BINARY_HEADER_LEN, FBX_BINARY_MAGIC};
use crate::dialect::FbxDialect;
use crate::loss::FbxLossCode;

/// First FBX binary version that uses 64-bit node offsets and counts.
const FBX_64BIT_VERSION: u32 = 7_500;

/// Fixed byte length of a 32-bit node record header (and null-record sentinel).
const HEADER_LEN_32: usize = 13;

/// Fixed byte length of a 64-bit node record header (and null-record sentinel).
const HEADER_LEN_64: usize = 25;

/// Maximum work units spent walking binary node records and array elements.
// resource-cap: MAX_BINARY_WORK = 4
const MAX_BINARY_WORK: usize = 4_000_000;

/// Maximum recursion depth for nested binary FBX nodes.
// resource-cap: MAX_BINARY_NODE_DEPTH = 2
const MAX_BINARY_NODE_DEPTH: usize = 64;

/// Maximum total binary FBX nodes admitted per document.
// resource-cap: MAX_BINARY_NODES = 2
const MAX_BINARY_NODES: usize = 250_000;

/// Maximum properties admitted on a single binary FBX node.
// resource-cap: MAX_BINARY_PROPERTIES_PER_NODE = 2
const MAX_BINARY_PROPERTIES_PER_NODE: usize = 4_096;

/// Maximum string property byte length retained in the AST.
// resource-cap: MAX_BINARY_STRING_BYTES = 2
const MAX_BINARY_STRING_BYTES: usize = 1024 * 1024;

/// Maximum elements admitted in a single binary FBX typed array property.
// resource-cap: MAX_BINARY_ARRAY_ELEMENTS = 2
const MAX_BINARY_ARRAY_ELEMENTS: usize = 2_000_000;

/// Maximum raw binary `R` payload bytes retained for one embedded FBX `Video.Content` node.
// resource-cap: MAX_BINARY_RAW_BYTES = 2
const MAX_BINARY_RAW_BYTES: usize = 16 * 1024 * 1024;

/// Maximum total raw binary `R` payload bytes retained across an FBX binary document.
// resource-cap: MAX_BINARY_TOTAL_RAW_BYTES = 2
const MAX_BINARY_TOTAL_RAW_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OffsetWidth {
    Bits32,
    Bits64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArrayMode {
    Parse,
    Skip,
}

struct BinaryParser<'a, 'ctx> {
    ctx: &'ctx DecodeContext<'a>,
    root: View<'a>,
    offset_width: OffsetWidth,
    array_mode: ArrayMode,
    budget: WorkBudget,
    node_count: usize,
    raw_bytes_retained: usize,
    losses: Vec<LossNote>,
    given_up: Vec<GivenUpPart>,
    capped: bool,
    noted_unknown_prop_type: bool,
    noted_unknown_prop_encoding: bool,
}

#[derive(Debug, Clone, Copy)]
struct NodeHeader {
    end_offset: u64,
    num_properties: u64,
    property_list_len: u64,
    name_len: usize,
}

impl NodeHeader {
    const fn is_null(self) -> bool {
        self.end_offset == 0
            && self.num_properties == 0
            && self.property_list_len == 0
            && self.name_len == 0
    }
}

/// Parses a binary FBX stream from `root`.
pub(crate) fn parse<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    skip_arrays: bool,
) -> Result<FbxDocument, CodecError> {
    let mut cursor = root;
    let magic = cursor
        .take(FBX_BINARY_MAGIC.len())
        .ok_or_else(|| CodecError::WrongFormat("truncated FBX binary header".to_owned()))?;
    if magic != FBX_BINARY_MAGIC {
        return Err(CodecError::WrongFormat(
            "missing Kaydara FBX Binary magic".to_owned(),
        ));
    }
    let version = cursor
        .u32_le()
        .ok_or_else(|| CodecError::WrongFormat("missing FBX binary version".to_owned()))?;
    let (offset_width, dialect) = if version >= FBX_64BIT_VERSION {
        (OffsetWidth::Bits64, FbxDialect::Binary7500)
    } else {
        (OffsetWidth::Bits32, FbxDialect::Binary7100)
    };
    let array_mode = if skip_arrays {
        ArrayMode::Skip
    } else {
        ArrayMode::Parse
    };

    let mut parser = BinaryParser {
        ctx,
        root,
        offset_width,
        array_mode,
        budget: WorkBudget::new(MAX_BINARY_WORK),
        node_count: 0,
        raw_bytes_retained: 0,
        losses: Vec::new(),
        given_up: Vec::new(),
        capped: false,
        noted_unknown_prop_type: false,
        noted_unknown_prop_encoding: false,
    };

    let nodes = parser.parse_node_list(FBX_BINARY_HEADER_LEN, root.end(), 0)?;
    Ok(FbxDocument {
        dialect,
        binary_version: Some(version),
        nodes,
        total_node_count: parser.node_count,
        losses: parser.losses,
        given_up: parser.given_up,
    })
}

impl<'a> BinaryParser<'a, '_> {
    const fn sentinel_len(&self) -> usize {
        match self.offset_width {
            OffsetWidth::Bits64 => HEADER_LEN_64,
            OffsetWidth::Bits32 => HEADER_LEN_32,
        }
    }

    fn note_capped(&mut self, detail: &str) {
        if !self.capped {
            self.capped = true;
            self.losses.push(FbxLossCode::ScanCapped.note(detail));
        }
    }

    fn charge_work(&mut self, units: usize) -> bool {
        if self.budget.charge_by(units) {
            true
        } else {
            self.note_capped("FBX binary parse exceeded work budget; remaining nodes skipped");
            false
        }
    }

    fn read_header(&self, cursor: &mut View<'a>) -> Option<NodeHeader> {
        let (end_offset, num_properties, property_list_len) = match self.offset_width {
            OffsetWidth::Bits64 => (cursor.u64_le()?, cursor.u64_le()?, cursor.u64_le()?),
            OffsetWidth::Bits32 => (
                u64::from(cursor.u32_le()?),
                u64::from(cursor.u32_le()?),
                u64::from(cursor.u32_le()?),
            ),
        };
        let name_len = usize::from(cursor.u8()?);
        Some(NodeHeader {
            end_offset,
            num_properties,
            property_list_len,
            name_len,
        })
    }

    fn parse_node_list(
        &mut self,
        start: usize,
        limit_end: usize,
        depth: usize,
    ) -> Result<Vec<FbxNode>, CodecError> {
        if depth >= MAX_BINARY_NODE_DEPTH {
            self.note_capped("FBX binary node nesting depth cap reached");
            return Ok(Vec::new());
        }
        let _depth_guard = self.ctx.enter_nested("fbx binary node list")?;

        let mut nodes = Vec::new();
        let mut pos = start;
        let sentinel = self.sentinel_len();

        while pos < limit_end {
            if !self.charge_work(1) {
                break;
            }
            if limit_end.checked_sub(pos).is_none_or(|rem| rem < sentinel) {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary node list ended before full sentinel record"),
                );
                break;
            }

            let Some(mut hdr_view) = self.root.child(pos, limit_end) else {
                break;
            };
            let Some(header) = self.read_header(&mut hdr_view) else {
                break;
            };
            if header.is_null() {
                break;
            }

            if self.node_count >= MAX_BINARY_NODES {
                self.note_capped("FBX binary node count cap reached");
                break;
            }

            let Some(end_offset) = index_from_u64(header.end_offset) else {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary node end_offset exceeds addressable range"),
                );
                break;
            };

            let Some(name_bytes) = hdr_view.take(header.name_len) else {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary node name truncated before end of parent record"),
                );
                break;
            };
            let props_start = hdr_view.position();
            let Some(prop_len) = index_from_u64(header.property_list_len) else {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary property_list_len exceeds addressable range"),
                );
                break;
            };
            let Some(props_end) = props_start.checked_add(prop_len) else {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary property_list_len overflowed offset"),
                );
                break;
            };

            if end_offset <= pos || end_offset > limit_end || props_end > end_offset {
                self.losses.push(
                    FbxLossCode::SyntaxNoncanonical
                        .note("FBX binary node record offsets are out of bounds or non-monotonic"),
                );
                break;
            }

            let Some(next_node_count) = self.node_count.checked_add(1) else {
                self.note_capped("FBX binary node count overflowed");
                break;
            };
            self.node_count = next_node_count;
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            let properties =
                self.parse_properties(props_start, props_end, header.num_properties, &name)?;

            let children = if props_end < end_offset {
                let Some(next_depth) = depth.checked_add(1) else {
                    self.note_capped("FBX binary node nesting depth overflowed");
                    break;
                };
                self.parse_node_list(props_end, end_offset, next_depth)?
            } else {
                Vec::new()
            };

            nodes.push(FbxNode {
                name,
                properties,
                children,
            });
            pos = end_offset;
        }

        Ok(nodes)
    }

    fn parse_properties(
        &mut self,
        start: usize,
        end: usize,
        declared_count: u64,
        node_name: &str,
    ) -> Result<Vec<FbxProperty>, CodecError> {
        let Some(mut view) = self.root.child(start, end) else {
            return Ok(Vec::new());
        };
        let limit = match index_from_u64(declared_count) {
            Some(count) if count <= MAX_BINARY_PROPERTIES_PER_NODE => count,
            _ => {
                self.note_capped("FBX binary node property count cap reached");
                MAX_BINARY_PROPERTIES_PER_NODE
            }
        };
        let mut props = Vec::new();

        for _ in 0..limit {
            if view.is_empty() {
                self.losses
                    .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                        "FBX binary node `{node_name}` truncated before declared property count"
                    )));
                break;
            }
            if !self.charge_work(1) {
                break;
            }
            let Some(type_code) = view.u8() else {
                break;
            };
            match type_code {
                b'Y' => {
                    let Some(v) = view.i16_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading i16 property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::I16(v));
                }
                b'C' => {
                    let Some(b) = view.u8() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading bool property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::Bool(b == b'T' || (b & 1) != 0));
                }
                b'I' => {
                    let Some(v) = view.i32_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading i32 property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::I32(v));
                }
                b'F' => {
                    let Some(v) = view.f32_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading f32 property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::F32(v));
                }
                b'D' => {
                    let Some(v) = view.f64_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading f64 property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::F64(v));
                }
                b'L' => {
                    let Some(v) = view.i64_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading i64 property"
                            )));
                        break;
                    };
                    props.push(FbxProperty::I64(v));
                }
                b'S' => {
                    let Some(len_u32) = view.u32_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading string length"
                            )));
                        break;
                    };
                    let len = index_from_u32(len_u32);
                    let Some(bytes) = view.take(len) else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                                "FBX binary node `{node_name}` truncated reading string payload"
                            )));
                        break;
                    };
                    if len > MAX_BINARY_STRING_BYTES {
                        self.note_capped("FBX binary string property exceeded size cap");
                        let clipped = bytes.get(..MAX_BINARY_STRING_BYTES).unwrap_or(bytes);
                        props.push(FbxProperty::String(
                            String::from_utf8_lossy(clipped).into_owned(),
                        ));
                    } else {
                        props.push(FbxProperty::String(
                            String::from_utf8_lossy(bytes).into_owned(),
                        ));
                    }
                }
                b'R' => {
                    let Some(len_u32) = view.u32_le() else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                            "FBX binary node `{node_name}` truncated reading raw property length"
                        )));
                        break;
                    };
                    let len = index_from_u32(len_u32);
                    let Some(bytes) = view.take(len) else {
                        self.losses
                            .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                            "FBX binary node `{node_name}` truncated reading raw property payload"
                        )));
                        break;
                    };
                    let next_total = self.raw_bytes_retained.checked_add(len);
                    let retain = self.array_mode == ArrayMode::Parse
                        && node_name == "Content"
                        && len <= MAX_BINARY_RAW_BYTES
                        && next_total.is_some_and(|total| total <= MAX_BINARY_TOTAL_RAW_BYTES)
                        && self.charge_work(len.max(1));
                    if retain {
                        if let Some(total) = next_total {
                            self.raw_bytes_retained = total;
                        }
                        props.push(FbxProperty::RawBytes(bytes.to_vec()));
                    } else {
                        props.push(FbxProperty::RawLen(len));
                    }
                }
                b'f' | b'd' | b'l' | b'i' | b'b' => {
                    if let Some(array_prop) =
                        self.parse_array_property(type_code, &mut view, node_name)?
                    {
                        props.push(array_prop);
                    }
                }
                other => {
                    if !self.noted_unknown_prop_type {
                        self.noted_unknown_prop_type = true;
                        self.losses.push(FbxLossCode::UnknownPropertyType.note(format!(
                            "FBX binary node `{node_name}` contains unrecognized property type byte 0x{other:02X}"
                        )));
                    }
                    break;
                }
            }
        }

        Ok(props)
    }

    fn parse_array_property(
        &mut self,
        type_code: u8,
        view: &mut View<'a>,
        node_name: &str,
    ) -> Result<Option<FbxProperty>, CodecError> {
        let Some(array_len_u32) = view.u32_le() else {
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                    "FBX binary array in `{node_name}` truncated reading element count"
                )));
            return Ok(None);
        };
        let Some(encoding) = view.u32_le() else {
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                    "FBX binary array in `{node_name}` truncated reading encoding"
                )));
            return Ok(None);
        };
        let Some(compressed_len_u32) = view.u32_le() else {
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                    "FBX binary array in `{node_name}` truncated reading payload length"
                )));
            return Ok(None);
        };

        let compressed_len = index_from_u32(compressed_len_u32);
        let Ok(payload_view) = view.req_take_child(compressed_len) else {
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                    "FBX binary array in `{node_name}` truncated before declared compressed length"
                )));
            return Ok(None);
        };

        if self.array_mode == ArrayMode::Skip {
            return Ok(None);
        }

        let array_len = index_from_u32(array_len_u32);
        if array_len > MAX_BINARY_ARRAY_ELEMENTS {
            self.note_capped("FBX binary array element count exceeded cap");
            return Ok(None);
        }
        if !self.charge_work(array_len.max(1)) {
            return Ok(None);
        }

        let elem_size: usize = match type_code {
            b'b' => 1,
            b'f' | b'i' => 4,
            b'd' | b'l' => 8,
            _ => return Ok(None),
        };
        let Some(expected_len) = array_len.checked_mul(elem_size) else {
            self.losses.push(FbxLossCode::GeometryInvalid.note(format!(
                "FBX binary array in `{node_name}` byte length overflowed"
            )));
            return Ok(None);
        };
        let expected_u64 = u64_from_index(expected_len);

        let decoded_bytes: Vec<u8>;
        let data_slice: &[u8] = match encoding {
            0 => {
                let Some(slice) = payload_view.window().get(..expected_len) else {
                    self.losses.push(FbxLossCode::SyntaxNoncanonical.note(format!(
                        "FBX uncompressed array in `{node_name}` shorter than declared element count"
                    )));
                    return Ok(None);
                };
                slice
            }
            1 => {
                if expected_u64 > self.ctx.per_expand_allowance() {
                    let msg =
                        "FBX zlib-compressed array exceeded per-expand decompression allowance";
                    let part = Part::new("fbx", "zlib-array", payload_view, [ArenaClass::Model])
                        .named(node_name);
                    self.given_up.push(self.ctx.give_up_part(
                        part,
                        Cause::Undecoded,
                        CodecError::NotImplemented(msg.to_owned()),
                    )?);
                    self.note_capped(msg);
                    return Ok(None);
                }
                match self.ctx.run_part(|| {
                    inflate_zlib_member_owned(
                        self.ctx,
                        payload_view,
                        ExpandSpec::Exact(expected_u64),
                    )
                })? {
                    Ok((buf, _consumed)) => {
                        decoded_bytes = buf;
                        if decoded_bytes.len() != expected_len {
                            let detail = format!(
                                "FBX zlib array in `{node_name}` inflated to {} bytes, expected {expected_len}",
                                decoded_bytes.len()
                            );
                            let part =
                                Part::new("fbx", "zlib-array", payload_view, [ArenaClass::Model])
                                    .named(node_name);
                            self.given_up.push(self.ctx.give_up_part(
                                part,
                                Cause::Unreadable,
                                CodecError::malformed(&detail),
                            )?);
                            self.losses
                                .push(FbxLossCode::ArrayDecompressionFailed.note(detail));
                            return Ok(None);
                        }
                        decoded_bytes.as_slice()
                    }
                    Err(err) => {
                        let is_resource = matches!(err, CodecError::ResourceLimit(_));
                        let detail =
                            format!("FBX zlib array in `{node_name}` failed decompression: {err}");
                        let part =
                            Part::new("fbx", "zlib-array", payload_view, [ArenaClass::Model])
                                .named(node_name);
                        self.given_up
                            .push(self.ctx.give_up_part(part, Cause::Unreadable, err)?);
                        if !is_resource {
                            self.losses
                                .push(FbxLossCode::ArrayDecompressionFailed.note(detail));
                        }
                        return Ok(None);
                    }
                }
            }
            other => {
                if !self.noted_unknown_prop_encoding {
                    self.noted_unknown_prop_encoding = true;
                    self.losses
                        .push(FbxLossCode::UnknownPropertyEncoding.note(format!(
                            "FBX binary array in `{node_name}` uses unsupported encoding {other}"
                        )));
                }
                return Ok(None);
            }
        };

        let mut reader = View::over_retained(data_slice);
        let Some(counted) = reader.counted(u64_from_index(array_len), elem_size) else {
            self.losses
                .push(FbxLossCode::SyntaxNoncanonical.note(format!(
                    "FBX binary array in `{node_name}` shorter than declared element count"
                )));
            return Ok(None);
        };
        let prop = match type_code {
            b'f' => {
                let mut out = self
                    .ctx
                    .alloc_filled_bounded(counted, 0.0_f32, "fbx f32 array")?;
                for slot in &mut out {
                    let Some(v) = reader.f32_le() else { break };
                    *slot = v;
                }
                FbxProperty::F32Array(out)
            }
            b'd' => {
                let mut out = self
                    .ctx
                    .alloc_filled_bounded(counted, 0.0_f64, "fbx f64 array")?;
                for slot in &mut out {
                    let Some(v) = reader.f64_le() else { break };
                    *slot = v;
                }
                FbxProperty::F64Array(out)
            }
            b'i' => {
                let mut out = self
                    .ctx
                    .alloc_filled_bounded(counted, 0_i32, "fbx i32 array")?;
                for slot in &mut out {
                    let Some(v) = reader.i32_le() else { break };
                    *slot = v;
                }
                FbxProperty::I32Array(out)
            }
            b'l' => {
                let mut out = self
                    .ctx
                    .alloc_filled_bounded(counted, 0_i64, "fbx i64 array")?;
                for slot in &mut out {
                    let Some(v) = reader.i64_le() else { break };
                    *slot = v;
                }
                FbxProperty::I64Array(out)
            }
            b'b' => {
                let mut out = self
                    .ctx
                    .alloc_filled_bounded(counted, false, "fbx bool array")?;
                for slot in &mut out {
                    let Some(b) = reader.u8() else { break };
                    *slot = b == b'T' || (b & 1) != 0;
                }
                FbxProperty::BoolArray(out)
            }
            _ => return Ok(None),
        };
        Ok(Some(prop))
    }
}
