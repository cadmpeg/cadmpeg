// SPDX-License-Identifier: Apache-2.0
//! Synthetic integration tests for Alibre Design `.AD_DRW` drawing detection,
//! inspection, metadata and drawing-record decoding, explicit losses, and OLE2
//! compound-file disambiguation against `.AD_PRT`, `.AD_ASM`, and other CAD
//! compound containers.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, InspectOptions,
};
use cadmpeg_core::dialect::Admission;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::report::Severity;
use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::decode::primary_dialect;
use cadmpeg_test_support::losses::loss_kinds;

use crate::integration_tests::assembly::ASM_TWO;
use crate::integration_tests::BOX;
use crate::loss::AlibreLossCode;
use crate::AlibreCodec;

const CFB_SECTOR: usize = 512;
const CFB_MINI_SECTOR: usize = 64;
const CFB_MINI_CUTOFF: usize = 4096;
const CFB_FREE: u32 = 0xffff_ffff;
const CFB_END: u32 = 0xffff_fffe;
const CFB_FAT: u32 = 0xffff_fffd;

const DRW_GUID: &str = "11223344-5566-4777-8888-99AABBCCDDEE";
const PART_GUID: &str = "58F88938-2D66-43CA-BFF8-892C49CE60A9";
const ASM_GUID: &str = "E0C65765-C804-49D5-BFE7-0F8BF928B47C";
const NIL_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// Compares two MS-CFB directory entry names in canonical case-insensitive
/// UTF-16 length-first order.
fn cfb_name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let fold = |unit: &u16| {
        char::from_u32(u32::from(*unit))
            .and_then(|ch| u16::try_from(u32::from(ch.to_ascii_uppercase())).ok())
            .unwrap_or(*unit)
    };
    let ua: Vec<u16> = a.encode_utf16().collect();
    let ub: Vec<u16> = b.encode_utf16().collect();
    ua.len()
        .cmp(&ub.len())
        .then_with(|| ua.iter().map(fold).cmp(ub.iter().map(fold)))
}

#[derive(Clone)]
struct CfbNode {
    name: String,
    object_type: u8,
    left: u32,
    right: u32,
    child: u32,
    color: u8,
    clsid: [u8; 16],
    start: u32,
    size: u64,
}

fn link_balanced_bst(
    nodes: &mut [CfbNode],
    indices: &[usize],
    depth: usize,
    red_depth: usize,
) -> u32 {
    if indices.is_empty() {
        return CFB_FREE;
    }
    let mid = indices.len() / 2;
    let node_idx = indices[mid];
    let left = link_balanced_bst(nodes, &indices[..mid], depth + 1, red_depth);
    let right = link_balanced_bst(nodes, &indices[mid + 1..], depth + 1, red_depth);
    nodes[node_idx].left = left;
    nodes[node_idx].right = right;
    nodes[node_idx].color = u8::from(depth != red_depth);
    u32::try_from(node_idx).expect("directory index fits u32")
}

fn bst_max_depth(len: usize) -> usize {
    if len <= 1 {
        0
    } else {
        1 + bst_max_depth(len / 2).max(bst_max_depth(len - 1 - len / 2))
    }
}

fn write_cfb_dir_entry(dir: &mut [u8], index: usize, node: &CfbNode) {
    let entry = &mut dir[index * 128..(index + 1) * 128];
    let units: Vec<u16> = node.name.encode_utf16().collect();
    assert!(
        units.len() < 32,
        "CFB directory name too long: {}",
        node.name
    );
    for (i, unit) in units.iter().enumerate() {
        put_u16(entry, i * 2, *unit);
    }
    put_u16(entry, 64, u16::try_from((units.len() + 1) * 2).unwrap());
    entry[66] = node.object_type;
    entry[67] = node.color;
    put_u32(entry, 68, node.left);
    put_u32(entry, 72, node.right);
    put_u32(entry, 76, node.child);
    entry[80..96].copy_from_slice(&node.clsid);
    put_u32(entry, 116, node.start);
    entry[120..128].copy_from_slice(&node.size.to_le_bytes());
}

type CfbStream<'a> = (&'a str, &'a [u8]);

/// Builds a canonical MS-CFB v3 container with flat root streams and optional
/// child storages (`(storage_name, &[stream_name])`).
fn build_cfb(
    root_clsid: [u8; 16],
    root_streams: &[CfbStream<'_>],
    storages: &[(&str, &[CfbStream<'_>])],
) -> Vec<u8> {
    let mut mini_data: Vec<u8> = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    let mut regular_sectors: Vec<Vec<u8>> = Vec::new();
    let mut regular_fat_chains: Vec<(usize, usize)> = Vec::new();

    let mut alloc_stream = |payload: &[u8]| -> (u32, u64) {
        let size = u64::try_from(payload.len()).unwrap();
        if payload.is_empty() {
            return (CFB_END, 0);
        }
        if payload.len() < CFB_MINI_CUTOFF {
            let start = u32::try_from(mini_fat.len()).unwrap();
            let count = payload.len().div_ceil(CFB_MINI_SECTOR);
            for i in 0..count {
                let mut block = [0_u8; CFB_MINI_SECTOR];
                let from = i * CFB_MINI_SECTOR;
                let to = (from + CFB_MINI_SECTOR).min(payload.len());
                block[..to - from].copy_from_slice(&payload[from..to]);
                mini_data.extend_from_slice(&block);
                let next = if i + 1 == count {
                    CFB_END
                } else {
                    start + u32::try_from(i + 1).unwrap()
                };
                mini_fat.push(next);
            }
            (start, size)
        } else {
            let start_idx = regular_sectors.len();
            let count = payload.len().div_ceil(CFB_SECTOR);
            for i in 0..count {
                let mut block = vec![0_u8; CFB_SECTOR];
                let from = i * CFB_SECTOR;
                let to = (from + CFB_SECTOR).min(payload.len());
                block[..to - from].copy_from_slice(&payload[from..to]);
                regular_sectors.push(block);
            }
            regular_fat_chains.push((start_idx, count));
            (u32::try_from(start_idx).unwrap(), size)
        }
    };

    let mut nodes: Vec<CfbNode> = vec![CfbNode {
        name: "Root Entry".to_owned(),
        object_type: 5,
        left: CFB_FREE,
        right: CFB_FREE,
        child: CFB_FREE,
        color: 1,
        clsid: root_clsid,
        start: CFB_END,
        size: 0,
    }];

    let mut top_indices: Vec<usize> = Vec::new();
    for (name, payload) in root_streams {
        let (start, size) = alloc_stream(payload);
        let idx = nodes.len();
        nodes.push(CfbNode {
            name: (*name).to_owned(),
            object_type: 2,
            left: CFB_FREE,
            right: CFB_FREE,
            child: CFB_FREE,
            color: 1,
            clsid: [0; 16],
            start,
            size,
        });
        top_indices.push(idx);
    }

    for (storage_name, children) in storages {
        let storage_idx = nodes.len();
        nodes.push(CfbNode {
            name: (*storage_name).to_owned(),
            object_type: 1,
            left: CFB_FREE,
            right: CFB_FREE,
            child: CFB_FREE,
            color: 1,
            clsid: [0; 16],
            start: 0,
            size: 0,
        });
        let mut child_indices = Vec::new();
        for (child_name, payload) in *children {
            let (start, size) = alloc_stream(payload);
            let idx = nodes.len();
            nodes.push(CfbNode {
                name: (*child_name).to_owned(),
                object_type: 2,
                left: CFB_FREE,
                right: CFB_FREE,
                child: CFB_FREE,
                color: 1,
                clsid: [0; 16],
                start,
                size,
            });
            child_indices.push(idx);
        }
        child_indices.sort_by(|a, b| cfb_name_cmp(&nodes[*a].name, &nodes[*b].name));
        let red_depth = bst_max_depth(child_indices.len()).max(1);
        nodes[storage_idx].child = link_balanced_bst(&mut nodes, &child_indices, 0, red_depth);
        top_indices.push(storage_idx);
    }

    top_indices.sort_by(|a, b| cfb_name_cmp(&nodes[*a].name, &nodes[*b].name));
    let top_red_depth = bst_max_depth(top_indices.len()).max(1);
    nodes[0].child = link_balanced_bst(&mut nodes, &top_indices, 0, top_red_depth);

    // Sector layout:
    //   [0..dir_sectors): directory
    //   [dir_sectors..dir_sectors + reg_sectors): regular streams
    //   [mini_start..mini_start + mini_sectors): mini-stream (if any)
    //   [mini_fat_sector]: mini-FAT (if any)
    //   [fat_sector]: single FAT sector (supports up to 128 sectors = 64 KiB)
    let dir_sectors = nodes.len().div_ceil(4);
    let reg_base = dir_sectors;
    for node in &mut nodes[1..] {
        if node.object_type == 2 && node.size >= u64::try_from(CFB_MINI_CUTOFF).unwrap() {
            node.start += u32::try_from(reg_base).unwrap();
        }
    }

    let mini_base = reg_base + regular_sectors.len();
    let mini_sectors = mini_data.len().div_ceil(CFB_SECTOR);
    if mini_sectors > 0 {
        nodes[0].start = u32::try_from(mini_base).unwrap();
        nodes[0].size = u64::try_from(mini_data.len()).unwrap();
    }
    let mini_fat_sector = if mini_sectors > 0 {
        Some(mini_base + mini_sectors)
    } else {
        None
    };
    let fat_sector = mini_base + mini_sectors + usize::from(mini_fat_sector.is_some());
    assert!(fat_sector < 128, "synthetic CFB exceeds one FAT sector");

    let mut file = vec![0_u8; (fat_sector + 2) * CFB_SECTOR];
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, u32::try_from(CFB_MINI_CUTOFF).unwrap());
    put_u32(
        &mut file,
        60,
        mini_fat_sector.map_or(CFB_END, |s| u32::try_from(s).unwrap()),
    );
    put_u32(&mut file, 64, u32::from(mini_fat_sector.is_some()));
    put_u32(&mut file, 68, CFB_END);
    put_u32(&mut file, 72, 0);
    for i in 0..109 {
        put_u32(&mut file, 76 + i * 4, CFB_FREE);
    }
    put_u32(&mut file, 76, u32::try_from(fat_sector).unwrap());

    // Directory
    let dir_bytes = &mut file[CFB_SECTOR..(dir_sectors + 1) * CFB_SECTOR];
    for entry in dir_bytes.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    for (i, node) in nodes.iter().enumerate() {
        write_cfb_dir_entry(dir_bytes, i, node);
    }

    // Regular stream sectors
    for (i, sector) in regular_sectors.iter().enumerate() {
        let start = (reg_base + i + 1) * CFB_SECTOR;
        file[start..start + CFB_SECTOR].copy_from_slice(sector);
    }

    // Mini-stream sectors
    if mini_sectors > 0 {
        let start = (mini_base + 1) * CFB_SECTOR;
        file[start..start + mini_data.len()].copy_from_slice(&mini_data);
    }

    // Mini-FAT sector
    if let Some(mf_sec) = mini_fat_sector {
        let mf_slice = &mut file[(mf_sec + 1) * CFB_SECTOR..(mf_sec + 2) * CFB_SECTOR];
        mf_slice.fill(0xff);
        for (i, entry) in mini_fat.iter().enumerate() {
            put_u32(mf_slice, i * 4, *entry);
        }
    }

    // FAT sector
    let fat_slice = &mut file[(fat_sector + 1) * CFB_SECTOR..(fat_sector + 2) * CFB_SECTOR];
    fat_slice.fill(0xff);
    for i in 0..dir_sectors {
        let next = if i + 1 == dir_sectors {
            CFB_END
        } else {
            u32::try_from(i + 1).unwrap()
        };
        put_u32(fat_slice, i * 4, next);
    }
    for (start_idx, count) in regular_fat_chains {
        for i in 0..count {
            let sec = reg_base + start_idx + i;
            let next = if i + 1 == count {
                CFB_END
            } else {
                u32::try_from(sec + 1).unwrap()
            };
            put_u32(fat_slice, sec * 4, next);
        }
    }
    for i in 0..mini_sectors {
        let sec = mini_base + i;
        let next = if i + 1 == mini_sectors {
            CFB_END
        } else {
            u32::try_from(sec + 1).unwrap()
        };
        put_u32(fat_slice, sec * 4, next);
    }
    if let Some(mf_sec) = mini_fat_sector {
        put_u32(fat_slice, mf_sec * 4, CFB_END);
    }
    put_u32(fat_slice, fat_sector * 4, CFB_FAT);
    file
}

fn framed_be16(text: &str) -> Vec<u8> {
    let mut out = u16::try_from(text.len()).unwrap().to_be_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    out
}

fn version_stream(path: &str, guid: &str, kind: i64) -> Vec<u8> {
    let text = format!(
        "<Repository Guid=\"{NIL_GUID}\" Name=\"C\" V3Name=\"\" Type=\"File\"/>:{path}|{guid}||{kind}|1"
    );
    framed_be16(&text)
}

fn constituent_record(path: &str, guid: &str, kind: i64) -> Vec<u8> {
    let first = format!(
        "<Repository Guid=\"{NIL_GUID}\" Name=\"C\" V3Name=\"\" Type=\"File\"/>:{path}|{guid}||{kind}|1"
    );
    let second = format!(
        "<Repository Guid=\"{NIL_GUID}\" Name=\"C\" V3Name=\"\" Type=\"File\"/>:{path}|{guid}||{kind}||||1"
    );
    framed_be16(&format!("{first}:?/{second}"))
}

fn push_prop_str(out: &mut Vec<u8>, key: &str, flags: i32, values: &[&str]) {
    out.extend(framed_be16(key));
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&20_i32.to_le_bytes());
    out.extend_from_slice(&i32::try_from(values.len()).unwrap().to_le_bytes());
    for value in values {
        out.extend(framed_be16(value));
    }
}

fn push_prop_int(out: &mut Vec<u8>, key: &str, flags: i32, value: i32) {
    out.extend(framed_be16(key));
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&10_i32.to_le_bytes());
    out.extend_from_slice(&1_i32.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

fn sample_drawing_prop_data() -> Vec<u8> {
    let mut out = Vec::new();
    push_prop_str(&mut out, "TotalSize", 0, &["2048"]);
    push_prop_str(&mut out, "TransferSize", 0, &["2048"]);
    push_prop_str(&mut out, "Creation_Time", 0, &["12 Mar 2026 10:00:00 GMT"]);
    push_prop_str(&mut out, "Creation_Author", 0, &["alibre-engineer"]);
    push_prop_str(&mut out, "Version_Comment", 0, &["Rev B release"]);
    push_prop_str(&mut out, "name", 1, &["Bracket Drawing"]);
    push_prop_str(&mut out, "number", 1, &["DRW-100"]);
    push_prop_str(&mut out, "description", 1, &["Mounting bracket 2D drawing"]);
    push_prop_str(&mut out, "Revision", 1, &["B"]);
    push_prop_int(&mut out, "subType", 1, 3);
    push_prop_str(&mut out, "__MinorVersionNumber", 1, &["2"]);
    push_prop_str(
        &mut out,
        "stepFileVersion",
        1,
        &["PRODUCTVERSION 28,1,1,28227"],
    );
    out
}

const SAMPLE_DRAWING_STEP: &str = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Alibre Design Drawing'),'2;1');
FILE_NAME('bracket.AD_DRW','2026-03-12T10:00:00',(''),(''),'','','');
FILE_SCHEMA(('ALIBRE_SCHEMA'));
ENDSEC;
DATA;
#1=SCHEMAVERSION('PRODUCTVERSION 28,1,1,28227');
#2=PRODUCT('','Bracket Drawing','',());
#3=PROFILE((#4,#5,#6,#7));
#4=STRINGVALUEPAIR('name','Bracket Drawing');
#5=STRINGVALUEPAIR('number','DRW-100');
#6=STRINGVALUEPAIR('description','Mounting bracket 2D drawing');
#7=STRINGVALUEPAIR('revision','B');
#8=MEASUREMENTSEGMENTFORMAT(0,0,0,0,0,0,'mm',0,0,0,1.,0,0);
#9=MEASUREMENTFORMAT((#8));
#10=MEASUREMENTFORMATPAIR('Distance Format',#9);
#11=DRAWINGTEMPLATE('ANSI_B_Template',43.18,27.94);
#12=DRAWINGSHEET('Sheet<1>',43.18,27.94,#11);
#13=DRAWINGSHEET('Sheet<2>',29.7,21.0,$);
#14=STANDARDVIEW('Front',#12);
#15=PROJECTEDVIEW('Top',#12);
#16=SECTIONVIEW('Section A-A',#13);
#17=LINEARDIMENSION('Dim1',#14);
#18=DIAMETERDIMENSION('Dim2',#14);
#19=DRAWINGNOTE('All edges break 0.5 mm',#12);
#20=BOMTABLE('Parts List',#13);
#21=REPOSITORYVERSIONREFERENCE(1,'C','/work/bracket_part','58F88938-2D66-43CA-BFF8-892C49CE60A9','','',1,1,$);
#22=REPOSITORYVERSIONREFERENCE(1,'C','/work/bracket_asm','E0C65765-C804-49D5-BFE7-0F8BF928B47C','','',2,1,$);
#23=DESIGNDRAWING('Bracket Drawing',#2,(#12,#13));
ENDSEC;
END-ISO-10303-21;
";

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = AlibreCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn a_drawing_counts_the_constituents_of_a_stream_where_none_reads() {
    let bytes = build_cfb(
        [0; 16],
        &[
            ("STEP_DATA", SAMPLE_DRAWING_STEP.as_bytes()),
            ("CONSTITUENTS", &framed_be16("no reference")),
        ],
        &[],
    );
    let result = AlibreCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let unread = crate::loss::AlibreLossCode::DrawingStreamUnread.kind();
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == unread)
            .count(),
        1
    );
}

#[test]
fn ad_drw_with_step_prop_version_and_constituents_inspects_and_decodes_cleanly() {
    let version = version_stream("/work/bracket_drw", DRW_GUID, 3);
    let props = sample_drawing_prop_data();
    let mut constituents = constituent_record("/work/bracket_part", PART_GUID, 1);
    constituents.extend(constituent_record("/work/bracket_asm", ASM_GUID, 2));
    let global_cache = [0_u8; 20];

    let bytes = build_cfb(
        [0; 16],
        &[
            ("STEP_DATA", SAMPLE_DRAWING_STEP.as_bytes()),
            ("VERSION", &version),
            ("PROP_DATA", &props),
            ("CONSTITUENTS", &constituents),
            ("GLOBAL_PARAMETER_DATA_CACHE", &global_cache),
        ],
        &[],
    );

    assert_eq!(detect_bytes(&bytes), Confidence::High);

    let summary = AlibreCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.format(), "alibre");
    assert_eq!(summary.container_kind.as_str(), "cfb");
    let dialects = summary.dialects().unwrap();
    assert_eq!(dialects.primary().dialect().as_str(), "alibre:ad-drw");
    assert_eq!(dialects.primary().admission(), &Admission::Admitted);
    assert_eq!(dialects.iter().count(), 1);
    assert!(summary.losses.is_empty(), "{:?}", summary.losses);
    assert!(
        summary
            .notes
            .iter()
            .any(|note| note.contains("2 sheet(s)") && note.contains("3 view(s)")),
        "{:?}",
        summary.notes
    );

    let result = AlibreCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(primary_dialect(&result), "alibre:ad-drw");
    assert!(!result.report().geometry_transferred());

    let validation = validate_neutral(result.ir()).unwrap();
    let severe: Vec<_> = validation
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Warning)
        .collect();
    assert!(severe.is_empty(), "validation findings: {severe:?}");

    let source = result.ir().source.as_ref().expect("source metadata");
    let attr = |key: &str| {
        source
            .attributes
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(attr("alibre_document_kind"), Some("drawing"));
    assert_eq!(attr("product_version"), Some("PRODUCTVERSION 28,1,1,28227"));
    assert_eq!(attr("drawing_title"), Some("Bracket Drawing"));
    assert_eq!(attr("drawing_number"), Some("DRW-100"));
    assert_eq!(attr("drawing_revision"), Some("B"));
    assert_eq!(attr("drawing_sheet_count"), Some("2"));
    assert_eq!(attr("drawing_view_count"), Some("3"));
    assert_eq!(attr("drawing_dimension_count"), Some("2"));
    assert_eq!(attr("drawing_annotation_count"), Some("2"));
    assert_eq!(attr("drawing_referenced_model_count"), Some("2"));
    assert_eq!(attr("creation_author"), Some("alibre-engineer"));
    assert_eq!(attr("version_comment"), Some("Rev B release"));

    // Verify drawing records: 1 template, 2 sheets, 1 set.
    let drawings = &result.ir().model.drawings;
    assert_eq!(drawings.len(), 4);
    let template = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Template(t) => Some((d, t)),
            _ => None,
        })
        .expect("template");
    assert_eq!(template.0.name.as_deref(), Some("ANSI_B_Template"));
    let t_size = template.1.size.as_ref().expect("template size");
    assert!((t_size.width.get() - 431.8).abs() < 1e-6);
    assert!((t_size.height.get() - 279.4).abs() < 1e-6);

    let sheets: Vec<_> = drawings
        .iter()
        .filter_map(|d| match &d.definition {
            DrawingDefinition::Sheet(s) => Some((d, s)),
            _ => None,
        })
        .collect();
    assert_eq!(sheets.len(), 2);
    // Sheet<1> references sized template => own size must be None per neutral rule.
    assert_eq!(sheets[0].0.name.as_deref(), Some("Sheet<1>"));
    assert!(sheets[0].1.template.is_some());
    assert!(sheets[0].1.size.is_none());
    // Sheet<2> has no template => carries own size (297 x 210 mm).
    assert_eq!(sheets[1].0.name.as_deref(), Some("Sheet<2>"));
    assert!(sheets[1].1.template.is_none());
    let s2_size = sheets[1].1.size.as_ref().expect("sheet 2 size");
    assert!((s2_size.width.get() - 297.0).abs() < 1e-6);
    assert!((s2_size.height.get() - 210.0).abs() < 1e-6);

    let set = drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(s) => Some(s),
            _ => None,
        })
        .expect("drawing set");
    assert_eq!(set.sheets.len(), 2);
    assert_eq!(
        set.number.as_ref().map(NonBlankString::as_str),
        Some("DRW-100")
    );
    assert_eq!(set.revision.as_ref().map(NonBlankString::as_str), Some("B"));

    // Verify root definition + 2 deduplicated external model definitions.
    let defs = &result.ir().model.product_definitions;
    assert_eq!(defs.len(), 3);
    let root = defs
        .iter()
        .find(|d| matches!(d.storage, Storage::File { source: None, .. }))
        .expect("root product definition");
    let Storage::File { document, .. } = &root.storage else {
        panic!("expected File storage on root definition");
    };
    assert_eq!(
        document.document_id.as_ref().map(NonBlankString::as_str),
        Some(DRW_GUID)
    );
    assert_eq!(root.source_name.as_deref(), Some("Bracket Drawing"));
    assert_eq!(root.part_number.as_deref(), Some("DRW-100"));
    assert_eq!(
        root.description.as_deref(),
        Some("Mounting bracket 2D drawing")
    );
    let externals: Vec<_> = defs
        .iter()
        .filter(|d| matches!(d.storage, Storage::External(_)))
        .collect();
    assert_eq!(externals.len(), 2);
    assert_eq!(externals[0].kind, Some(ProductDefinitionKind::Part));
    assert_eq!(externals[1].kind, Some(ProductDefinitionKind::Assembly));

    // Verify explicit typed losses and no spurious undecoded-streams loss.
    let kinds = loss_kinds(&result);
    assert!(kinds.contains(&AlibreLossCode::DrawingSheetsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingViewsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingDimensionsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingAnnotationsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingModelsExternal.kind()));
    assert!(
        !kinds.contains(&AlibreLossCode::SourceStreamsUndecoded.kind()),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn ad_drw_with_dedicated_drawing_stream_reports_binary_stream_and_metadata() {
    let version = version_stream("/work/plate_drw", DRW_GUID, 3);
    let props = sample_drawing_prop_data();
    let drawing_payload = b"ALIBRE_DRAWING_BINARY_PAYLOAD_V1";

    let bytes = build_cfb(
        [0; 16],
        &[
            ("DRAWING_DATA", drawing_payload),
            ("VERSION", &version),
            ("PROP_DATA", &props),
        ],
        &[],
    );

    assert_eq!(detect_bytes(&bytes), Confidence::High);

    let summary = AlibreCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .unwrap();
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "alibre:ad-drw"
    );
    let drw_entry = summary
        .entries
        .iter()
        .find(|e| e.name == "DRAWING_DATA")
        .expect("DRAWING_DATA entry");
    assert_eq!(drw_entry.role.as_str(), "document");

    let result = AlibreCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(primary_dialect(&result), "alibre:ad-drw");
    let validation = validate_neutral(result.ir()).unwrap();
    assert!(validation
        .findings
        .iter()
        .all(|f| f.severity < Severity::Warning));

    let kinds = loss_kinds(&result);
    assert!(kinds.contains(&AlibreLossCode::DrawingSheetsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingViewsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingDimensionsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingAnnotationsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::SourceStreamsUndecoded.kind()));
}

#[test]
fn ad_drw_standalone_without_constituents_and_container_only_decode() {
    let version = version_stream("/work/standalone_drw", DRW_GUID, 3);
    let props = sample_drawing_prop_data();
    let bytes = build_cfb(
        [0; 16],
        &[
            ("STEP_DATA", SAMPLE_DRAWING_STEP.as_bytes()),
            ("VERSION", &version),
            ("PROP_DATA", &props),
        ],
        &[],
    );

    assert_eq!(detect_bytes(&bytes), Confidence::High);

    let container_only = AlibreCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDemand::at(DecodeDepth::Container),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_eq!(primary_dialect(&container_only), "alibre:ad-drw");
    assert!(container_only.ir().model.drawings.is_empty());
    assert!(container_only.ir().model.product_definitions.is_empty());

    // Also test PROP_DATA subType=3 without VERSION or CONSTITUENTS.
    let prop_only_drw = build_cfb(
        [0; 16],
        &[
            (
                "STEP_DATA",
                b"ISO-10303-21;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
            ),
            ("PROP_DATA", &props),
        ],
        &[],
    );
    assert_eq!(detect_bytes(&prop_only_drw), Confidence::High);
    let decoded = AlibreCodec
        .decode(&mut Cursor::new(&prop_only_drw), &DecodeOptions::default())
        .unwrap();
    assert_eq!(primary_dialect(&decoded), "alibre:ad-drw");
}

#[test]
fn ad_drw_with_malformed_step_data_records_drawing_stream_unread() {
    let version = version_stream("/work/corrupt_drw", DRW_GUID, 3);
    let bytes = build_cfb(
        [0; 16],
        &[
            ("STEP_DATA", b"not valid part 21 without endsec"),
            ("VERSION", &version),
        ],
        &[],
    );

    assert_eq!(detect_bytes(&bytes), Confidence::High);
    let result = AlibreCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(primary_dialect(&result), "alibre:ad-drw");
    let kinds = loss_kinds(&result);
    assert!(kinds.contains(&AlibreLossCode::DrawingStreamUnread.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingSheetsNotTransferred.kind()));
    assert!(kinds.contains(&AlibreLossCode::DrawingViewsNotTransferred.kind()));
}

#[test]
fn ad_prt_and_ad_asm_classifications_remain_unchanged() {
    assert_eq!(detect_bytes(BOX), Confidence::High);
    let box_summary = AlibreCodec
        .inspect(&mut Cursor::new(BOX), &InspectOptions::default())
        .unwrap();
    assert_eq!(
        box_summary.dialects().unwrap().primary().dialect().as_str(),
        "alibre:cfb-acis-binary"
    );

    assert_eq!(detect_bytes(ASM_TWO), Confidence::High);
    let asm_summary = AlibreCodec
        .inspect(&mut Cursor::new(ASM_TWO), &InspectOptions::default())
        .unwrap();
    assert_eq!(
        asm_summary.dialects().unwrap().primary().dialect().as_str(),
        "alibre:cfb-assembly"
    );
}

#[test]
fn ole2_disambiguation_rejects_foreign_cad_containers_and_damaged_parts() {
    // SolidWorks CFB (.slddrw / .sldprt style)
    let sw_cfb = build_cfb(
        [0; 16],
        &[("Header2", b"sw"), ("ISolidWorksInformation", b"info")],
        &[
            ("DWG", &[("DWG_HEADER", b"dwg")]),
            ("SheetPreviews", &[("SheetNames", b"\x00\x00")]),
        ],
    );
    assert_eq!(detect_bytes(&sw_cfb), Confidence::No);

    // Autodesk Inventor CFB
    let inventor_cfb = build_cfb([0; 16], &[], &[("RSeStorage", &[("RSeSegInfo", b"rse")])]);
    assert_eq!(detect_bytes(&inventor_cfb), Confidence::No);

    // IronCAD CFB (with IronCAD scene CLSID)
    let ironcad_clsid = [
        0x2b, 0xc5, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ];
    let ironcad_cfb = build_cfb(
        ironcad_clsid,
        &[
            ("Shape Data", b"shape"),
            ("Document Data", b"doc"),
            ("Brep Data", b"brep"),
        ],
        &[],
    );
    assert_eq!(detect_bytes(&ironcad_cfb), Confidence::No);

    // Solid Edge CFB
    let solidedge_cfb = build_cfb(
        [0; 16],
        &[("JSitesList", b"sites"), ("PSMroots", b"psm")],
        &[("JDraftViewerInfo", &[("JDraftDocumentInfo", b"dft")])],
    );
    assert_eq!(detect_bytes(&solidedge_cfb), Confidence::No);

    // Damaged Alibre part (missing SAB_DATA, kind=1 in VERSION, DESIGNPART in STEP_DATA)
    let part_version = version_stream("/work/part_only", PART_GUID, 1);
    let damaged_part = build_cfb(
        [0; 16],
        &[
            (
                "STEP_DATA",
                b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('ALIBRE_SCHEMA'));\nENDSEC;\nDATA;\n#1=DESIGNPART();\nENDSEC;\nEND-ISO-10303-21;\n",
            ),
            ("VERSION", &part_version),
        ],
        &[],
    );
    assert_eq!(detect_bytes(&damaged_part), Confidence::No);

    // Generic CFB with unrelated streams
    let generic_cfb = build_cfb([0; 16], &[("Payload", b"hello"), ("VERSION", b"1.0")], &[]);
    assert_eq!(detect_bytes(&generic_cfb), Confidence::No);
}
