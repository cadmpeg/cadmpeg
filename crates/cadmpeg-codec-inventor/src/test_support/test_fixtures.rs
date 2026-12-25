// SPDX-License-Identifier: Apache-2.0

use crate::container::InventorContainer;
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentDescriptor};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension, View};
use cadmpeg_core::CodecError;
use cadmpeg_protein::{
    CONTINUATION_MARKER, PAGE_SIZE, RECORD_MARKER, STREAM_HEADER_LEN, TERMINAL_MARKER,
};
pub(crate) use cadmpeg_test_support::bytes::push_lp_utf16 as push_utf16;
use cadmpeg_test_support::bytes::{push_lp, put_u16, put_u32};
use cadmpeg_test_support::compound::directory_entry;

const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const FREE_SECTOR: u32 = 0xffff_ffff;
const END_OF_CHAIN: u32 = 0xffff_fffe;
const FAT_SECTOR: u32 = 0xffff_fffd;
const NO_STREAM: u32 = 0xffff_ffff;
const SECTOR_SIZE: usize = 512;

pub(crate) fn fixture(inventor: bool) -> Vec<u8> {
    let mut file = vec![0u8; SECTOR_SIZE * 3];
    file[..8].copy_from_slice(&MAGIC);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, END_OF_CHAIN);
    put_u32(&mut file, 68, END_OF_CHAIN);
    for index in 0..109 {
        put_u32(&mut file, 76 + index * 4, FREE_SECTOR);
    }
    put_u32(&mut file, 76, 1);
    let directory = sector_mut(&mut file, 0);
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    directory_entry(directory, 0, "Root Entry", 5, 1, END_OF_CHAIN, 0);
    let storage_name = if inventor {
        "RSeStorage"
    } else {
        "OtherStorage"
    };
    directory_entry(directory, 1, storage_name, 1, 2, END_OF_CHAIN, 0);
    directory_entry(directory, 2, "RSeSegInfo", 2, NO_STREAM, END_OF_CHAIN, 0);
    let fat = sector_mut(&mut file, 1);
    fat.fill(0xff);
    put_u32(fat, 0, END_OF_CHAIN);
    put_u32(fat, 4, FAT_SECTOR);
    file
}

pub(crate) fn fixture_with_ufrx(ufrx: &[u8]) -> Vec<u8> {
    const STREAM_LEN: usize = 4096;
    assert!(ufrx.len() <= STREAM_LEN);
    let mut file = fixture(true);
    file.resize(3 * SECTOR_SIZE + STREAM_LEN, 0);
    let directory = sector_mut(&mut file, 0);
    put_u32(directory, 128 + 68, 3);
    directory_entry(
        directory,
        3,
        "UFRxDoc",
        2,
        NO_STREAM,
        2,
        cadmpeg_core::decode::u64_from_index(STREAM_LEN),
    );
    directory[3 * 128 + 67] = 0;
    let fat = sector_mut(&mut file, 1);
    for sector in 2..10 {
        put_u32(
            fat,
            sector * 4,
            if sector == 9 {
                END_OF_CHAIN
            } else {
                u32::try_from(sector).expect("fixture value fits u32") + 1
            },
        );
    }
    file[3 * SECTOR_SIZE..3 * SECTOR_SIZE + ufrx.len()].copy_from_slice(ufrx);
    file
}

pub(crate) fn paged_instance(record: &[u8]) -> Vec<u8> {
    const BODY_SIZE: usize = PAGE_SIZE - 8;
    let mut bytes = (u32::try_from(PAGE_SIZE).expect("fixture value fits u32"))
        .to_le_bytes()
        .to_vec();
    bytes.resize(STREAM_HEADER_LEN, 0);
    let mut chunks = record.chunks(BODY_SIZE).peekable();
    let first = chunks.next().expect("record is nonempty");
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes.extend_from_slice(RECORD_MARKER);
    bytes.extend_from_slice(first);
    bytes.resize(STREAM_HEADER_LEN + PAGE_SIZE, 0);
    while let Some(chunk) = chunks.next() {
        if chunks.peek().is_some() {
            bytes.extend_from_slice(&[0, 0, 0, 0]);
            bytes.extend_from_slice(CONTINUATION_MARKER);
        } else {
            bytes.extend_from_slice(TERMINAL_MARKER);
            bytes.extend_from_slice(
                &(u16::try_from(chunk.len()).expect("fixture value fits u16")).to_le_bytes(),
            );
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes.extend_from_slice(chunk);
        let page_bytes = bytes.len() - STREAM_HEADER_LEN;
        let next_page = STREAM_HEADER_LEN + page_bytes.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        bytes.resize(next_page, 0);
    }
    bytes
}

/// Renames the fourth directory entry, the `UFRxDoc` stream of
/// [`fixture_with_ufrx`].
pub(crate) fn rename_root_stream(bytes: &mut [u8], name: &str) {
    let entry = 512 + 3 * 128;
    bytes[entry..entry + 64].fill(0);
    for (index, unit) in name.encode_utf16().enumerate() {
        put_u16(bytes, entry + index * 2, unit);
    }
    put_u16(
        bytes,
        entry + 64,
        u16::try_from((name.encode_utf16().count() + 1) * 2)
            .expect("fixture name fits a directory entry"),
    );
}

fn sector_mut(file: &mut [u8], id: usize) -> &mut [u8] {
    let start = SECTOR_SIZE * (id + 1);
    &mut file[start..start + SECTOR_SIZE]
}

/// The `RSe` version declarations a synthetic primary envelope carries.
///
/// [`Default`] is the pair this codec implements. A test that needs an
/// unimplemented declaration changes one field, so the rest of the document
/// stays byte-identical and the classification is the only difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EnvelopeDeclarations {
    /// The `RSeDb` schema word.
    pub(crate) schema: u32,
    /// The `RSe` metadata stream marker.
    pub(crate) meta_marker: &'static str,
    /// The `RSe` metadata stream version word.
    pub(crate) meta_version: u16,
    pub(crate) design_version: u8,
    /// The segment major version of the B-rep segment registry entry. Old
    /// saves stamp every segment registry entry with the save major version.
    pub(crate) brep_version: u8,
    /// The selector that every B-rep segment record stores, in place of its
    /// paged index.
    pub(crate) brep_selector: Option<u32>,
    /// Whether each block table starts with a block that is not stored.
    pub(crate) unstored_first_block: bool,
}

impl Default for EnvelopeDeclarations {
    fn default() -> Self {
        Self {
            schema: 31,
            meta_marker: "RSe Meta Stream Version 8",
            meta_version: 8,
            design_version: 18,
            brep_version: 18,
            brep_selector: None,
            unstored_first_block: false,
        }
    }
}

/// Runs `read` over the framed `envelope` after `edit` changes its first segment
/// and the first record of that segment takes `type_id` and `payload`.
pub(crate) fn with_first_record<T>(
    envelope: &[u8],
    type_id: [u8; 16],
    payload: &[u8],
    policy: DecodePolicy,
    edit: impl FnOnce(&mut SegmentDescriptor<'_>),
    read: impl for<'a> FnOnce(&DecodeContext<'a>, &RseInventory<'a>) -> Result<T, CodecError>,
) -> Result<T, CodecError> {
    let payload = payload.to_vec();
    let arena = DecodeArena::new();
    let (setup_ctx, source) =
        DecodeContext::from_root_bytes(envelope, &arena, &DecodePolicy::service())
            .expect("envelope view");
    let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
    let segment = &mut container.rse.segments[0];
    edit(segment);
    let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
        panic!("framed bulk fixture");
    };
    let RecordFrameState::Framed(table) = &mut bulk.records else {
        panic!("framed record fixture");
    };
    table.records[0].type_id = type_id;
    table.records[0].payload = View::over_retained(&payload);
    let (ctx, _) = DecodeContext::from_root_bytes(envelope, &arena, &policy).expect("input view");
    read(&ctx, &container.rse)
}

/// Asserts that a zero entity limit refuses the record issue at `operation`,
/// and that the service policy counts it once. `issues` decodes under the policy
/// and counts the issues.
#[track_caller]
pub(crate) fn assert_issue_refused_before_push(
    operation: &str,
    issues: impl Fn(DecodePolicy) -> Result<usize, CodecError>,
) {
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    assert!(matches!(
        issues(policy),
        Err(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities && limit.operation == operation
    ));
    assert_eq!(
        issues(DecodePolicy::service()).expect("build the record inventory"),
        1
    );
}

/// Replaces the major version of the registry entry that `segment` joins.
pub(crate) fn set_segment_version(segment: &mut SegmentDescriptor<'_>, version: u8) {
    segment
        .registry
        .as_mut()
        .expect("registry join fixture")
        .version_major = version;
}

pub(crate) fn primary_envelope_fixture() -> Vec<u8> {
    primary_envelope_fixture_with(EnvelopeDeclarations::default())
}

pub(crate) fn primary_envelope_fixture_with(declarations: EnvelopeDeclarations) -> Vec<u8> {
    primary_envelope_fixture_with_kernel_and_failures(
        declarations,
        &asm_kernel_stream(),
        false,
        false,
    )
}

pub(crate) fn primary_envelope_fixture_with_broken_database() -> Vec<u8> {
    primary_envelope_fixture_with_kernel_and_failures(
        EnvelopeDeclarations::default(),
        &asm_kernel_stream(),
        true,
        false,
    )
}

pub(crate) fn primary_envelope_fixture_with_unframed_foreign_database() -> Vec<u8> {
    primary_envelope_fixture_with_kernel_and_failures(
        EnvelopeDeclarations {
            schema: 12,
            ..EnvelopeDeclarations::default()
        },
        &asm_kernel_stream(),
        true,
        false,
    )
}

pub(crate) fn primary_envelope_fixture_with_broken_metadata() -> Vec<u8> {
    primary_envelope_fixture_with_kernel_and_failures(
        EnvelopeDeclarations::default(),
        &asm_kernel_stream(),
        false,
        true,
    )
}

/// The primary envelope carrying one caller-supplied kernel stream, so a test
/// can put an ACIS carrier at any save format inside a well-formed document.
pub(crate) fn primary_envelope_fixture_with_kernel(
    declarations: EnvelopeDeclarations,
    kernel: &[u8],
) -> Vec<u8> {
    primary_envelope_fixture_with_kernel_and_failures(declarations, kernel, false, false)
}

/// A part envelope whose typed kernel-carrier record is too short to select.
pub(crate) fn primary_envelope_fixture_with_unavailable_carrier() -> Vec<u8> {
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations::default(),
        &[0_u8; 8],
        (&DESIGN_SEGMENT, &[]),
        false,
        false,
        [1, 1],
        None,
    )
}

/// The primary envelope carrying `kernel` beside a second, `PmDc` segment
/// whose records are `design`, framed in order at ordinals 0, 1, ... and each
/// under its own type index.
pub(crate) fn primary_envelope_fixture_with_design(
    kernel: &[u8],
    design: &[([u8; 16], Vec<u8>)],
) -> Vec<u8> {
    primary_envelope_fixture_with_design_version(kernel, design, 18)
}

pub(crate) fn primary_envelope_fixture_with_design_version(
    kernel: &[u8],
    design: &[([u8; 16], Vec<u8>)],
    design_version: u8,
) -> Vec<u8> {
    assert!(!design.is_empty(), "a PmDc segment carries a record");
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations {
            design_version,
            ..EnvelopeDeclarations::default()
        },
        &kernel_carrier_fixture(kernel),
        (&DESIGN_SEGMENT, design),
        false,
        false,
        [1, 1],
        None,
    )
}

/// The assembly's own design segment identity.
const AMDC_SEGMENT: SegmentIdentity = SegmentIdentity {
    display_name: "AmDcSegment",
    segment_id: [0x5c; 16],
    type_name: "AmDcSegmentType",
};

/// The assembly's kernel segment identity.
const AM_BREP_SEGMENT: SegmentIdentity = SegmentIdentity {
    display_name: "AmBREPSegment",
    segment_id: [0x5a; 16],
    type_name: "AmBREPSegmentType",
};

/// The part envelope, or the assembly envelope when `assembly` is set, whose
/// segments have major version `version`, hold the records `design` in the
/// design segment, and each start with a block that is not stored.
pub(crate) fn primary_envelope_fixture_after_unstored_blocks(
    design: &[([u8; 16], Vec<u8>)],
    version: u8,
    assembly: bool,
) -> Vec<u8> {
    let segment = if assembly {
        &AMDC_SEGMENT
    } else {
        &DESIGN_SEGMENT
    };
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations {
            design_version: version,
            brep_version: version,
            unstored_first_block: true,
            ..EnvelopeDeclarations::default()
        },
        &kernel_carrier_fixture(&acis_sphere_kernel_stream(21_800)),
        (segment, design),
        false,
        false,
        [1, 1],
        None,
    )
}

/// The assembly envelope carrying `kernel` in an `AmBRep` segment beside an
/// `AmDc` segment whose records are `design`, framed in order at ordinals 0, 1, ... and each under
/// its own type index, with the segment registry at major version
/// `design_version`.
pub(crate) fn primary_envelope_fixture_with_amdc_design_version(
    kernel: &[u8],
    design: &[([u8; 16], Vec<u8>)],
    design_version: u8,
) -> Vec<u8> {
    assert!(!design.is_empty(), "an AmDc segment carries a record");
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations {
            design_version,
            ..EnvelopeDeclarations::default()
        },
        &kernel_carrier_fixture(kernel),
        (&AMDC_SEGMENT, design),
        false,
        false,
        [1, 1],
        None,
    )
}

/// The primary envelope whose `PmBRep` segment carries `brep` records beside
/// the kernel carrier and whose design segment carries `design`, with both
/// segment registries at major version `design_version`.
pub(crate) fn primary_envelope_fixture_with_brep_records(
    kernel: &[u8],
    design: &[([u8; 16], Vec<u8>)],
    brep: Vec<([u8; 16], Vec<u8>)>,
    design_version: u8,
) -> Vec<u8> {
    assert!(!design.is_empty(), "a PmDc segment carries a record");
    let base = BaseEnvelopeRecords {
        design_version,
        brep,
        pairs: Vec::new(),
        pair_count: None,
        revision_count: None,
        revisions: Vec::new(),
        references: Vec::new(),
    };
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations {
            design_version,
            brep_version: design_version,
            ..EnvelopeDeclarations::default()
        },
        &kernel_carrier_fixture(kernel),
        (&DESIGN_SEGMENT, design),
        false,
        false,
        [1, 1],
        Some(&base),
    )
}

/// The primary envelope carrying `kernel` beside a second, drawing document
/// segment whose records are `drawing`, framed in order at ordinals 0, 1, ...
pub(crate) fn primary_envelope_fixture_with_drawing(
    kernel: &[u8],
    drawing: &[([u8; 16], Vec<u8>)],
) -> Vec<u8> {
    assert!(!drawing.is_empty(), "a drawing segment carries a record");
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations::default(),
        &kernel_carrier_fixture(kernel),
        (&DRAWING_SEGMENT, drawing),
        false,
        false,
        [1, 1],
        None,
    )
}

/// A drawing envelope whose drawing segment stores the segment-pair,
/// revision, and external-reference tables of `tables` in metadata
/// sections 7, 8, and 10.
pub(crate) fn primary_envelope_fixture_with_drawing_tables(
    kernel: &[u8],
    drawing: &[([u8; 16], Vec<u8>)],
    tables: &BaseEnvelopeRecords,
) -> Vec<u8> {
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations::default(),
        &kernel_carrier_fixture(kernel),
        (&DRAWING_SEGMENT, drawing),
        false,
        false,
        [1, 1],
        Some(tables),
    )
}

pub(crate) struct BaseEnvelopeRecords {
    pub(crate) design_version: u8,
    pub(crate) brep: Vec<([u8; 16], Vec<u8>)>,
    pub(crate) pairs: Vec<u8>,
    /// The stored count of the segment-pair section, in place of the count
    /// of whole 32-byte entries in `pairs`.
    pub(crate) pair_count: Option<u32>,
    pub(crate) revision_count: Option<u32>,
    pub(crate) revisions: Vec<u8>,
    pub(crate) references: Vec<u8>,
}

pub(crate) fn base_envelope_fixture(
    kernel: &[u8],
    design: &[([u8; 16], Vec<u8>)],
    base: &BaseEnvelopeRecords,
) -> Vec<u8> {
    let carrier = stored_kernel_body_fixture(kernel, 0x8000_0001);
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations::default(),
        &carrier,
        (&DESIGN_SEGMENT, design),
        false,
        false,
        [1, 1],
        Some(base),
    )
}

pub(crate) fn stored_kernel_body_fixture(kernel: &[u8], reference: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 1);
    push_u16(&mut bytes, 2);
    push_u32(&mut bytes, 3);
    push_u32(&mut bytes, 4);
    bytes.extend_from_slice(kernel);
    push_u32(&mut bytes, reference);
    bytes.push(1);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    push_u32(&mut bytes, 6);
    push_u32(&mut bytes, u32::MAX);
    bytes
}

/// One `RSe` segment's registry and metadata identity.
struct SegmentIdentity {
    display_name: &'static str,
    segment_id: [u8; 16],
    type_name: &'static str,
}

const BREP_SEGMENT: SegmentIdentity = SegmentIdentity {
    display_name: "PmBRepSegment",
    segment_id: [0x5a; 16],
    type_name: "PmBrepSegmentType",
};

const DESIGN_SEGMENT: SegmentIdentity = SegmentIdentity {
    display_name: "PmDcSegment",
    segment_id: [0x5b; 16],
    type_name: "PmDcSegmentType",
};

const DRAWING_SEGMENT: SegmentIdentity = SegmentIdentity {
    display_name: "DlDocDcSegment",
    segment_id: [0x5d; 16],
    type_name: "DlDocDcSegmentType",
};

/// The type id the kernel-carrier record is framed under.
const CARRIER_TYPE_ID: [u8; 16] = [
    0x5c, 0x59, 0x45, 0xf6, 0xd5, 0x11, 0x33, 0x13, 0x10, 0x00, 0x60, 0xa6, 0xbb, 0xa6, 0x47, 0xb5,
];

fn primary_envelope_fixture_with_kernel_and_failures(
    declarations: EnvelopeDeclarations,
    kernel: &[u8],
    break_database_body: bool,
    break_metadata_body: bool,
) -> Vec<u8> {
    let carrier = kernel_carrier_fixture(kernel);
    primary_envelope_fixture_with_carrier_and_failures(
        declarations,
        &carrier,
        (&DESIGN_SEGMENT, &[]),
        break_database_body,
        break_metadata_body,
        [1, 1],
        None,
    )
}

pub(crate) fn primary_envelope_with_compression(kernel: &[u8], methods: [u8; 2]) -> Vec<u8> {
    primary_envelope_fixture_with_carrier_and_failures(
        EnvelopeDeclarations::default(),
        &kernel_carrier_fixture(kernel),
        (&DESIGN_SEGMENT, &[]),
        false,
        false,
        methods,
        None,
    )
}

type SegmentRecords<'a> = &'a [([u8; 16], Vec<u8>)];

fn primary_envelope_fixture_with_carrier_and_failures(
    declarations: EnvelopeDeclarations,
    carrier: &[u8],
    (second, design): (&SegmentIdentity, SegmentRecords<'_>),
    break_database_body: bool,
    break_metadata_body: bool,
    methods: [u8; 2],
    base: Option<&BaseEnvelopeRecords>,
) -> Vec<u8> {
    const ROOT: usize = 0;
    const RSE_STORAGE: usize = 1;
    const V1: usize = 2;
    const SEGMENT_INFO: usize = 3;
    const DATABASE: usize = 4;
    const REVISION_INFO: usize = 5;
    const BULK: usize = 6;
    const META: usize = 7;
    const DESIGN_BULK: usize = 8;
    const DESIGN_META: usize = 9;
    const DIRECTORY_SECTORS: usize = 3;
    const MINI_SECTOR_SIZE: usize = 64;
    const SECTOR_SIZE: usize = 512;
    const END_OF_CHAIN: u32 = 0xffff_fffe;
    const FREE_SECTOR: u32 = 0xffff_ffff;
    const FAT_SECTOR: u32 = 0xffff_fffd;

    let mut brep_records = vec![(CARRIER_TYPE_ID, carrier)];
    if let Some(base) = base {
        brep_records.extend(
            base.brep
                .iter()
                .map(|(kind, bytes)| (*kind, bytes.as_slice())),
        );
    }
    let brep_segment = if second.type_name == AMDC_SEGMENT.type_name {
        &AM_BREP_SEGMENT
    } else {
        &BREP_SEGMENT
    };
    let brep_layout = brep_records
        .iter()
        .map(|(kind, bytes)| (*kind, bytes.len()))
        .collect::<Vec<_>>();
    let brep_payloads = brep_records
        .iter()
        .map(|(_, bytes)| *bytes)
        .collect::<Vec<_>>();
    let mut meta = meta_stream_fixture(brep_segment, &brep_layout, declarations, methods[0], None);
    if break_metadata_body {
        meta.push(0xff);
    }
    let bulk = match declarations.brep_selector {
        Some(selector) => bulk_stream_fixture_with_selectors(
            &brep_payloads,
            &vec![selector; brep_payloads.len()],
            methods[1],
            18,
        ),
        None => bulk_stream_fixture(&brep_payloads, methods[1]),
    };
    let mut database = database_fixture(declarations.schema);
    if break_database_body {
        database.truncate(20);
    }
    let registry = if design.is_empty() {
        registry_fixture(&[brep_segment], 18, declarations.brep_version)
    } else {
        registry_fixture(
            &[brep_segment, second],
            base.map_or(declarations.design_version, |base| base.design_version),
            declarations.brep_version,
        )
    };
    let revisions = revision_fixture();
    let mut streams = vec![
        (SEGMENT_INFO, "RSeSegInfo", registry),
        (DATABASE, "RSeDb", database),
        (REVISION_INFO, "RSeDbRevisionInfo", revisions),
        (BULK, "Bseg", bulk),
        (META, "Mseg", meta),
    ];
    if !design.is_empty() {
        let records = design
            .iter()
            .map(|(type_id, payload)| (*type_id, payload.len()))
            .collect::<Vec<_>>();
        let payloads = design
            .iter()
            .map(|(_, payload)| payload.as_slice())
            .collect::<Vec<_>>();
        streams.push((
            DESIGN_BULK,
            "Bdc",
            bulk_stream_fixture_at_version(
                &payloads,
                methods[1],
                base.map_or(declarations.design_version, |base| base.design_version),
            ),
        ));
        streams.push((
            DESIGN_META,
            "Mdc",
            meta_stream_fixture(second, &records, declarations, methods[0], base),
        ));
    }

    let mut mini_stream = Vec::new();
    let mut mini_fat = vec![FREE_SECTOR; SECTOR_SIZE / 4];
    let mut allocations = Vec::new();
    for (_, _, bytes) in &streams {
        let start = u32::try_from(mini_stream.len() / MINI_SECTOR_SIZE)
            .expect("synthetic mini-sector index fits u32");
        let count = bytes.len().div_ceil(MINI_SECTOR_SIZE);
        for ordinal in 0..count {
            let begin = ordinal * MINI_SECTOR_SIZE;
            let end = (begin + MINI_SECTOR_SIZE).min(bytes.len());
            mini_stream.extend_from_slice(&bytes[begin..end]);
            mini_stream.resize(mini_stream.len() + MINI_SECTOR_SIZE - (end - begin), 0);
            let id = start + u32::try_from(ordinal).expect("fixture value fits u32");
            mini_fat[cadmpeg_core::decode::index_from_u32(id)] = if ordinal + 1 == count {
                END_OF_CHAIN
            } else {
                id + 1
            };
        }
        allocations.push((start, cadmpeg_core::decode::u64_from_index(bytes.len())));
    }
    let root_mini_sectors = mini_stream.len().div_ceil(SECTOR_SIZE);
    mini_stream.resize(root_mini_sectors * SECTOR_SIZE, 0);

    let root_mini_start = u32::try_from(DIRECTORY_SECTORS).expect("fixture value fits u32");
    let mini_fat_sector =
        root_mini_start + u32::try_from(root_mini_sectors).expect("fixture value fits u32");
    let fat_sector = mini_fat_sector + 1;
    let sector_count = cadmpeg_core::decode::index_from_u32(fat_sector) + 1;
    let mut file = vec![0_u8; (sector_count + 1) * SECTOR_SIZE];
    file[..8].copy_from_slice(&MAGIC);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 40, 0);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, mini_fat_sector);
    put_u32(&mut file, 64, 1);
    put_u32(&mut file, 68, END_OF_CHAIN);
    put_u32(&mut file, 72, 0);
    for index in 0..109 {
        put_u32(&mut file, 76 + index * 4, FREE_SECTOR);
    }
    put_u32(&mut file, 76, fat_sector);

    let mut directory = vec![0_u8; DIRECTORY_SECTORS * SECTOR_SIZE];
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    directory_node(
        &mut directory,
        ROOT,
        "Root Entry",
        5,
        NO_STREAM,
        NO_STREAM,
        u32::try_from(RSE_STORAGE).expect("fixture value fits u32"),
        root_mini_start,
        cadmpeg_core::decode::u64_from_index(mini_stream.len()),
    );
    directory_node(
        &mut directory,
        RSE_STORAGE,
        "RSeStorage",
        1,
        NO_STREAM,
        NO_STREAM,
        u32::try_from(V1).expect("fixture value fits u32"),
        END_OF_CHAIN,
        0,
    );
    let after_band = if design.is_empty() { BULK } else { DESIGN_BULK };
    directory_node(
        &mut directory,
        V1,
        "V1",
        1,
        NO_STREAM,
        u32::try_from(after_band).expect("fixture value fits u32"),
        u32::try_from(DATABASE).expect("fixture value fits u32"),
        END_OF_CHAIN,
        0,
    );
    if !design.is_empty() {
        directory_node(
            &mut directory,
            DESIGN_BULK,
            "Bdc",
            2,
            NO_STREAM,
            u32::try_from(DESIGN_META).expect("fixture value fits u32"),
            NO_STREAM,
            allocations[5].0,
            allocations[5].1,
        );
        directory_node(
            &mut directory,
            DESIGN_META,
            "Mdc",
            2,
            NO_STREAM,
            u32::try_from(BULK).expect("fixture value fits u32"),
            NO_STREAM,
            allocations[6].0,
            allocations[6].1,
        );
    }
    directory_node(
        &mut directory,
        SEGMENT_INFO,
        "RSeSegInfo",
        2,
        NO_STREAM,
        u32::try_from(REVISION_INFO).expect("fixture value fits u32"),
        NO_STREAM,
        allocations[0].0,
        allocations[0].1,
    );
    directory_node(
        &mut directory,
        DATABASE,
        "RSeDb",
        2,
        NO_STREAM,
        NO_STREAM,
        NO_STREAM,
        allocations[1].0,
        allocations[1].1,
    );
    directory_node(
        &mut directory,
        REVISION_INFO,
        "RSeDbRevisionInfo",
        2,
        NO_STREAM,
        NO_STREAM,
        NO_STREAM,
        allocations[2].0,
        allocations[2].1,
    );
    directory_node(
        &mut directory,
        BULK,
        "Bseg",
        2,
        NO_STREAM,
        u32::try_from(META).expect("fixture value fits u32"),
        NO_STREAM,
        allocations[3].0,
        allocations[3].1,
    );
    directory_node(
        &mut directory,
        META,
        "Mseg",
        2,
        NO_STREAM,
        u32::try_from(SEGMENT_INFO).expect("fixture value fits u32"),
        NO_STREAM,
        allocations[4].0,
        allocations[4].1,
    );
    file[SECTOR_SIZE..SECTOR_SIZE + directory.len()].copy_from_slice(&directory);

    let mut fat = vec![FREE_SECTOR; SECTOR_SIZE / 4];
    for (sector, entry) in fat.iter_mut().enumerate().take(DIRECTORY_SECTORS) {
        *entry = if sector + 1 == DIRECTORY_SECTORS {
            END_OF_CHAIN
        } else {
            u32::try_from(sector + 1).expect("fixture value fits u32")
        };
    }
    for sector in 0..root_mini_sectors {
        let id = cadmpeg_core::decode::index_from_u32(root_mini_start) + sector;
        fat[id] = if sector + 1 == root_mini_sectors {
            END_OF_CHAIN
        } else {
            u32::try_from(id + 1).expect("fixture value fits u32")
        };
    }
    fat[cadmpeg_core::decode::index_from_u32(mini_fat_sector)] = END_OF_CHAIN;
    fat[cadmpeg_core::decode::index_from_u32(fat_sector)] = FAT_SECTOR;
    for (ordinal, chunk) in mini_stream.chunks_exact(SECTOR_SIZE).enumerate() {
        let start =
            (cadmpeg_core::decode::index_from_u32(root_mini_start) + ordinal + 1) * SECTOR_SIZE;
        file[start..start + SECTOR_SIZE].copy_from_slice(chunk);
    }
    let mini_fat_offset = (cadmpeg_core::decode::index_from_u32(mini_fat_sector) + 1) * SECTOR_SIZE;
    for (index, value) in mini_fat.iter().enumerate() {
        put_u32(&mut file, mini_fat_offset + index * 4, *value);
    }
    let fat_offset = (cadmpeg_core::decode::index_from_u32(fat_sector) + 1) * SECTOR_SIZE;
    for (index, value) in fat.iter().enumerate() {
        put_u32(&mut file, fat_offset + index * 4, *value);
    }
    file
}

fn database_fixture(schema: u32) -> Vec<u8> {
    let mut bytes = vec![0x21; 16];
    push_u32(&mut bytes, schema);
    push_version(&mut bytes, 24);
    bytes.extend_from_slice(&17_u64.to_le_bytes());
    push_version(&mut bytes, 25);
    bytes.extend_from_slice(&18_u64.to_le_bytes());
    push_utf16(&mut bytes, "synthetic primary document");
    bytes
}

fn registry_fixture(
    segments: &[&SegmentIdentity],
    design_version: u8,
    brep_version: u8,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(
        &mut bytes,
        u32::try_from(segments.len()).expect("fixture value fits u32"),
    );
    for segment in segments {
        push_utf16(&mut bytes, segment.display_name);
        bytes.extend_from_slice(&segment.segment_id);
        bytes.extend_from_slice(&[0x20; 16]);
        push_u32(&mut bytes, 3);
        push_u32(&mut bytes, 1);
        for value in 4..9 {
            push_u32(&mut bytes, value);
        }
        push_u32(&mut bytes, 9);
        push_utf16(&mut bytes, segment.type_name);
        push_u32(&mut bytes, 10);
        push_u32(&mut bytes, 11);
        push_version(
            &mut bytes,
            if segment.type_name == DESIGN_SEGMENT.type_name
                || segment.type_name == AMDC_SEGMENT.type_name
            {
                design_version
            } else if segment.type_name == BREP_SEGMENT.type_name
                || segment.type_name == AM_BREP_SEGMENT.type_name
            {
                brep_version
            } else {
                18
            },
        );
        push_u32(&mut bytes, 12);
        bytes.extend_from_slice(&[0x20; 16]);
        bytes.extend_from_slice(&[0x30; 9]);
        bytes.extend_from_slice(&segment.segment_id);
        push_u32(&mut bytes, 13);
        push_u32(&mut bytes, 2);
        push_u32(&mut bytes, 14);
        bytes.extend_from_slice(&(-1_i16).to_le_bytes());
        bytes.extend_from_slice(&2_i16.to_le_bytes());
        for value in 15_u16..21 {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&21_u16.to_le_bytes());
    }
    bytes.extend_from_slice(&22_u16.to_le_bytes());
    bytes.extend_from_slice(&23_u16.to_le_bytes());
    push_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0x61; 16]);
    push_u32(&mut bytes, 0);
    bytes
}

fn revision_fixture() -> Vec<u8> {
    [3_u32, 0].into_iter().flat_map(u32::to_le_bytes).collect()
}

/// One segment's metadata stream; `records` are the type id and payload
/// length of each stored record, in bulk order.
fn meta_stream_fixture(
    segment: &SegmentIdentity,
    records: &[([u8; 16], usize)],
    declarations: EnvelopeDeclarations,
    method: u8,
    base: Option<&BaseEnvelopeRecords>,
) -> Vec<u8> {
    let body = meta_table_body(records, declarations.unstored_first_block, base);
    let mut bytes = Vec::new();
    push_lp(&mut bytes, declarations.meta_marker.as_bytes());
    bytes.extend_from_slice(&declarations.meta_version.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 0]);
    push_utf16(&mut bytes, segment.display_name);
    bytes.extend_from_slice(&segment.segment_id);
    bytes.extend_from_slice(
        &[5_u32, 6, 7]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    push_lp(&mut bytes, b"created");
    push_lp(&mut bytes, b"modified");
    bytes.push(method);
    bytes.extend_from_slice(&super::rse_compression::encoded(method, &body));
    bytes
}

fn meta_table_body(
    records: &[([u8; 16], usize)],
    unstored_first_block: bool,
    base: Option<&BaseEnvelopeRecords>,
) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [3_u16, 0, 2, 1, 0, 4, 0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    let blocks = unstored_first_block
        .then_some(8)
        .into_iter()
        .chain(
            records
                .iter()
                .map(|(_, len)| 0x8000_0000 | u32::try_from(*len).expect("fixture value fits u32")),
        )
        .collect::<Vec<_>>();
    push_counted_section(&mut body, &blocks, 4);
    push_counted_section(&mut body, &[], 10);
    push_counted_section(&mut body, &[], 28);
    let type_count = u32::try_from(records.len()).expect("fixture value fits u32");
    push_u32(&mut body, type_count);
    for (type_id, _) in records {
        body.extend_from_slice(type_id);
        body.extend_from_slice(&1_u16.to_le_bytes());
        push_u32(&mut body, 2);
        body.extend_from_slice(&3_u16.to_le_bytes());
        push_u32(&mut body, 4);
    }
    push_u32(&mut body, 4 + type_count * 28);
    let mut payloads = [
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![0; 0x48],
    ];
    let mut discriminators = [u32::MAX, 0, 0, 0, 0, 0, 18];
    if let Some(base) = base {
        for (index, width, bytes) in [
            (2, 32, &base.pairs),
            (3, 20, &base.revisions),
            (5, 8, &base.references),
        ] {
            payloads[index].clone_from(bytes);
            discriminators[index] =
                u32::try_from(bytes.len() / width).expect("synthetic table count");
        }
        if let Some(count) = base.pair_count {
            discriminators[2] = count;
        }
        if let Some(count) = base.revision_count {
            discriminators[3] = count;
        }
    }
    push_u32(&mut body, discriminators[0]);
    body.extend_from_slice(&payloads[0]);
    for index in 1..payloads.len() {
        push_u32(
            &mut body,
            u32::try_from(payloads[index - 1].len()).expect("fixture value fits u32") + 4,
        );
        push_u32(&mut body, discriminators[index]);
        body.extend_from_slice(&payloads[index]);
    }
    body.extend_from_slice(&[0x77; 16]);
    body
}

/// One segment's bulk stream; record `n` selects type index `n` through its
/// paged selector `0x100 + n`.
fn bulk_stream_fixture(payloads: &[&[u8]], method: u8) -> Vec<u8> {
    bulk_stream_fixture_at_version(payloads, method, 18)
}

fn bulk_stream_fixture_at_version(payloads: &[&[u8]], method: u8, version: u8) -> Vec<u8> {
    let selectors = (0..payloads.len())
        .map(|index| 0x100 + u32::try_from(index).expect("fixture value fits u32"))
        .collect::<Vec<_>>();
    bulk_stream_fixture_with_selectors(payloads, &selectors, method, version)
}

/// One segment's bulk stream whose record `n` stores selector `selectors[n]`.
fn bulk_stream_fixture_with_selectors(
    payloads: &[&[u8]],
    selectors: &[u32],
    method: u8,
    version: u8,
) -> Vec<u8> {
    let mut expanded = Vec::new();
    for (selector, payload) in selectors.iter().zip(payloads) {
        push_u32(&mut expanded, *selector);
        expanded.extend_from_slice(payload);
        push_u32(
            &mut expanded,
            u32::try_from(payload.len()).expect("fixture value fits u32"),
        );
        if version > 18 {
            expanded.push(0);
        }
    }
    expanded.extend_from_slice(&u32::MAX.to_le_bytes());
    let mut bytes = vec![0x3c; 16];
    bytes.extend_from_slice(&[4, method]);
    bytes.extend_from_slice(&super::rse_compression::encoded(method, &expanded));
    bytes
}

/// The `ASM BinaryFile4` stream the primary envelope carries by default.
fn asm_kernel_stream() -> Vec<u8> {
    let mut kernel = b"ASM BinaryFile4".to_vec();
    kernel.extend_from_slice(&700_u32.to_le_bytes());
    kernel.extend_from_slice(&[0_u8; 12]);
    kernel_trailer(&mut kernel, "synthetic ASM");
    kernel
}

pub(crate) fn empty_asm_history_kernel_stream() -> Vec<u8> {
    let mut kernel = b"ASM BinaryFile4".to_vec();
    for value in [22_000_u32, 1, 1, 1] {
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel_trailer(&mut kernel, "synthetic ASM");
    kernel.extend_from_slice(&[0x0d, 9]);
    kernel.extend_from_slice(b"asmheader");
    kernel.push(0x11);
    for (tag, name) in [
        (0x0e, "Begin"),
        (0x0e, "of"),
        (0x0e, "ASM"),
        (0x0e, "History"),
        (0x0d, "Data"),
    ] {
        kernel.push(tag);
        kernel.push(u8::try_from(name.len()).expect("fixture identifier length"));
        kernel.extend_from_slice(name.as_bytes());
    }
    kernel.extend_from_slice(&[0x0d, 14]);
    kernel.extend_from_slice(b"history_stream");
    for value in [2_i32, 2, 0, 1] {
        kernel.push(0x04);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    for value in [-1_i32, 0, 0, -1] {
        kernel.push(0x0c);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel.push(0x11);
    kernel.extend_from_slice(&[0x0d, 11]);
    kernel.extend_from_slice(b"delta_state");
    for value in [2_i32, 1, 0] {
        kernel.push(0x04);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    for value in [-1_i32, -1, 0, -1, 0] {
        kernel.push(0x0c);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel.push(0x0b);
    for value in [0_i32, 0] {
        kernel.push(0x04);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel.push(0x11);
    for (tag, name) in [
        (0x0e, "End"),
        (0x0e, "of"),
        (0x0e, "ASM"),
        (0x0e, "History"),
        (0x0d, "Section"),
        (0x0e, "End"),
        (0x0e, "of"),
        (0x0e, "ASM"),
        (0x0d, "data"),
    ] {
        kernel.push(tag);
        kernel.push(u8::try_from(name.len()).expect("fixture identifier length"));
        kernel.extend_from_slice(name.as_bytes());
    }
    kernel
}

/// An `ACIS BinaryFile` stream at one save format, for the band tests.
pub(crate) fn acis_kernel_stream(save_format_version: u32) -> Vec<u8> {
    let mut kernel = b"ACIS BinaryFile".to_vec();
    for value in [save_format_version, 0, 0, 0] {
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel_trailer(&mut kernel, "synthetic ACIS");
    kernel
}

/// An `ACIS BinaryFile` stream at one save format carrying one loopless closed
/// sphere face.
///
/// The record-bearing counterpart of [`acis_kernel_stream`]: a band test on an
/// empty stream proves only the label, so the recovery tests need a carrier
/// whose records decode into geometry. The binary unit is centimetres, so the
/// 2.5 stored here is a 25 mm radius in the model.
pub(crate) fn acis_sphere_kernel_stream(save_format_version: u32) -> Vec<u8> {
    acis_sphere_kernel_stream_with_body_key(save_format_version, -1)
}

pub(crate) fn acis_sphere_kernel_stream_with_body_key(
    save_format_version: u32,
    body_key: i32,
) -> Vec<u8> {
    let mut kernel = b"ACIS BinaryFile".to_vec();
    for value in [save_format_version, 0, 2, 2] {
        kernel.extend_from_slice(&value.to_le_bytes());
    }
    kernel_trailer(&mut kernel, "synthetic ACIS");
    append_sphere_records(&mut kernel, body_key);
    kernel
}

/// The six SAB records of the sphere body, at four-byte reference width.
fn append_sphere_records(bytes: &mut Vec<u8>, body_key: i32) {
    fn ident(bytes: &mut Vec<u8>, tag: u8, name: &str) {
        bytes.push(tag);
        bytes.push(u8::try_from(name.len()).expect("fixture value fits u8"));
        bytes.extend_from_slice(name.as_bytes());
    }
    fn reference(bytes: &mut Vec<u8>, value: i32) {
        bytes.push(0x0c);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn long(bytes: &mut Vec<u8>, value: i32) {
        bytes.push(0x04);
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    // asmheader (index 0)
    ident(bytes, 0x0d, "asmheader");
    reference(bytes, -1);
    long(bytes, -1);
    bytes.extend_from_slice(&[0x07, 13]);
    bytes.extend_from_slice(b"232.4.0.65535");
    bytes.push(0x11);
    // body (1) -> lump 2
    ident(bytes, 0x0d, "body");
    reference(bytes, -1);
    long(bytes, body_key);
    for value in [-1, 2, -1, -1] {
        reference(bytes, value);
    }
    bytes.push(0x11);
    // lump (2) -> shell 3, owner 1
    ident(bytes, 0x0d, "lump");
    reference(bytes, -1);
    long(bytes, -1);
    for value in [-1, -1, 3, 1] {
        reference(bytes, value);
    }
    bytes.push(0x11);
    // shell (3) -> face 4, owner 2
    ident(bytes, 0x0d, "shell");
    reference(bytes, -1);
    long(bytes, -1);
    for value in [-1, -1, -1, 4, -1, 2] {
        reference(bytes, value);
    }
    bytes.push(0x11);
    // face (4) -> shell 3, surface 5, loopless
    ident(bytes, 0x0d, "face");
    reference(bytes, -1);
    long(bytes, -1);
    for value in [-1, -1, -1, 3, -1, 5] {
        reference(bytes, value);
    }
    bytes.extend_from_slice(&[0x0b, 0x0b, 0x11]);
    // sphere-surface (5): centre, radius 2.5 cm, two axes, uv sense, bounds
    ident(bytes, 0x0e, "sphere");
    ident(bytes, 0x0d, "surface");
    reference(bytes, -1);
    long(bytes, -1);
    reference(bytes, -1);
    bytes.push(0x13);
    for value in [0.0_f64, 0.0, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0x06);
    bytes.extend_from_slice(&2.5_f64.to_le_bytes());
    for triple in [[1.0_f64, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        bytes.push(0x14);
        for value in triple {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0x0b; 5]);
    bytes.push(0x11);
}

/// The product strings and the scale/tolerance triple both headers end with.
fn kernel_trailer(kernel: &mut Vec<u8>, product: &str) {
    for value in ["Inventor", product, "2000-01-01"] {
        kernel.push(0x07);
        kernel.push(u8::try_from(value.len()).expect("fixture value fits u8"));
        kernel.extend_from_slice(value.as_bytes());
    }
    for value in [1.0_f64, 1.0e-6, 1.0e-10] {
        kernel.push(0x06);
        kernel.extend_from_slice(&value.to_le_bytes());
    }
}

fn kernel_carrier_fixture(kernel: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(kernel);
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&6_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes
}

#[allow(clippy::too_many_arguments)]
fn directory_node(
    directory: &mut [u8],
    index: usize,
    name: &str,
    object_type: u8,
    left: u32,
    right: u32,
    child: u32,
    start_sector: u32,
    size: u64,
) {
    let entry = &mut directory[index * 128..(index + 1) * 128];
    let encoded = name.encode_utf16().collect::<Vec<_>>();
    for (offset, unit) in encoded.iter().enumerate() {
        put_u16(entry, offset * 2, *unit);
    }
    put_u16(
        entry,
        64,
        u16::try_from((encoded.len() + 1) * 2).expect("fixture value fits u16"),
    );
    entry[66] = object_type;
    entry[67] = 1;
    put_u32(entry, 68, left);
    put_u32(entry, 72, right);
    put_u32(entry, 76, child);
    put_u32(entry, 116, start_sector);
    entry[120..128].copy_from_slice(&size.to_le_bytes());
}

fn push_counted_section(bytes: &mut Vec<u8>, values: &[u32], item_size: usize) {
    push_u32(
        bytes,
        u32::try_from(values.len()).expect("fixture value fits u32"),
    );
    for value in values {
        push_u32(bytes, *value);
        bytes.resize(bytes.len() + item_size - 4, 0);
    }
    push_u32(
        bytes,
        u32::try_from(4 + values.len() * item_size).expect("fixture value fits u32"),
    );
}

/// Append an eight-byte version stamp carrying `major` in its third byte.
pub(crate) fn push_version(bytes: &mut Vec<u8>, major: u8) {
    bytes.extend_from_slice(&[1, 2, major, 4, 5, 6, 7, 8]);
}

/// Append a little-endian `u16`.
pub(crate) fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Append a little-endian `u32`.
pub(crate) fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Build a `PmDc` entity content header for `index`.
pub(crate) fn content(index: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&index.to_le_bytes()[..2]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x0002_0200u32.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0003u32.to_le_bytes());
    bytes.extend_from_slice(&index.to_le_bytes());
    bytes
}

/// Build a `PmDc` content header for `index` in segment major `version`,
/// ending with `stamps`.
pub(crate) fn content_at(index: u32, version: u8, stamps: &[i32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&index.to_le_bytes()[..2]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x0002_0200u32.to_le_bytes());
    if version >= 28 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    bytes.extend_from_slice(&0x8000_0003u32.to_le_bytes());
    bytes.extend_from_slice(&index.to_le_bytes());
    for stamp in stamps {
        bytes.extend_from_slice(&stamp.to_le_bytes());
    }
    bytes
}

/// [`content_at`] with the stamps of segment major `version`: none up to 22,
/// `-1` at 23, then `-1` and `last`.
pub(crate) fn stamped_content(index: u32, version: u8, last: i32) -> Vec<u8> {
    let stamps = [-1, last];
    let stored = match version {
        15..=22 => 0,
        23 => 1,
        _ => 2,
    };
    content_at(index, version, &stamps[..stored])
}

/// Run `parser` over `bytes` in a default-policy decode context.
pub(crate) fn parse<T>(bytes: &[u8], parser: impl FnOnce(&DecodeContext<'_>, View<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, source) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("view");
    parser(&ctx, source)
}

/// Asserts that `rejects` holds for `bytes` with one byte more and with one
/// byte less.
#[track_caller]
pub(crate) fn assert_rejects_other_lengths(
    mut bytes: Vec<u8>,
    rejects: impl Fn(&DecodeContext<'_>, View<'_>) -> bool,
) {
    bytes.push(0);
    assert!(parse(&bytes, &rejects), "one byte more");
    bytes.truncate(bytes.len() - 2);
    assert!(parse(&bytes, &rejects), "one byte less");
}
