// SPDX-License-Identifier: Apache-2.0
//! Typed Inventor kernel-carrier selection and envelope framing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{unique_index, DecodeContext, ScratchContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::unknown::part::Cause;

use cadmpeg_asm::brep::given_up::WithheldRecord;
use cadmpeg_asm::brep::{
    decode_with_header, inspect, AsmBrep, DecodeOptions, DecodePurpose, SubtypeSource,
};
use cadmpeg_asm::history::FramedSpan;
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily};
use cadmpeg_asm::nurbs::proc_curve::procedural_curve_resolving_refs;
use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_asm::sab::{self, PartitionEnd, Record, SolvedPartition, Token};

use crate::layout::kernel_carrier_footer_class_offsets as carrier_footer_class_offsets;
use crate::layout::kernel_carrier_header as carrier_header;
use crate::layout::kernel_carrier_header_class_offsets as class_offset_header;

pub(crate) const KERNEL_RECORD_TYPE_ID: [u8; 16] = [
    0x5c, 0x59, 0x45, 0xf6, 0xd5, 0x11, 0x33, 0x13, 0x10, 0x00, 0x60, 0xa6, 0xbb, 0xa6, 0x47, 0xb5,
];

#[derive(Debug)]
pub(crate) struct ActiveCarrier<'a> {
    pub(crate) segment_token: cadmpeg_ir::ids::IdentityKey,
    pub(crate) carrier_len: std::num::NonZeroU64,
    pub(crate) record_ordinal: u32,
    pub(crate) segment_version_major: u8,
    pub(crate) family: KernelFamily,
    pub(crate) header_state: u32,
    pub(crate) header_kind: u16,
    pub(crate) header_value: u32,
    pub(crate) schema: u32,
    pub(crate) carrier_offset: u64,
    pub(crate) bytes: View<'a>,
    pub(crate) header: Result<Box<BinaryHeader>, String>,
    pub(crate) selected_key: u32,
    pub(crate) enabled: Option<bool>,
    pub(crate) delta_state: i32,
    pub(crate) history_reference: u32,
}

impl ActiveCarrier<'_> {
    pub(crate) fn record_stream(&self) -> String {
        format!(
            "RSeStorage/B{}:record:{}",
            self.segment_token, self.record_ordinal
        )
    }

    pub(crate) fn stream_offset(&self, within: usize) -> Result<u64, CodecError> {
        self.carrier_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(within))
            .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier offset overflows"))
    }
}

#[derive(Debug)]
pub(crate) enum ActiveCarrierState<'a> {
    NotApplicable,
    Selected(ActiveCarrier<'a>),
    Unavailable(String),
    Unreadable {
        segment_token: cadmpeg_ir::ids::IdentityKey,
        record_ordinal: u32,
        payload_offset: u64,
        payload: View<'a>,
        detail: String,
    },
}

#[derive(Debug)]
pub(crate) struct CarrierFailure {
    pub(crate) cause: Cause,
    pub(crate) error: CodecError,
}

impl From<CarrierFailure> for CodecError {
    fn from(failure: CarrierFailure) -> Self {
        failure.error
    }
}

pub(crate) struct DecodedKernelCarrier {
    pub(crate) header: BinaryHeader,
    pub(crate) brep: AsmBrep,
    pub(crate) withheld: Vec<(u64, WithheldRecord)>,
    pub(crate) model_records: usize,
    pub(crate) active: Option<FramedSpan>,
    pub(crate) unread_tail: Option<String>,
}

fn parse_kernel_header(family: KernelFamily, bytes: &[u8]) -> Result<BinaryHeader, String> {
    BinaryHeader::parse(bytes)
        .filter(|header| header.family == family)
        .ok_or_else(|| format!("Inventor {} carrier has no parseable header", family.name()))
}

pub(crate) fn decode_kernel_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
) -> Result<DecodedKernelCarrier, CarrierFailure> {
    let unreadable = |error: CodecError| CarrierFailure {
        cause: Cause::Unreadable,
        error,
    };
    let solved = frame_kernel_records(ctx, carrier, header).map_err(unreadable)?;
    let mut brep = decode_with_header(
        ctx,
        &solved.records,
        carrier.bytes.window(),
        Some(&header.metadata),
        &carrier.record_stream(),
        cadmpeg_asm::asm_format!("inventor"),
        DecodePurpose::Model,
    )
    .map_err(|error| CarrierFailure {
        cause: Cause::Undecoded,
        error,
    })?;
    if carrier.segment_version_major == 13
        && carrier.schema == 30
        && header.metadata.save_format_major() == Some(214)
    {
        brep.split_disconnected_sheet_shells(cadmpeg_asm::asm_format!("inventor"));
    }
    let withheld = std::mem::take(&mut brep.withheld)
        .into_iter()
        .map(|record| Ok((carrier.stream_offset(record.offset)?, record)))
        .collect::<Result<Vec<_>, CodecError>>()
        .map_err(unreadable)?;
    let unread_tail = solved.unread_tail_loss();
    Ok(DecodedKernelCarrier {
        header: header.clone(),
        brep,
        withheld,
        model_records: solved
            .records
            .iter()
            .filter(|record| record.head() != "asmheader")
            .count(),
        active: (solved.end == PartitionEnd::History).then_some(FramedSpan {
            start: solved.start,
            limit: solved.limit,
            width: header.width,
            records: solved.records,
        }),
        unread_tail,
    })
}

pub(crate) fn inspect_kernel_carrier(
    scratch: &ScratchContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
) -> Result<AsmBrep, CodecError> {
    let solved = frame_kernel_records(scratch, carrier, header)?;
    inspect(
        scratch,
        &solved.records,
        DecodeOptions {
            header: Some(&header.metadata),
            source_bytes: None,
            subtypes: SubtypeSource::Auto,
            stream: &carrier.record_stream(),
            format: cadmpeg_asm::asm_format!("inventor"),
        },
    )
}

/// A spline curve of a kernel carrier that a record names by its entity key.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyedCurve {
    /// The part of the curve in the stored range, in the direction of the
    /// record sense and in millimetres.
    pub(crate) curve: NurbsCurve,
    pub(crate) fit_tolerance_mm: f64,
}

const INTCURVE_RECORD: &str = "intcurve-curve";
const ENTITY_KEY_TOKEN: usize = 1;
const INTCURVE_SENSE_TOKEN: usize = 3;
const EPS_KEYED_CURVE_RANGE: f64 = 1.0e-9;

/// The spline curves of `carrier` whose entity keys are in `keys`. A key that
/// no spline curve record or more than one holds has no entry.
pub(crate) fn keyed_curves(
    scratch: &ScratchContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
    keys: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, KeyedCurve>, CodecError> {
    let solved = frame_kernel_records(scratch, carrier, header)?;
    let table = SubtypeTable::from_records(&solved.records)
        .with_save_format_version(header.metadata.save_format_version);
    let named = unique_index(solved.records.iter().filter_map(|record| {
        let key = match record.tokens.get(ENTITY_KEY_TOKEN) {
            Some(Token::Long(key)) => u32::try_from(*key).ok()?,
            _ => return None,
        };
        (record.name == INTCURVE_RECORD && keys.contains(&key)).then_some((key, record))
    }));
    let mut curves = BTreeMap::new();
    for (key, record) in named {
        let Some(record) = record else { continue };
        if let Some(curve) = keyed_curve(scratch, record, &table)? {
            curves.insert(key, curve);
        }
    }
    Ok(curves)
}

fn keyed_curve(
    ctx: &DecodeContext<'_>,
    record: &Record,
    table: &SubtypeTable,
) -> Result<Option<KeyedCurve>, CodecError> {
    let reversed = match record.tokens.get(INTCURVE_SENSE_TOKEN) {
        Some(Token::True) => true,
        Some(Token::False) => false,
        _ => return Ok(None),
    };
    let [.., Token::SubtypeClose, Token::True, Token::Double(start), Token::True, Token::Double(end)] =
        &record.tokens[..]
    else {
        return Ok(None);
    };
    let Some(decoded) = procedural_curve_resolving_refs(ctx, &record.tokens, table).transpose()?
    else {
        return Ok(None);
    };
    let mut curve = decoded.curve;
    if reversed {
        curve.reverse_parameterization();
    }
    let slack = EPS_KEYED_CURVE_RANGE * (end - start).abs();
    Ok(curve
        .restricted([*start, *end], slack)
        .ok()
        .map(|curve| KeyedCurve {
            curve,
            fit_tolerance_mm: decoded.cache_fit_tolerance.unwrap_or(0.0),
        }))
}

fn frame_kernel_records(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
) -> Result<SolvedPartition, CodecError> {
    let bytes = carrier.bytes.window();
    let start = header.record_stream_start(bytes).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "Inventor {} carrier has no record stream",
            carrier.family.name()
        ))
    })?;
    sab::frame_solved(ctx, bytes, start, header)
        .and_then(|solved| Ok(solved.refuse_trailing(bytes, header.width)?))
        .map_err(|failure| {
            failure.into_codec_error(ctx, |error| {
                CodecError::malformed(format_args!(
                    "Inventor {} SAB framing failed: {error}",
                    carrier.family.token()
                ))
            })
        })
}

pub(crate) fn parse_carrier<'a>(
    payload: View<'a>,
    segment_token: &cadmpeg_ir::ids::IdentityKey,
    record_ordinal: u32,
    record_payload_offset: u64,
    segment_version_major: u8,
) -> Result<ActiveCarrier<'a>, CodecError> {
    parse_carrier_layout(
        payload,
        segment_token,
        record_ordinal,
        record_payload_offset,
        segment_version_major,
    )
}

fn parse_carrier_layout<'a>(
    payload: View<'a>,
    segment_token: &cadmpeg_ir::ids::IdentityKey,
    record_ordinal: u32,
    record_payload_offset: u64,
    segment_version_major: u8,
) -> Result<ActiveCarrier<'a>, CodecError> {
    let bytes = payload.window();
    // The segment major versions whose records store class-offset words store
    // the same words in the carrier head: the head is the plain head with one
    // word inserted before `header_value` and one before `schema`, so the
    // kernel bytes start at offset 22 and the footer states the kernel end.
    let u32_at = |offset: usize, field| {
        let at = payload
            .start()
            .checked_add(offset)
            .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier offset overflows"))?;
        crate::reader::u32(&mut crate::reader::at(payload, at, field)?, field)
    };
    let u16_at = |offset: usize, field| {
        let at = payload
            .start()
            .checked_add(offset)
            .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier offset overflows"))?;
        crate::reader::u16(&mut crate::reader::at(payload, at, field)?, field)
    };
    let class_offsets = crate::pmdc::class_offsets::stores_class_offsets(segment_version_major);
    let (state_offset, kind_offset, value_offset, schema_offset, layout) = if class_offsets {
        if u32_at(
            class_offset_header::FIRST_CLASS_OFFSET,
            "carrier first class offset",
        )? != 6
            || u32_at(
                class_offset_header::SECOND_CLASS_OFFSET,
                "carrier second class offset",
            )? != 14
        {
            return Err(CodecError::malformed(
                "Inventor kernel-carrier class offset is invalid",
            ));
        }
        (
            class_offset_header::HEADER_STATE,
            class_offset_header::HEADER_KIND,
            class_offset_header::HEADER_VALUE,
            class_offset_header::SCHEMA,
            CarrierLayout {
                header_len: class_offset_header::LEN,
                footer_len: carrier_footer_class_offsets::LEN,
                footer_states_kernel_end: true,
            },
        )
    } else {
        (
            carrier_header::HEADER_STATE,
            carrier_header::HEADER_KIND,
            carrier_header::HEADER_VALUE,
            carrier_header::SCHEMA,
            CarrierLayout::of(segment_version_major),
        )
    };
    let header_state = u32_at(state_offset, "carrier header state")?;
    let header_kind = u16_at(kind_offset, "carrier header kind")?;
    let header_value = u32_at(value_offset, "carrier header value")?;
    let schema = u32_at(schema_offset, "carrier schema")?;
    if class_offsets
        && !matches!(
            (segment_version_major, schema),
            (10, 17) | (11, 20) | (12, 24) | (13, 30)
        )
    {
        return Err(CodecError::malformed(
            "Inventor kernel-carrier schema is unsupported",
        ));
    }
    let needed = layout
        .header_len
        .checked_add(layout.footer_len)
        .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier layout length overflows"))?;
    if bytes.len() < needed {
        return Err(CodecError::truncated(
            payload.location_at(payload.end()),
            "kernel carrier",
        ));
    }
    let carrier_end = bytes
        .len()
        .checked_sub(layout.footer_len)
        .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier footer length overflows"))?;
    let kernel = &bytes[layout.header_len..carrier_end];
    let family = if kernel.starts_with(b"ASM BinaryFile") {
        KernelFamily::Asm
    } else if kernel.starts_with(b"ACIS BinaryFile") {
        KernelFamily::Acis
    } else {
        return Err(CodecError::Malformed(
            "typed Inventor kernel carrier has no ASM or ACIS signature at its payload start"
                .into(),
        ));
    };
    let carrier_start = payload
        .start()
        .checked_add(layout.header_len)
        .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier start overflows"))?;
    let carrier_limit = payload
        .start()
        .checked_add(carrier_end)
        .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier end overflows"))?;
    let carrier = payload
        .child(carrier_start, carrier_limit)
        .ok_or_else(|| CodecError::Malformed("Inventor kernel-carrier range is invalid".into()))?;
    let carrier_len = cadmpeg_core::decode::u64_from_index(carrier.window().len());
    let Some(carrier_len) = std::num::NonZeroU64::new(carrier_len) else {
        return Err(CodecError::Malformed(
            "Inventor kernel-carrier record holds no carrier bytes".into(),
        ));
    };
    let header = parse_kernel_header(family, carrier.window()).map(Box::new);
    let footer = if layout.footer_states_kernel_end {
        parse_class_offset_footer(payload, carrier_end)?
    } else {
        parse_flagged_footer(payload, carrier_end, segment_version_major)?
    };

    Ok(ActiveCarrier {
        segment_token: segment_token.clone(),
        carrier_len,
        record_ordinal,
        segment_version_major,
        family,
        header_state,
        header_kind,
        header_value,
        schema,
        carrier_offset: record_payload_offset
            .checked_add(cadmpeg_core::decode::u64_from_index(layout.header_len))
            .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier offset overflows"))?,
        bytes: carrier,
        header,
        selected_key: footer.selected_key,
        enabled: footer.enabled,
        delta_state: footer.delta_state,
        history_reference: footer.history_reference,
    })
}

pub(crate) const fn footer_stores_enabled(segment_version_major: u8) -> bool {
    !crate::pmdc::class_offsets::stores_class_offsets(segment_version_major)
}

struct CarrierLayout {
    header_len: usize,
    footer_len: usize,
    footer_states_kernel_end: bool,
}

impl CarrierLayout {
    /// The plain head's layout: the kernel bytes start at offset 14 and the
    /// flagged footer follows them.
    fn of(segment_version_major: u8) -> Self {
        Self {
            header_len: carrier_header::LEN,
            footer_len: match segment_version_major {
                0..=22 => 17,
                23..=u8::MAX => 18,
            },
            footer_states_kernel_end: false,
        }
    }
}

struct CarrierFooter {
    selected_key: u32,
    enabled: Option<bool>,
    delta_state: i32,
    history_reference: u32,
}

/// The footer with a Boolean byte and a `0xffffffff` terminator.
fn parse_flagged_footer(
    payload: View<'_>,
    carrier_end: usize,
    segment_version_major: u8,
) -> Result<CarrierFooter, CodecError> {
    let footer_start = payload
        .start()
        .checked_add(carrier_end)
        .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier footer offset overflows"))?;
    let mut view = crate::reader::at(payload, footer_start, "carrier footer")?;
    let selected_key = crate::reader::u32(&mut view, "carrier selected key")?;
    let enabled = match crate::reader::u8(&mut view, "carrier enabled flag")? {
        0 => false,
        1 => true,
        value => {
            return Err(CodecError::malformed(format_args!(
                "Inventor kernel-carrier enabled flag is {value}"
            )));
        }
    };
    let delta_state = crate::reader::i32(&mut view, "carrier delta state")?;
    if segment_version_major >= 23
        && crate::reader::u8(&mut view, "carrier versioned padding")? != 0
    {
        return Err(CodecError::Malformed(
            "Inventor kernel-carrier versioned padding is nonzero".into(),
        ));
    }
    let history_reference = crate::reader::u32(&mut view, "carrier history reference")?;
    let terminator = crate::reader::u32(&mut view, "carrier terminator")?;
    if terminator != u32::MAX || view.remaining() != 0 {
        return Err(CodecError::Malformed(
            "Inventor kernel-carrier footer is not exactly exhausted".into(),
        ));
    }
    Ok(CarrierFooter {
        selected_key,
        enabled: Some(enabled),
        delta_state,
        history_reference,
    })
}

fn parse_class_offset_footer(
    payload: View<'_>,
    carrier_end: usize,
) -> Result<CarrierFooter, CodecError> {
    let at_rel = |offset: usize, field| {
        let at = payload
            .start()
            .checked_add(offset)
            .ok_or_else(|| CodecError::malformed("Inventor kernel-carrier offset overflows"))?;
        crate::reader::at(payload, at, field)
    };
    let kernel_end_offset = carrier_end
        .checked_add(carrier_footer_class_offsets::KERNEL_END)
        .ok_or_else(|| CodecError::malformed("carrier kernel end offset overflows"))?;
    let kernel_end = crate::reader::u32(
        &mut at_rel(kernel_end_offset, "carrier kernel end")?,
        "carrier kernel end",
    )?;
    if usize::try_from(kernel_end).ok() != Some(carrier_end) {
        return Err(CodecError::malformed(format_args!(
            "Inventor kernel-carrier footer states kernel end {kernel_end}, expected {carrier_end}"
        )));
    }
    let selected_key_offset = carrier_end
        .checked_add(carrier_footer_class_offsets::SELECTED_KEY)
        .ok_or_else(|| CodecError::malformed("carrier selected key offset overflows"))?;
    let delta_state_offset = carrier_end
        .checked_add(carrier_footer_class_offsets::DELTA_STATE)
        .ok_or_else(|| CodecError::malformed("carrier delta state offset overflows"))?;
    let history_reference_offset = carrier_end
        .checked_add(carrier_footer_class_offsets::HISTORY_REFERENCE)
        .ok_or_else(|| CodecError::malformed("carrier history reference offset overflows"))?;
    Ok(CarrierFooter {
        selected_key: crate::reader::u32(
            &mut at_rel(selected_key_offset, "carrier selected key")?,
            "carrier selected key",
        )?,
        enabled: None,
        delta_state: crate::reader::i32(
            &mut at_rel(delta_state_offset, "carrier delta state")?,
            "carrier delta state",
        )?,
        history_reference: crate::reader::u32(
            &mut at_rel(history_reference_offset, "carrier history reference")?,
            "carrier history reference",
        )?,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_test_support::bytes::push_fields;

    use super::{
        decode_kernel_carrier, parse_carrier, ActiveCarrier, DecodedKernelCarrier, KernelFamily,
    };
    use crate::test_support::test_fixtures::acis_sphere_kernel_stream;
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;

    fn decode_test_carrier(
        ctx: &DecodeContext<'_>,
        carrier: &ActiveCarrier<'_>,
    ) -> Result<DecodedKernelCarrier, CodecError> {
        let header = carrier
            .header
            .as_ref()
            .map_err(|detail| CodecError::Malformed(detail.clone()))?;
        Ok(decode_kernel_carrier(ctx, carrier, header)?)
    }

    #[test]
    fn parse_carrier_reports_truncated_location_on_short_payload() {
        let full = carrier_fixture(b"ASM BinaryFile4 synthetic", 18);
        for len in [4, 14] {
            let slice = &full[..len];
            with_view(slice, |view| {
                let err = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 18)
                    .expect_err("truncated carrier");
                assert!(
                    matches!(err, CodecError::Truncated { .. }),
                    "len {len}: expected Truncated, got {err:?}"
                );
            });
        }
    }

    #[test]
    fn typed_carrier_envelope_selects_family_and_exact_footer() {
        let bytes = carrier_fixture(b"ASM BinaryFile4 synthetic", 18);
        with_view(&bytes, |view| {
            assert_eq!(
                u32::from_le_bytes(bytes[0..4].try_into().expect("planted header state")),
                1
            );
            assert_eq!(
                u16::from_le_bytes(bytes[4..6].try_into().expect("planted header kind")),
                2
            );
            assert_eq!(
                u32::from_le_bytes(bytes[6..10].try_into().expect("planted header value")),
                3
            );
            assert_eq!(
                u32::from_le_bytes(bytes[10..14].try_into().expect("planted schema")),
                4
            );
            let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 18)
                .expect("carrier parses");
            assert_eq!(carrier.header_state, 1);
            assert_eq!(carrier.header_kind, 2);
            assert_eq!(carrier.header_value, 3);
            assert_eq!(carrier.schema, 4);
            assert_eq!(carrier.family, KernelFamily::Asm);
            assert_eq!(carrier.bytes.window(), b"ASM BinaryFile4 synthetic");
            assert_eq!(carrier.record_ordinal, 7);
            assert_eq!(carrier.carrier_offset, 114);
            let overflow =
                parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, u64::MAX, 18)
                    .expect_err("the absolute carrier offset overflows");
            assert!(matches!(overflow, CodecError::Malformed(detail)
                if detail == "Inventor kernel-carrier offset overflows"));
        });
        let mut malformed = bytes;
        *malformed.last_mut().expect("footer byte") = 0;
        with_view(&malformed, |view| {
            assert!(parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 18).is_err());
        });
    }

    fn decode_carrier(
        kernel: &[u8],
        segment_version_major: u8,
    ) -> (KernelFamily, DecodedKernelCarrier) {
        let bytes = carrier_fixture(kernel, segment_version_major);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        let carrier = parse_carrier(
            view,
            &cadmpeg_ir::identity_key!("token"),
            7,
            100,
            segment_version_major,
        )
        .expect("carrier parses");
        let decoded = decode_test_carrier(&ctx, &carrier).expect("carrier decodes");
        (carrier.family, decoded)
    }

    #[test]
    fn an_acis_carrier_outside_the_verified_band_reads_the_same_records() {
        let decode = |save_format_version: u32| {
            let (family, decoded) =
                decode_carrier(&acis_sphere_kernel_stream(save_format_version), 17);
            assert_eq!(family, KernelFamily::Acis);
            decoded
        };

        let verified = decode(21_800);
        let unverified = decode(70_000);

        assert_eq!(unverified.header.width.bytes(), 4);
        assert_eq!(unverified.header.metadata.save_format_version, Some(70_000));
        assert_eq!(
            unverified.header.metadata.product_family.as_deref(),
            Some("Inventor")
        );
        assert_eq!(unverified.brep.bodies.len(), 1);
        assert_eq!(unverified.brep.faces.len(), 1);
        assert_eq!(
            unverified.brep.surfaces.len(),
            verified.brep.surfaces.len(),
            "the substituted grammar read the same carriers"
        );
        assert!(unverified.brep.unknowns.is_empty());
    }

    #[test]
    fn decode_kernel_carrier_reports_unread_tail_on_truncated_sab() {
        let mut kernel = acis_sphere_kernel_stream(21_800);
        kernel.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let (_, decoded) = decode_carrier(&kernel, 17);
        assert!(
            decoded
                .unread_tail
                .is_some_and(|msg| msg.contains("truncated")),
            "expected unread tail loss mentioning truncation"
        );
    }

    #[test]
    fn class_offset_carrier_reads_the_wide_header_and_the_kernel_end_footer() {
        let kernel = acis_sphere_kernel_stream(21_800);
        for (major, schema) in [(10, 17_u32), (11, 20), (12, 24), (13, 30)] {
            let bytes = class_offset_carrier_fixture(&kernel, schema, None);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic carrier fits policy");
            let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                .expect("class-offset carrier parses");
            assert_eq!(carrier.schema, schema);
            assert_eq!(carrier.header_value, 3);
            assert_eq!(carrier.family, KernelFamily::Acis);
            assert_eq!(carrier.bytes.window(), kernel.as_slice());
            assert_eq!(carrier.carrier_offset, 122);
            assert_eq!(carrier.selected_key, 0x8000_000b);
            assert_eq!(carrier.enabled, None);
            assert_eq!(carrier.delta_state, 22);
            assert_eq!(carrier.history_reference, 0x8000_000c);
            let decoded = decode_test_carrier(&ctx, &carrier).expect("ACIS carrier decodes");
            assert_eq!(decoded.brep.bodies.len(), 1);
            assert_eq!(decoded.brep.faces.len(), 1);
        }
    }

    #[test]
    fn class_offset_carriers_refuse_a_plain_head_a_broken_word_and_a_foreign_schema() {
        let kernel = acis_sphere_kernel_stream(21_800);
        for (major, schema) in [(10, 17_u32), (11, 20), (12, 24), (13, 30)] {
            let plain = carrier_fixture(&kernel, major);
            with_view(&plain, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            let mut broken_word = class_offset_carrier_fixture(&kernel, schema, None);
            broken_word[14..18].copy_from_slice(&15_u32.to_le_bytes());
            with_view(&broken_word, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            let foreign_schema = class_offset_carrier_fixture(&kernel, schema + 1, None);
            with_view(&foreign_schema, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            let wide_head = class_offset_carrier_fixture(&kernel, schema, None);
            with_view(&wide_head, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 16).is_err()
                );
            });
        }
    }

    #[test]
    fn a_carrier_whose_header_does_not_parse_is_still_refused() {
        let mut acis = b"ACIS BinaryFile".to_vec();
        acis.extend_from_slice(&70_000_u32.to_le_bytes());
        let bytes = carrier_fixture(&acis, 17);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 17)
            .expect("carrier parses");
        assert!(matches!(
            decode_test_carrier(&ctx, &carrier),
            Err(CodecError::Malformed(_))
        ));
    }

    fn carrier_fixture(carrier: &[u8], version: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:1 u16:2 u32:3 u32:4");
        bytes.extend_from_slice(carrier);
        bytes.extend_from_slice(&5_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        if version >= 23 {
            bytes.push(0);
        }
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes
    }

    fn class_offset_carrier_fixture(
        kernel: &[u8],
        schema: u32,
        kernel_end_error: Option<u32>,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:1 u16:2 u32:6 u32:3 u32:14");
        bytes.extend_from_slice(&schema.to_le_bytes());
        bytes.extend_from_slice(kernel);
        let kernel_end = u32::try_from(bytes.len()).expect("fixture length fits u32")
            + kernel_end_error.unwrap_or(0);
        bytes.extend_from_slice(&kernel_end.to_le_bytes());
        push_fields(&mut bytes, "u32:0x8000000b i32:22 u32:0x8000000c");
        bytes
    }

    fn with_view(bytes: &[u8], test: impl FnOnce(View<'_>)) {
        let arena = DecodeArena::new();
        let (_, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        test(view);
    }
}
