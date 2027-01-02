// SPDX-License-Identifier: Apache-2.0
//! ISO 32000-1 §7.4 PDF stream filter pipeline.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

use crate::lex::is_ws;
use crate::lzw::decode_lzw;
use crate::object::{PdfDict, PdfObj};
use crate::predictor::{apply_predictor, PredictorParams};
use cadmpeg_core::text::hex_value;

/// One filter stage resolved from `/Filter` and `/DecodeParms`.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterSpec {
    /// Canonical or raw filter name (without leading `/`).
    pub name: String,
    /// Optional `/DecodeParms` dictionary for this filter stage.
    pub params: Option<PdfDict>,
}

/// Resolves the ordered filter pipeline from a stream dictionary (assuming
/// caller has already resolved any indirect `/Filter` or `/DecodeParms` refs).
pub(crate) fn extract_filter_pipeline(dict: &PdfDict) -> Vec<FilterSpec> {
    let names: Vec<String> = match dict.get(b"Filter".as_slice()) {
        Some(PdfObj::Name(n)) => vec![String::from_utf8_lossy(n).into_owned()],
        Some(PdfObj::Array(items)) => items
            .iter()
            .filter_map(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect(),
        _ => Vec::new(),
    };
    if names.is_empty() {
        return Vec::new();
    }
    let parms: Vec<Option<PdfDict>> = match dict.get(b"DecodeParms".as_slice()) {
        Some(PdfObj::Dict(d)) => vec![Some(d.clone())],
        Some(PdfObj::Array(items)) => items.iter().map(|item| item.as_dict().cloned()).collect(),
        _ => Vec::new(),
    };
    names
        .into_iter()
        .enumerate()
        .map(|(i, name)| FilterSpec {
            name,
            params: parms.get(i).and_then(Clone::clone),
        })
        .collect()
}

/// Returns a short display label for a filter pipeline.
pub(crate) fn filter_pipeline_label(filters: &[FilterSpec]) -> String {
    if filters.is_empty() {
        "none".to_owned()
    } else {
        filters
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Errors produced by stream decoding.
#[derive(Debug)]
pub(crate) enum FilterError {
    Unsupported(String),
    Codec(CodecError),
}

impl From<CodecError> for FilterError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

/// Applies every filter in `filters` in sequence to `source`. Each stage is
/// expanded into the decode arena and charged to the decompression budget.
pub(crate) fn apply_filters<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    filters: &[FilterSpec],
) -> Result<View<'a>, FilterError> {
    let mut current = source;
    for spec in filters {
        let params = spec.params.as_ref();
        current = match spec.name.as_str() {
            "FlateDecode" | "Fl" => {
                let (inflated, _) = inflate_zlib_member(ctx, current, ExpandSpec::Unknown)?;
                apply_predictor(ctx, inflated, parse_predictor_params(params))?
            }
            "LZWDecode" | "LZW" => {
                let early_change = params
                    .and_then(|d| d.get(b"EarlyChange".as_slice()))
                    .and_then(PdfObj::as_int)
                    .is_none_or(|v| v != 0);
                let decoded = decode_lzw(ctx, current.window(), early_change)?;
                apply_predictor(ctx, decoded, parse_predictor_params(params))?
            }
            "ASCIIHexDecode" | "AHx" => decode_ascii_hex(ctx, current.window())?,
            "ASCII85Decode" | "A85" => decode_ascii_85(ctx, current.window())?,
            "RunLengthDecode" | "RL" => decode_run_length(ctx, current.window())?,
            // A `/Crypt` stage is applied by the security handler before the
            // filters run; only the identity filter may remain.
            "Crypt" => current,
            other => return Err(FilterError::Unsupported(other.to_owned())),
        };
    }
    Ok(current)
}

fn parse_predictor_params(params: Option<&PdfDict>) -> PredictorParams {
    let Some(dict) = params else {
        return PredictorParams::default();
    };
    let predictor = dict
        .get(b"Predictor".as_slice())
        .and_then(PdfObj::as_u32)
        .unwrap_or(1);
    let colors = dict
        .get(b"Colors".as_slice())
        .and_then(PdfObj::as_usize)
        .unwrap_or(1);
    let bits_per_component = dict
        .get(b"BitsPerComponent".as_slice())
        .and_then(PdfObj::as_usize)
        .unwrap_or(8);
    let columns = dict
        .get(b"Columns".as_slice())
        .and_then(PdfObj::as_usize)
        .unwrap_or(1);
    PredictorParams {
        predictor,
        colors,
        bits_per_component,
        columns,
    }
}

/// Decodes ISO 32000-1 §7.4.2 `ASCIIHexDecode`.
pub(crate) fn decode_ascii_hex<'a>(
    ctx: &DecodeContext<'a>,
    input: &[u8],
) -> Result<View<'a>, CodecError> {
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let mut chunk = Vec::new();
    chunk
        .try_reserve_exact(4_096)
        .map_err(|_| CodecError::Malformed("ASCIIHexDecode buffer allocation failed".into()))?;
    let mut high: Option<u8> = None;
    for &byte in input {
        if is_ws(byte) {
            continue;
        }
        if byte == b'>' {
            break;
        }
        let nibble = hex_value(byte)
            .ok_or_else(|| CodecError::Malformed("invalid hex digit in ASCIIHexDecode".into()))?;
        match high {
            None => high = Some(nibble),
            Some(hi) => {
                chunk.push((hi << 4) | nibble);
                high = None;
                if chunk.len() >= 4_096 {
                    writer.write(&chunk)?;
                    chunk.clear();
                }
            }
        }
    }
    if let Some(hi) = high {
        chunk.push(hi << 4);
    }
    if !chunk.is_empty() {
        writer.write(&chunk)?;
    }
    writer.finalize()
}

/// Decodes ISO 32000-1 §7.4.3 `ASCII85Decode`.
pub(crate) fn decode_ascii_85<'a>(
    ctx: &DecodeContext<'a>,
    input: &[u8],
) -> Result<View<'a>, CodecError> {
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let mut chunk = Vec::new();
    chunk
        .try_reserve_exact(4_096)
        .map_err(|_| CodecError::Malformed("ASCII85Decode buffer allocation failed".into()))?;
    let mut group = [0_u8; 5];
    let mut count: usize = 0;
    let mut pos: usize = 0;

    while let Some(&byte) = input.get(pos) {
        pos = pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("ASCII85Decode offset overflow".into()))?;
        if is_ws(byte) {
            continue;
        }
        if byte == b'~' {
            // Skip whitespace between `~` and `>` if any, then stop at `>`.
            while let Some(&next) = input.get(pos) {
                if !is_ws(next) {
                    if next == b'>' {
                        break;
                    }
                    return Err(CodecError::Malformed(
                        "unexpected character after `~` in ASCII85Decode".into(),
                    ));
                }
                pos = pos
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("ASCII85Decode offset overflow".into()))?;
            }
            break;
        }
        if byte == b'z' {
            if count != 0 {
                return Err(CodecError::Malformed(
                    "`z` inside partial tuple in ASCII85Decode".into(),
                ));
            }
            chunk.extend_from_slice(&[0, 0, 0, 0]);
        } else if (b'!'..=b'u').contains(&byte) {
            let slot = group.get_mut(count).ok_or_else(|| {
                CodecError::Malformed("ASCII85Decode tuple index out of bounds".into())
            })?;
            *slot = byte.abs_diff(b'!');
            count = count
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("ASCII85Decode group overflow".into()))?;
            if count == 5 {
                let value = decode_a85_tuple(group)?;
                chunk.extend_from_slice(&value.to_be_bytes());
                count = 0;
            }
        } else {
            return Err(CodecError::Malformed(
                "invalid byte in ASCII85Decode stream".into(),
            ));
        }
        if chunk.len() >= 4_096 {
            writer.write(&chunk)?;
            chunk.clear();
        }
    }

    if count == 1 {
        return Err(CodecError::Malformed(
            "truncated single-byte final tuple in ASCII85Decode".into(),
        ));
    }
    if count >= 2 {
        for slot in group.iter_mut().skip(count) {
            *slot = 84;
        }
        let value = decode_a85_tuple(group)?;
        let bytes = value.to_be_bytes();
        let emit = count
            .checked_sub(1)
            .ok_or_else(|| CodecError::Malformed("ASCII85Decode emit underflow".into()))?;
        let tail = bytes.get(..emit).ok_or_else(|| {
            CodecError::Malformed("ASCII85Decode emit slice out of bounds".into())
        })?;
        chunk.extend_from_slice(tail);
    }
    if !chunk.is_empty() {
        writer.write(&chunk)?;
    }
    writer.finalize()
}

fn decode_a85_tuple(digits: [u8; 5]) -> Result<u32, CodecError> {
    let mut acc: u64 = 0;
    for d in digits {
        acc = acc
            .checked_mul(85)
            .and_then(|v| v.checked_add(u64::from(d)))
            .ok_or_else(|| CodecError::Malformed("ASCII85Decode tuple overflow".into()))?;
    }
    u32::try_from(acc)
        .map_err(|_| CodecError::Malformed("ASCII85Decode tuple exceeds u32 range".into()))
}

/// Decodes ISO 32000-1 §7.4.5 `RunLengthDecode`.
pub(crate) fn decode_run_length<'a>(
    ctx: &DecodeContext<'a>,
    input: &[u8],
) -> Result<View<'a>, CodecError> {
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let mut chunk = Vec::new();
    chunk
        .try_reserve_exact(4_096)
        .map_err(|_| CodecError::Malformed("RunLengthDecode buffer allocation failed".into()))?;
    let mut pos: usize = 0;
    while let Some(&len_byte) = input.get(pos) {
        pos = pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("RunLengthDecode offset overflow".into()))?;
        if len_byte == 128 {
            break;
        }
        if len_byte < 128 {
            let take = usize::from(len_byte).checked_add(1).ok_or_else(|| {
                CodecError::Malformed("RunLengthDecode literal length overflow".into())
            })?;
            let end = pos
                .checked_add(take)
                .ok_or_else(|| CodecError::Malformed("RunLengthDecode offset overflow".into()))?;
            let slice = input.get(pos..end).ok_or_else(|| {
                CodecError::Malformed("truncated RunLengthDecode literal run".into())
            })?;
            chunk.extend_from_slice(slice);
            pos = end;
        } else {
            let repeat = 257_usize
                .checked_sub(usize::from(len_byte))
                .ok_or_else(|| {
                    CodecError::Malformed("RunLengthDecode repeat length underflow".into())
                })?;
            let &val = input.get(pos).ok_or_else(|| {
                CodecError::Malformed("truncated RunLengthDecode repeat run".into())
            })?;
            pos = pos
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("RunLengthDecode offset overflow".into()))?;
            for _ in 0..repeat {
                chunk.push(val);
            }
        }
        if chunk.len() >= 4_096 {
            writer.write(&chunk)?;
            chunk.clear();
        }
    }
    if !chunk.is_empty() {
        writer.write(&chunk)?;
    }
    writer.finalize()
}

/// Checks whether a byte slice begins with a plausible zlib header.
pub(crate) fn is_zlib_header(bytes: &[u8]) -> bool {
    let Some(&[cmf, flg]) = bytes.get(..2) else {
        return false;
    };
    (cmf & 0x0f) == 8
        && (cmf >> 4) <= 7
        && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{decode_ascii_85, decode_ascii_hex, decode_run_length};

    #[test]
    fn decodes_ascii_hex_with_odd_nibble_and_whitespace() {
        let data = b"48 65 6C 6C 6F 2>";
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(decode_ascii_hex(&ctx, data).unwrap().window(), b"Hello ");
        ctx.finish_session().unwrap();
    }

    #[test]
    fn decodes_ascii_85_with_zero_shortcut_and_partial_tail() {
        let data = b"9jqo^BlbD-BleB1DJ+*+F(f,q/0JhKF<GL>Cj@.4Gp$d7F!,L7@<6@)/0JDEF<G%<+EV:2F!,O<DJ+*.@<*K0@<6L(Df-\\0Ec5e;DffZ(EZee.Bl.9pF\"AGXBPCsi+DGm>@3BB/F*&OCAfu2/AKYi(DIb:@FD,*)+C]U=@3BN#EcYf8ATD3s@q?d$AftVqCh[NqF<G:8+EV:.+Cf>-FD5W8ARlolDIal(DId<j@<?3r@:F%a+D58'ATD4$Bl@l3De:,-DJs`8ARoFb/0JMK@qB4^F!,R<AKZ&-DfTqBG%G>uD.RTpAKYo'+CT/5+Cei#DII?(E,9)oF*2M7/c~>";
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::default()).unwrap();
        let out = decode_ascii_85(&ctx, data).unwrap().window();
        assert!(out.starts_with(b"Man is distinguished"));
        assert!(out.ends_with(b"carnal pleasure."));

        let zeros = b"z87cURD]j~>";
        assert_eq!(
            decode_ascii_85(&ctx, zeros).unwrap().window(),
            b"\0\0\0\0Hello "
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn decodes_run_length_literal_and_repeat_runs() {
        let data = [2_u8, b'a', b'b', b'c', 253, b'x', 128];
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&data, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(decode_run_length(&ctx, &data).unwrap().window(), b"abcxxxx");
        ctx.finish_session().unwrap();
    }
}
