// SPDX-License-Identifier: Apache-2.0

use super::super::{parse_dimension_annotation_frame, FrameReferences, NullLocus};
use super::{push_genesis_block, push_reference, UNREGISTERED};
use crate::design::decode::meta::AssetSettingsRegistration;
use std::collections::{HashMap, HashSet};

const REGISTERED: NullLocus = NullLocus(AssetSettingsRegistration::Record(4));
const OTHER: NullLocus = NullLocus(AssetSettingsRegistration::Record(5));
/// A registration that names a record the stream also types as sketch geometry.
const GEOMETRY: NullLocus = NullLocus(AssetSettingsRegistration::Record(360));

/// An annotated three-operand frame whose first operand stores `null_slot`.
fn annotation_frame(null_slot: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"298");
    bytes.extend_from_slice(&388u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for (reference, role) in [(null_slot, 4u32), (354, 0), (376, 0)] {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    push_genesis_block(&mut bytes, 0x202);
    bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    push_reference(&mut bytes, 390);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for reference in [354u32, 376] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[0; 4]);
    let paired_byte_offset = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"287");
    bytes.extend_from_slice(&388u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    push_reference(&mut bytes, 201);
    bytes.extend_from_slice(&[0; 6]);
    bytes.resize(paired_byte_offset + 59, 0);
    bytes
}

fn parse_annotation(bytes: &[u8], null_locus: NullLocus) -> Option<Vec<Option<u32>>> {
    parse_annotation_with_geometry(bytes, null_locus, &HashSet::from([354, 376]))
}

fn parse_annotation_with_geometry(
    bytes: &[u8],
    null_locus: NullLocus,
    geometry_indices: &HashSet<u32>,
) -> Option<Vec<Option<u32>>> {
    parse_dimension_annotation_frame(
        bytes,
        0,
        bytes.len(),
        None,
        &HashMap::from([(390, 391)]),
        FrameReferences {
            geometry_indices,
            sketch_entities: &HashSet::from([201]),
            null_locus,
        },
    )
    .map(|frame| {
        frame
            .operands()
            .iter()
            .map(|operand| operand.geometry_record_index.map(std::num::NonZeroU32::get))
            .collect()
    })
}

#[test]
fn an_annotation_frame_reads_the_registered_settings_record_as_its_null_locus() {
    let loci = vec![None, Some(354), Some(376)];
    assert_eq!(
        parse_annotation(&annotation_frame(0), UNREGISTERED),
        Some(loci.clone())
    );
    assert_eq!(
        parse_annotation(&annotation_frame(0), REGISTERED),
        Some(loci.clone())
    );
    assert_eq!(
        parse_annotation(&annotation_frame(4), REGISTERED),
        Some(loci)
    );
    assert_eq!(parse_annotation(&annotation_frame(4), UNREGISTERED), None);
    assert_eq!(parse_annotation(&annotation_frame(4), OTHER), None);
}

#[test]
fn an_annotation_operand_that_stores_registered_geometry_stays_geometry() {
    let geometry = HashSet::from([354, 360, 376]);
    let stored = annotation_frame(360);
    let parse = |null_locus| parse_annotation_with_geometry(&stored, null_locus, &geometry);
    assert_eq!(parse(GEOMETRY), parse(UNREGISTERED));
    assert_ne!(parse(GEOMETRY), Some(vec![None, Some(354), Some(376)]));
    assert_eq!(
        parse_annotation_with_geometry(&annotation_frame(360), REGISTERED, &geometry),
        parse(UNREGISTERED)
    );
}
