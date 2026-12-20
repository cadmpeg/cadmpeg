// SPDX-License-Identifier: Apache-2.0
//! Typed Inventor kernel-carrier selection and envelope framing.

use cadmpeg_core::decode::{DecodeContext, ScratchContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;
use serde::{Deserialize, Serialize};

use cadmpeg_asm::brep::given_up::WithheldRecord;
use cadmpeg_asm::brep::{decode_with_header, inspect_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::history::FramedSpan;
use cadmpeg_asm::kernel_header::BinaryHeader;
use cadmpeg_asm::sab;
use cadmpeg_asm::{acis_header, asm_header};

use crate::layout::kernel_carrier_footer_class_offsets as carrier_footer_class_offsets;
use crate::layout::kernel_carrier_header as carrier_header;
use crate::layout::kernel_carrier_header_class_offsets as class_offset_header;
use crate::records::RseRecordFrame;
use crate::rse::{
    DocumentKind, RecordFrameState, SegmentBulkState, SegmentDescriptor, SegmentKind,
};

pub(crate) const KERNEL_RECORD_TYPE_ID: [u8; 16] = [
    0x5c, 0x59, 0x45, 0xf6, 0xd5, 0x11, 0x33, 0x13, 0x10, 0x00, 0x60, 0xa6, 0xbb, 0xa6, 0x47, 0xb5,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KernelFamily {
    Asm,
    Acis,
}

impl KernelFamily {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Asm => "asm",
            Self::Acis => "acis",
        }
    }
}

#[derive(Debug)]
pub(crate) struct ActiveCarrier<'a> {
    pub(crate) segment_token: cadmpeg_ir::ids::IdentityKey,
    /// Length of the carrier window, which is never empty.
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
    /// The footer's Boolean byte; the class-offset head's footer stores none.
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

    /// The offset in the expanded bulk stream of the carrier byte at
    /// `within`.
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
    /// The one typed kernel-carrier record, whose envelope does not parse:
    /// the record `record_ordinal` of the segment `segment_token`, whose
    /// `payload` starts at `payload_offset` in the expanded bulk stream.
    Unreadable {
        segment_token: cadmpeg_ir::ids::IdentityKey,
        record_ordinal: u32,
        payload_offset: u64,
        payload: View<'a>,
        detail: String,
    },
}

/// Why a kernel carrier does not decode: the cause of its give-up, and the
/// error. A carrier whose record stream does not frame breaks the kernel
/// format; a framed stream that the ACIS decode does not read is a form the
/// decoder does not decode.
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
    /// Each record the decode withheld, with its offset in the expanded bulk
    /// stream.
    pub(crate) withheld: Vec<(u64, WithheldRecord)>,
    /// Framed records other than the `asmheader` record.
    pub(crate) model_records: usize,
    /// The framed active records, when the solved-record limit bounded them.
    pub(crate) active: Option<FramedSpan>,
}

fn parse_kernel_header(family: KernelFamily, bytes: &[u8]) -> Result<BinaryHeader, String> {
    let (parsed, absent) = match family {
        KernelFamily::Asm => (
            asm_header::parse(bytes),
            "Inventor ASM carrier has no parseable header",
        ),
        KernelFamily::Acis => (
            acis_header::parse(bytes),
            "Inventor ACIS carrier has no parseable header",
        ),
    };
    parsed.ok_or_else(|| absent.to_owned())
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
    let framed = frame_kernel_records(ctx, carrier, header).map_err(unreadable)?;
    let records = framed.records();
    let mut brep = decode_with_header(
        ctx,
        records,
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
    Ok(DecodedKernelCarrier {
        header: header.clone(),
        brep,
        withheld,
        model_records: records
            .iter()
            .filter(|record| record.head() != "asmheader")
            .count(),
        active: match framed {
            KernelFrames::Solved(span) => Some(span),
            KernelFrames::Whole(_) => None,
        },
    })
}

/// The graph of a carrier that the caller reads and drops.
pub(crate) fn inspect_kernel_carrier(
    scratch: &ScratchContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
) -> Result<AsmBrep, CodecError> {
    let framed = frame_kernel_records(scratch, carrier, header)?;
    inspect_with_header(
        scratch,
        framed.records(),
        Some(&header.metadata),
        &carrier.record_stream(),
        cadmpeg_asm::asm_format!("inventor"),
    )
}

/// The framed records of a carrier.
enum KernelFrames {
    /// The records up to the solved-record limit.
    Solved(FramedSpan),
    /// The records of the whole stream.
    Whole(Vec<sab::Record>),
}

impl KernelFrames {
    fn records(&self) -> &[sab::Record] {
        match self {
            Self::Solved(span) => &span.records,
            Self::Whole(records) => records,
        }
    }
}

fn frame_kernel_records(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
    header: &BinaryHeader,
) -> Result<KernelFrames, CodecError> {
    let bytes = carrier.bytes.window();
    let (start, solved_limit) = match carrier.family {
        KernelFamily::Asm => (
            asm_header::record_stream_start_with_header(bytes, header).ok_or_else(|| {
                CodecError::Malformed("Inventor ASM carrier has no record stream".into())
            })?,
            asm_header::solved_record_limit_with_header(bytes, header),
        ),
        KernelFamily::Acis => {
            // Every save-format band frames and decodes the same way. The band
            // moves the carrier's `acis:` admission and its
            // source.kernel-dialect-unverified mark (`dialect::kernel_layer`), never
            // whether the records are read.
            (
                acis_header::record_stream_start_with_header(bytes, header).ok_or_else(|| {
                    CodecError::Malformed("Inventor ACIS carrier has no record stream".into())
                })?,
                acis_header::solved_record_limit_with_header(bytes, header),
            )
        }
    };
    let width = header.width;
    match solved_limit {
        Some(limit) => sab::frame(ctx, bytes, start, limit, width, None).map(|records| {
            KernelFrames::Solved(FramedSpan {
                start,
                limit,
                width,
                records,
            })
        }),
        None => {
            sab::frame_history(ctx, bytes, start, bytes.len(), width, None).map(KernelFrames::Whole)
        }
    }
    .map_err(|failure| {
        failure.into_codec_error(ctx, |error| {
            CodecError::malformed(format_args!(
                "Inventor {} SAB framing failed: {error}",
                carrier.family.label()
            ))
        })
    })
}

/// Selects the kernel carrier of an assembly document's `AmBRep` segment.
///
/// The `AmBRep` segment carries the record layout of a part's `PmBRep`
/// segment, so the carrier record parses with the same envelope. The caller
/// reads the changed solids the segment's body descriptors name; a segment
/// without a single framed carrier record selects nothing.
pub(crate) fn select_assembly_carrier<'a>(
    segments: &[SegmentDescriptor<'a>],
) -> ActiveCarrierState<'a> {
    let is_brep = |segment: &&SegmentDescriptor<'a>| matches!(segment.kind, SegmentKind::AmBRep);
    let brep_count = segments.iter().filter(is_brep).count();
    let Some(segment) = segments.iter().rfind(is_brep).filter(|_| brep_count == 1) else {
        return ActiveCarrierState::Unavailable(format!(
            "assembly document has {brep_count} AmBRep segments; expected one"
        ));
    };
    let SegmentBulkState::Framed(bulk) = &segment.bulk else {
        return ActiveCarrierState::Unavailable("AmBRep bulk stream is unavailable".to_owned());
    };
    let table = match &bulk.records {
        RecordFrameState::Framed(table) => table,
        RecordFrameState::Unavailable(_) => {
            return ActiveCarrierState::Unavailable(
                "AmBRep record table is unavailable".to_owned(),
            );
        }
    };
    let is_carrier = |record: &&RseRecordFrame<'a>| record.type_id == KERNEL_RECORD_TYPE_ID;
    let carrier_count = table.records.iter().filter(is_carrier).count();
    let Some(record) = table
        .records
        .iter()
        .rfind(is_carrier)
        .filter(|_| carrier_count == 1)
    else {
        return ActiveCarrierState::Unavailable(format!(
            "AmBRep contains {carrier_count} typed kernel-carrier records; expected one"
        ));
    };
    let Some(version) = segment.registry.map(|join| join.version_major) else {
        return ActiveCarrierState::Unavailable(
            "AmBRep segment version is unavailable from the registry".to_owned(),
        );
    };
    match parse_carrier(
        record.payload,
        segment.pair.token.key(),
        record.ordinal,
        record.payload_offset,
        version,
    ) {
        Ok(carrier) => ActiveCarrierState::Selected(carrier),
        Err(error) => ActiveCarrierState::Unreadable {
            segment_token: segment.pair.token.key().clone(),
            record_ordinal: record.ordinal,
            payload_offset: record.payload_offset,
            payload: record.payload,
            detail: error.to_string(),
        },
    }
}

pub(crate) fn select_active_carrier<'a>(
    segments: &[SegmentDescriptor<'a>],
    document_kind: &DocumentKind,
) -> ActiveCarrierState<'a> {
    if !matches!(document_kind, DocumentKind::Part) {
        return ActiveCarrierState::NotApplicable;
    }
    let is_brep = |segment: &&SegmentDescriptor<'a>| matches!(segment.kind, SegmentKind::PmBRep);
    let brep_count = segments.iter().filter(is_brep).count();
    let Some(segment) = segments.iter().rfind(is_brep).filter(|_| brep_count == 1) else {
        return ActiveCarrierState::Unavailable(format!(
            "part document has {brep_count} PmBRep segments; expected one"
        ));
    };
    let SegmentBulkState::Framed(bulk) = &segment.bulk else {
        return ActiveCarrierState::Unavailable("PmBRep bulk stream is unavailable".to_owned());
    };
    let table = match &bulk.records {
        RecordFrameState::Framed(table) => table,
        RecordFrameState::Unavailable(_) => {
            return ActiveCarrierState::Unavailable(
                "PmBRep record table is unavailable".to_owned(),
            );
        }
    };
    let is_carrier = |record: &&RseRecordFrame<'a>| record.type_id == KERNEL_RECORD_TYPE_ID;
    let carrier_count = table.records.iter().filter(is_carrier).count();
    let Some(record) = table
        .records
        .iter()
        .rfind(is_carrier)
        .filter(|_| carrier_count == 1)
    else {
        return ActiveCarrierState::Unavailable(format!(
            "PmBRep contains {carrier_count} typed kernel-carrier records; expected one"
        ));
    };
    let Some(version) = segment.registry.map(|join| join.version_major) else {
        return ActiveCarrierState::Unavailable(
            "PmBRep segment version is unavailable from the registry".to_owned(),
        );
    };
    match parse_carrier(
        record.payload,
        segment.pair.token.key(),
        record.ordinal,
        record.payload_offset,
        version,
    ) {
        Ok(carrier) => ActiveCarrierState::Selected(carrier),
        Err(error) => ActiveCarrierState::Unreadable {
            segment_token: segment.pair.token.key().clone(),
            record_ordinal: record.ordinal,
            payload_offset: record.payload_offset,
            payload: record.payload,
            detail: error.to_string(),
        },
    }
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
    if bytes.len() < carrier_header::LEN {
        return Err(CodecError::Malformed(
            "truncated Inventor kernel-carrier record".into(),
        ));
    }
    // The segment major versions whose records store class-offset words store
    // the same words in the carrier head: the head is the plain head with one
    // word inserted before `header_value` and one before `schema`, so the
    // kernel bytes start at offset 22 and the footer states the kernel end.
    let class_offsets = crate::pmdc::class_offsets::stores_class_offsets(segment_version_major);
    let (state_offset, kind_offset, value_offset, schema_offset, layout) = if class_offsets {
        if read_u32(
            bytes,
            class_offset_header::FIRST_CLASS_OFFSET,
            "carrier first class offset",
        )? != 6
            || read_u32(
                bytes,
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
    let header_state = read_u32(bytes, state_offset, "carrier header state")?;
    let header_kind = read_u16(bytes, kind_offset, "carrier header kind")?;
    let header_value = read_u32(bytes, value_offset, "carrier header value")?;
    let schema = read_u32(bytes, schema_offset, "carrier schema")?;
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
    if bytes.len() < layout.header_len + layout.footer_len {
        return Err(CodecError::Malformed(
            "truncated Inventor kernel-carrier record".into(),
        ));
    }
    let carrier_end = bytes.len() - layout.footer_len;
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
    let carrier = payload
        .child(
            payload.start() + layout.header_len,
            payload.start() + carrier_end,
        )
        .ok_or_else(|| CodecError::Malformed("Inventor kernel-carrier range is invalid".into()))?;
    // The carrier window is what the record holds between its header and its
    // footer. Admitting its length here is what gives every reader a nonzero
    // length instead of a check at the point of use.
    let carrier_len = cadmpeg_core::decode::u64_from_index(carrier.window().len());
    let Some(carrier_len) = std::num::NonZeroU64::new(carrier_len) else {
        return Err(CodecError::Malformed(
            "Inventor kernel-carrier record holds no carrier bytes".into(),
        ));
    };
    let header = parse_kernel_header(family, carrier.window()).map(Box::new);
    let footer = if layout.footer_states_kernel_end {
        parse_class_offset_footer(bytes, carrier_end)?
    } else {
        parse_flagged_footer(bytes, carrier_end, segment_version_major)?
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

/// Whether the carrier footer of a segment major version stores the Boolean
/// `enabled` byte. The class-offset head's footer stores none.
pub(crate) const fn footer_stores_enabled(segment_version_major: u8) -> bool {
    !crate::pmdc::class_offsets::stores_class_offsets(segment_version_major)
}

/// Header and footer widths of one kernel-carrier record.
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
    bytes: &[u8],
    carrier_end: usize,
    segment_version_major: u8,
) -> Result<CarrierFooter, CodecError> {
    let mut offset = carrier_end;
    let selected_key = read_u32(bytes, offset, "carrier selected key")?;
    offset += 4;
    let enabled = match bytes[offset] {
        0 => false,
        1 => true,
        value => {
            return Err(CodecError::malformed(format_args!(
                "Inventor kernel-carrier enabled flag is {value}"
            )));
        }
    };
    offset += 1;
    let delta_state = read_i32(bytes, offset, "carrier delta state")?;
    offset += 4;
    if segment_version_major >= 23 {
        if bytes[offset] != 0 {
            return Err(CodecError::Malformed(
                "Inventor kernel-carrier versioned padding is nonzero".into(),
            ));
        }
        offset += 1;
    }
    let history_reference = read_u32(bytes, offset, "carrier history reference")?;
    offset += 4;
    let terminator = read_u32(bytes, offset, "carrier terminator")?;
    offset += 4;
    if terminator != u32::MAX || offset != bytes.len() {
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

/// The class-offset head's footer: the payload offset of the footer, the
/// selected key, the delta state, and the history reference.
fn parse_class_offset_footer(
    bytes: &[u8],
    carrier_end: usize,
) -> Result<CarrierFooter, CodecError> {
    let kernel_end = read_u32(
        bytes,
        carrier_end + carrier_footer_class_offsets::KERNEL_END,
        "carrier kernel end",
    )?;
    if usize::try_from(kernel_end).ok() != Some(carrier_end) {
        return Err(CodecError::malformed(format_args!(
            "Inventor kernel-carrier footer states kernel end {kernel_end}, expected {carrier_end}"
        )));
    }
    Ok(CarrierFooter {
        selected_key: read_u32(
            bytes,
            carrier_end + carrier_footer_class_offsets::SELECTED_KEY,
            "carrier selected key",
        )?,
        enabled: None,
        delta_state: read_i32(
            bytes,
            carrier_end + carrier_footer_class_offsets::DELTA_STATE,
            "carrier delta state",
        )?,
        history_reference: read_u32(
            bytes,
            carrier_end + carrier_footer_class_offsets::HISTORY_REFERENCE,
            "carrier history reference",
        )?,
    })
}

fn read_u16(bytes: &[u8], offset: usize, name: &str) -> Result<u16, CodecError> {
    View::u16_le_at(bytes, offset)
        .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {name}")))
}

fn read_u32(bytes: &[u8], offset: usize, name: &str) -> Result<u32, CodecError> {
    View::u32_le_at(bytes, offset)
        .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {name}")))
}

fn read_i32(bytes: &[u8], offset: usize, name: &str) -> Result<i32, CodecError> {
    View::i32_le_at(bytes, offset)
        .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {name}")))
}

#[cfg(test)]
mod tests {
    use cadmpeg_container::compound::CompoundSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{
        decode_kernel_carrier, parse_carrier, select_active_carrier, ActiveCarrier,
        ActiveCarrierState, DecodedKernelCarrier, KernelFamily,
    };
    use crate::rse::{DocumentKind, RseInventory};
    use crate::test_support::test_fixtures::acis_sphere_kernel_stream;
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;

    #[test]
    fn absent_kernel_header_detail_is_retained() {
        let bytes = carrier_fixture(b"ASM BinaryFile9", 23);
        let arena = DecodeArena::new();
        let (_, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("build the decode context");
        let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 23)
            .expect("carrier selection retains absent header");
        assert_eq!(
            carrier
                .header
                .expect_err("invalid width has no parsed header"),
            "Inventor ASM carrier has no parseable header"
        );
    }

    #[test]
    fn active_carrier_is_selected_from_the_part_fixture() {
        let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
        let arena = DecodeArena::new();
        let (setup_ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("carrier fixture context");
        let snapshot = CompoundSnapshot::new(&setup_ctx, root).expect("compound fixture");
        let inventory = RseInventory::build(
            &setup_ctx,
            &snapshot,
            &mut crate::container::streams::Streams::default(),
        )
        .expect("RSe fixture");
        assert!(matches!(
            select_active_carrier(&inventory.segments, &DocumentKind::Part),
            ActiveCarrierState::Selected(_)
        ));
    }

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

    #[test]
    fn asm_carrier_uses_header_boundary_and_shared_decoder() {
        let asm = empty_asm_fixture();
        let bytes = carrier_fixture(&asm, 23);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 23)
            .expect("carrier parses");
        let decoded = decode_test_carrier(&ctx, &carrier).expect("ASM carrier decodes");

        assert_eq!(decoded.header.width.bytes(), 4);
        assert_eq!(decoded.header.metadata.save_format_version, Some(700));
        assert_eq!(
            decoded.header.metadata.product_family.as_deref(),
            Some("Inventor")
        );
        assert!(decoded.brep.bodies.is_empty());
        assert!(decoded.brep.unknowns.is_empty());
        assert_eq!(decoded.model_records, 0);
    }

    #[test]
    fn acis_carrier_uses_32_bit_header_and_shared_decoder() {
        let acis = empty_acis_fixture();
        let bytes = carrier_fixture(&acis, 17);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 17)
            .expect("carrier parses");
        let decoded = decode_test_carrier(&ctx, &carrier).expect("ACIS carrier decodes");

        assert_eq!(carrier.family, KernelFamily::Acis);
        assert_eq!(decoded.header.width.bytes(), 4);
        assert_eq!(decoded.header.metadata.save_format_version, Some(21_800));
        assert_eq!(
            decoded.header.metadata.product_family.as_deref(),
            Some("Inventor")
        );
        assert!(decoded.brep.bodies.is_empty());
        assert!(decoded.brep.unknowns.is_empty());
    }

    #[test]
    fn an_acis_carrier_outside_the_verified_band_reads_the_same_records() {
        // The save format bands the label the decode carries, never whether the
        // carrier is read. Proved on records, not on an empty stream: the same
        // sphere body decodes at 70000 as at 21800.
        let decode = |save_format_version: u32| {
            let bytes = carrier_fixture(&acis_sphere_kernel_stream(save_format_version), 17);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic carrier fits policy");
            let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 17)
                .expect("carrier parses");
            assert_eq!(carrier.family, KernelFamily::Acis);
            decode_test_carrier(&ctx, &carrier).expect("ACIS carrier decodes")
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
    fn pre_15_segment_version_attempts_the_nearest_footer_and_reads_the_same_records() {
        let decode = |segment_version_major| {
            let bytes = carrier_fixture(&acis_sphere_kernel_stream(21_800), segment_version_major);
            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic carrier fits policy");
            let carrier = parse_carrier(
                view,
                &cadmpeg_ir::identity_key!("token"),
                7,
                100,
                segment_version_major,
            )
            .expect("nearest footer frames");
            decode_test_carrier(&ctx, &carrier).expect("ACIS carrier decodes")
        };

        let in_band = decode(15);
        let recovered = decode(14);
        assert_eq!(recovered.brep.bodies.len(), in_band.brep.bodies.len());
        assert_eq!(recovered.brep.faces.len(), in_band.brep.faces.len());
        assert_eq!(recovered.brep.surfaces.len(), in_band.brep.surfaces.len());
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
            // A plain head at a class-offset major version is refused.
            let plain = carrier_fixture(&kernel, major);
            with_view(&plain, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            // A word that does not state its own offset is refused.
            let mut broken_word = class_offset_carrier_fixture(&kernel, schema, None);
            broken_word[14..18].copy_from_slice(&15_u32.to_le_bytes());
            with_view(&broken_word, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            // A schema the major version does not store is refused.
            let foreign_schema = class_offset_carrier_fixture(&kernel, schema + 1, None);
            with_view(&foreign_schema, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, major)
                        .is_err()
                );
            });
            // The same head at a major version without class-offset words
            // takes the plain path and fails the signature check.
            let wide_head = class_offset_carrier_fixture(&kernel, schema, None);
            with_view(&wide_head, |view| {
                assert!(
                    parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 16).is_err()
                );
            });
        }
    }

    #[test]
    fn a_class_offset_footer_that_misstates_the_kernel_end_is_malformed() {
        let kernel = acis_sphere_kernel_stream(21_800);
        let bytes = class_offset_carrier_fixture(&kernel, 30, Some(1));
        with_view(&bytes, |view| {
            assert!(matches!(
                parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 13),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn pre_15_segment_version_over_garbage_is_malformed() {
        let bytes = carrier_fixture(b"not a kernel carrier", 14);
        with_view(&bytes, |view| {
            assert!(matches!(
                parse_carrier(view, &cadmpeg_ir::identity_key!("token"), 7, 100, 14),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn a_carrier_whose_header_does_not_parse_is_still_refused() {
        // Structural refusal stands: the magic matched and the fixed header did
        // not read, so there is nothing to frame.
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
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&4_u32.to_le_bytes());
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

    /// A class-offset-head carrier record around `kernel` at `schema`.
    /// `kernel_end_error` moves the footer's kernel end away from the footer
    /// offset.
    fn class_offset_carrier_fixture(
        kernel: &[u8],
        schema: u32,
        kernel_end_error: Option<u32>,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&6_u32.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&14_u32.to_le_bytes());
        bytes.extend_from_slice(&schema.to_le_bytes());
        bytes.extend_from_slice(kernel);
        let kernel_end = u32::try_from(bytes.len()).expect("fixture length fits u32")
            + kernel_end_error.unwrap_or(0);
        bytes.extend_from_slice(&kernel_end.to_le_bytes());
        bytes.extend_from_slice(&0x8000_000b_u32.to_le_bytes());
        bytes.extend_from_slice(&22_i32.to_le_bytes());
        bytes.extend_from_slice(&0x8000_000c_u32.to_le_bytes());
        bytes
    }

    fn empty_asm_fixture() -> Vec<u8> {
        let mut bytes = b"ASM BinaryFile4".to_vec();
        bytes.extend_from_slice(&700_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        for value in ["Inventor", "ASM test", "2000-01-01"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("fixture value fits u8"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [1.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn empty_acis_fixture() -> Vec<u8> {
        acis_fixture(21_800)
    }

    /// The same carrier at one save format, so a band no `acis:` row verifies
    /// can be read beside a verified one.
    fn acis_fixture(save_format_version: u32) -> Vec<u8> {
        let mut bytes = b"ACIS BinaryFile".to_vec();
        for value in [save_format_version, 0, 0, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["Inventor", "ASM 218 test", "2000-01-01"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("fixture value fits u8"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [1.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn with_view(bytes: &[u8], test: impl FnOnce(View<'_>)) {
        let arena = DecodeArena::new();
        let (_, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic carrier fits policy");
        test(view);
    }
}
