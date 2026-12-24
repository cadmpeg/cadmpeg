// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::{
    DesignEntityHeader, DesignEntityRegistration, SketchHeaderReferences, DESIGN_MODULE_SKETCH,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::test_support::{indexed_header, lp_utf16};

pub(crate) fn fixture(
    count: u32,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    fixture_with_flags(count, None)
}

pub(crate) fn fixture_with_flags(
    count: u32,
    flags: Option<([u8; 2], usize)>,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    fixture_with_curve_regions(count, flags, None)
}

pub(crate) fn fixture_with_curve_regions(
    count: u32,
    flags: Option<([u8; 2], usize)>,
    loops: Option<&[(u64, u64, bool)]>,
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    fixture_with_curve_region_operands(count, flags, loops, [0, 1, 1])
}

pub(crate) fn fixture_with_curve_region_operands(
    count: u32,
    flags: Option<([u8; 2], usize)>,
    loops: Option<&[(u64, u64, bool)]>,
    operands: [u32; 3],
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    fixture_with_nested_records(count, flags, &|bytes, record| {
        if let Some(loops) = loops {
            let curves = loops
                .iter()
                .map(|&(primary, secondary, _)| [(primary, secondary)])
                .collect::<Vec<_>>();
            let rings = curves
                .iter()
                .zip(loops)
                .map(|(ring, &(_, _, outer))| (ring.as_slice(), outer))
                .collect::<Vec<_>>();
            region_selection(bytes, record, &rings, operands);
        }
    })
}

/// One sketch-profile operand whose region selection holds one exterior ring
/// of the curves `primaries`, each with the incidence words `operands`.
pub(crate) fn fixture_with_member_ring(
    primaries: &[u64],
    operands: [u32; 3],
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    let ring = primaries
        .iter()
        .map(|primary| (*primary, 0))
        .collect::<Vec<_>>();
    fixture_with_nested_records(1, Some(([0, 0], 93)), &|bytes, record| {
        region_selection(bytes, record, &[(ring.as_slice(), true)], operands);
    })
}

/// Sketch-profile operands whose same-index paired headers are each followed
/// by the records that `nested` writes for operand record index `N`.
pub(crate) fn fixture_with_nested_records(
    count: u32,
    flags: Option<([u8; 2], usize)>,
    nested: &dyn Fn(&mut Vec<u8>, u32),
) -> (
    Vec<u8>,
    DesignParameterScope,
    Vec<DesignRecordHeader>,
    Vec<DesignEntityHeader>,
) {
    let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bytes = Vec::new();
    let mut headers = Vec::new();
    let mut entities = Vec::new();
    for ordinal in 0..count {
        let record = (ordinal + 1) * 100;
        let entity = 172 + ordinal;
        let start = u64::try_from(bytes.len()).unwrap();
        indexed_header(&mut bytes, *b"308", record);
        bytes.extend_from_slice(&[0; 10]);
        bytes.push(1);
        bytes.extend_from_slice(&(record + 3).to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
        lp_utf16(&mut bytes, &entity.to_string());
        if let Some((flags, tail_length)) = flags {
            let mut tail = [0; 93];
            tail[0] = 1;
            tail[8] = 1;
            tail[41..45].copy_from_slice(&99u32.to_le_bytes());
            tail[53..57].copy_from_slice(&99u32.to_le_bytes());
            tail[57] = 1;
            tail[58..62].copy_from_slice(&(record + 2).to_le_bytes());
            tail[68..70].copy_from_slice(&flags);
            tail[70] = 1;
            tail[71..75].copy_from_slice(&(record + 1).to_le_bytes());
            tail[82] = 1;
            tail[83..87].copy_from_slice(&1u32.to_le_bytes());
            if tail_length == 82 {
                // The 83-byte tail's fields with the later references one
                // byte earlier.
                let mut short = [0; 82];
                short[0] = 1;
                short[16..20].copy_from_slice(&0x41u32.to_le_bytes());
                short[46] = 1;
                short[47..51].copy_from_slice(&(record + 2).to_le_bytes());
                short[57..59].copy_from_slice(&flags);
                short[59] = 1;
                short[60..64].copy_from_slice(&(record + 1).to_le_bytes());
                short[71] = 1;
                short[72..76].copy_from_slice(&1u32.to_le_bytes());
                bytes.extend_from_slice(&short);
            } else if tail_length == 89 {
                bytes.extend_from_slice(&tail[..53]);
                bytes.extend_from_slice(&tail[57..]);
            } else {
                bytes.extend_from_slice(&tail);
            }
        } else {
            bytes.extend_from_slice(&[0; 94]);
        }
        indexed_header(&mut bytes, *b"259", record);
        nested(&mut bytes, record);
        headers.push(DesignRecordHeader {
            id: format!("{stream}:design-record-header#{start}"),
            record_index: record,
            class_tag: "308".to_owned().try_into().unwrap(),
            byte_offset: start,
        });
        entities.push(DesignEntityHeader {
            id: format!("{stream}:design-entity-header#{entity}"),
            byte_offset: u64::from(entity),
            entity_id: format!("0_{entity}").try_into().unwrap(),
            class_tag: "269".to_owned().try_into().unwrap(),
            optional_slot_present: false,
            registration: DesignEntityRegistration::new(
                Some(DESIGN_MODULE_SKETCH.to_owned()),
                Some(SketchHeaderReferences {
                    record_reference: Some(record),
                    record_reference_offset: start + 1,
                    references: Vec::new(),
                }),
                ReferenceRun::unlocated(Vec::new()),
            )
            .unwrap(),
        });
    }
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members =
                ReferenceRun::unlocated(headers.iter().map(|header| header.record_index).collect());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, options);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", options)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    (zip.finish().unwrap().into_inner(), scope, headers, entities)
}

/// The records of the region selection of operand `record` with one member of
/// kind 0 that has `member_len` bytes.
pub(crate) fn kind_zero_selection(bytes: &mut Vec<u8>, record: u32, member_len: usize) {
    region_selection(bytes, record, &[(&[(5, 0)], true)], [0, 1, 1]);
    // The member, its exterior byte, the count of the atomic regions and the
    // companion header end the records.
    let member = bytes.len() - 11 - 4 - 1 - 40;
    assert_eq!(bytes[member], 3);
    bytes[member] = 0;
    bytes.drain(member + member_len..member + 40);
}

/// The records of the region selection of operand `record`: one region with a
/// loop of one curve for each of `loops`.
pub(crate) fn region_selection(
    bytes: &mut Vec<u8>,
    record: u32,
    loops: &[(&[(u64, u64)], bool)],
    operands: [u32; 3],
) {
    indexed_header(bytes, *b"308", record + 1);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&[1, 1, 1, 0, 0, 0]);
    bytes.push(1);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    indexed_header(bytes, *b"321", record + 2);
    bytes.extend_from_slice(&[0; 22]);
    indexed_header(bytes, *b"363", record + 3);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(loops.len()).unwrap().to_le_bytes());
    for &(curves, outer) in loops {
        bytes.extend_from_slice(&u32::try_from(curves.len()).unwrap().to_le_bytes());
        for (primary, secondary) in curves {
            bytes.extend_from_slice(&3u32.to_le_bytes());
            bytes.extend_from_slice(&primary.to_le_bytes());
            bytes.extend_from_slice(&secondary.to_le_bytes());
            for value in operands {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0; 8]);
        }
        bytes.push(u8::from(outer));
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    indexed_header(bytes, *b"263", record + 3);
}
