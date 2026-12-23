// SPDX-License-Identifier: Apache-2.0
//! The records between a parameter with the null owner and the next dimension.

use super::document_parameter::{annotation_frame, located, OWNER, SKETCH_ENTITY, STREAM};
use crate::design::decode::parameters::{
    bind_parameter_companion_payloads, companions_past_a_parameter, ParameterCompanionInputs,
};
use crate::design::test_support::parameter_record;
use crate::design::test_support::typed_dimension_frame::{point, sketch};
use crate::records::parameters::{
    DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_relations::SketchRelation;
use crate::test_support::lp_utf16;

/// The payload offset of a companion whose timestamp is at offset 0.
const PAYLOAD: usize = 16;
const RADIAL_OWNER: u32 = 40;
const RADIAL_COMPANION: u32 = 42;
const NEXT_COMPANION: u32 = 72;
/// The geometry record indices of each group.
const GROUPS: [[u32; 2]; 3] = [[192, 194], [192, 196], [194, 196]];
/// The byte length of a group with two loci.
const GROUP_LENGTH: usize = 101;
/// The owner role of a collinear line pair.
const COLLINEAR: u32 = 2;
/// The type of the generic sketch relation.
const RELATION_TYPE_GUID: &str = "60403D47-0C49-49B0-BDE8-1679608164A2";

/// A linear dimension parameter with the null owner in the compact form.
fn compact(trailer: [u8; 5]) -> Vec<u8> {
    let mut out = Vec::new();
    crate::test_support::indexed_header(&mut out, *b"256", 5);
    out.extend_from_slice(&[0; 15]);
    out.extend_from_slice(&87u32.to_le_bytes());
    out.push(0);
    lp_utf16(&mut out, "6.35 mm");
    out.extend_from_slice(&trailer);
    lp_utf16(&mut out, "Linear Dimension-2");
    lp_utf16(&mut out, "mm");
    lp_utf16(&mut out, "d87");
    out.extend_from_slice(&0.635f64.to_le_bytes());
    out.extend_from_slice(&[0, 1, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

/// The same parameter in a discriminated form with `trailer`, whose prefix
/// has `shift` further bytes.
fn discriminated(shift: usize, trailer: &[u8]) -> Vec<u8> {
    const EXPRESSION: &str = "6.35 mm";
    let mut out = parameter_record(
        None,
        EXPRESSION,
        "Linear Dimension-2",
        Some("mm"),
        "d87",
        0.635,
    );
    let expression_end = 36 + 4 + 2 * EXPRESSION.len();
    out.splice(expression_end..expression_end + 9, trailer.iter().copied());
    out.splice(22..22, vec![0; shift]);
    out
}

fn reference(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}

/// A state-zero group of two loci.
fn group(bytes: &mut Vec<u8>, record_index: u32, loci: [u32; 2]) {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, *b"267", record_index);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for locus in loci {
        reference(bytes, locus);
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    bytes.push(0);
    reference(bytes, SKETCH_ENTITY);
    bytes.extend_from_slice(&COLLINEAR.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for locus in loci {
        reference(bytes, locus);
    }
    bytes.push(0);
    assert_eq!(bytes.len() - start, GROUP_LENGTH);
}

fn owner(
    record_index: u32,
    byte_offset: u64,
    parameter_record_index: u32,
    companion_record_index: u32,
) -> DesignParameterOwner {
    DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, byte_offset),
        byte_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: byte_offset + 40,
        parameter_record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index,
    })
    .unwrap()
}

fn companion(
    record_index: u32,
    owner_record_index: u32,
    byte_offset: u64,
) -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#{record_index}",
            crate::ids::native_scope(STREAM)
        ),
        byte_offset,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        record_index,
        owner_record_index,
        std::num::NonZeroU64::MIN,
        byte_offset,
    )
}

/// The generic sketch relation that the group at `start` states.
fn relation(bytes: &[u8], start: usize, record_index: u32) -> SketchRelation {
    let byte_offset = u64::try_from(start).unwrap();
    let mut relations = Vec::new();
    crate::design::decode::sketch::decode_sketch_relation_record(
        &mut relations,
        STREAM,
        &crate::records::decal::DesignRecordHeader {
            id: format!(
                "{}:design-record-header#{byte_offset}",
                crate::ids::native_scope(STREAM)
            ),
            record_index,
            class_tag: DesignClassTag::try_from("267".to_owned()).unwrap(),
            byte_offset,
        },
        &bytes[start..start + GROUP_LENGTH],
        RELATION_TYPE_GUID,
        0,
    )
    .unwrap();
    relations.pop().expect("the generic relation of the group")
}

/// What the decoder reads from the records after `between`.
#[derive(Debug, PartialEq, Eq)]
struct Reading {
    /// The companion of each locus group.
    group_companions: Vec<u32>,
    /// The generic sketch relations that no locus group replaces.
    generic_relations: usize,
    /// The containing and the governing companion of each annotation frame.
    frame_companions: Vec<(Option<u32>, u32)>,
    /// The payload length of the radial companion.
    payload_length: usize,
    /// The number of companions with an assumed payload.
    assumed_payloads: usize,
}

/// Decodes the companion of a radial dimension, the parameter `between`, the
/// groups, and the annotation frame and the owner of the next dimension.
fn read(between: &[u8]) -> Reading {
    let mut bytes = vec![0; PAYLOAD];
    bytes.extend_from_slice(between);
    let mut relations = Vec::new();
    for (record_index, loci) in (110..).zip(GROUPS) {
        let start = bytes.len();
        group(&mut bytes, record_index, loci);
        relations.push(relation(&bytes, start, record_index));
    }
    annotation_frame(&mut bytes);
    let next = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);

    let owned = |owner_index, source_kind: &str, record_index, byte_offset| {
        let record = parameter_record(Some(owner_index), "1 mm", source_kind, Some("mm"), "d", 0.1);
        let mut parameter = located(&record, byte_offset);
        parameter.record_index = record_index;
        parameter
    };
    let mut between = located(between, u64::try_from(PAYLOAD).unwrap());
    between.record_index = 5;
    let parameters = [
        owned(RADIAL_OWNER, "Radial Dimension-2", 41, 0),
        between,
        owned(OWNER, "Linear Dimension-3", 71, next + 10),
    ];
    let owners = [
        owner(RADIAL_OWNER, 0, 41, RADIAL_COMPANION),
        owner(OWNER, next, 71, NEXT_COMPANION),
    ];
    let companions = [
        companion(RADIAL_COMPANION, RADIAL_OWNER, 0),
        companion(NEXT_COMPANION, OWNER, next + 20),
    ];
    let points = [192, 194, 196].map(point);
    let entities = [sketch(SKETCH_ENTITY)];

    let archive = super::registered_null_locus::archive(&bytes, None);
    let (groups, frames) = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &parameters,
            owners: &owners,
            companions: &companions,
            scopes: &[],
            headers: &[],
            points: &points,
            curves: &[],
        };
        (
            super::super::decode_dimension_locus_groups(&inputs, &entities).unwrap(),
            super::super::decode_dimension_annotation_frames(&inputs, &entities).unwrap(),
        )
    });
    crate::design::dimensions::remove_dimension_frame_relations(&mut relations, &[], &groups, &[]);
    let stream_lengths =
        std::collections::HashMap::from([(crate::ids::native_scope(STREAM), bytes.len())]);
    let inputs = ParameterCompanionInputs {
        parameters: &parameters,
        owners: &owners,
        scopes: &[],
        entities: &[],
        headers: &[],
        recipes: &[],
        stream_lengths: &stream_lengths,
    };
    let assumed = companions_past_a_parameter(&companions, &inputs);
    let bound = bind_parameter_companion_payloads(companions.to_vec(), &inputs);
    Reading {
        group_companions: groups
            .iter()
            .map(|group| group.companion_record_index)
            .collect(),
        generic_relations: relations.len(),
        frame_companions: frames
            .iter()
            .map(|frame| {
                (
                    frame.companion_record_index,
                    frame.governing_companion_record_index,
                )
            })
            .collect(),
        payload_length: usize::try_from(bound[0].payload().unwrap().byte_length()).unwrap(),
        assumed_payloads: assumed.values().sum(),
    }
}

#[test]
fn the_records_after_a_shorter_null_owner_parameter_have_no_companion() {
    for parameter in [
        compact([0; 5]),
        compact([0, 0, 0, 1, 0]),
        discriminated(0, &[0; 10]),
        discriminated(0, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
    ] {
        assert_eq!(
            read(&parameter),
            Reading {
                group_companions: Vec::new(),
                generic_relations: GROUPS.len(),
                frame_companions: vec![(None, NEXT_COMPANION)],
                payload_length: 0,
                assumed_payloads: 0,
            }
        );
    }
}

#[test]
fn the_records_after_a_wide_null_owner_parameter_keep_the_companion_before_it() {
    for parameter in [
        discriminated(4, &[0; 11]),
        discriminated(4, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
    ] {
        let reading = read(&parameter);
        assert_eq!(
            reading,
            Reading {
                group_companions: vec![RADIAL_COMPANION; GROUPS.len()],
                generic_relations: 0,
                frame_companions: vec![(Some(RADIAL_COMPANION), NEXT_COMPANION)],
                payload_length: reading.payload_length,
                assumed_payloads: 1,
            }
        );
        assert!(reading.payload_length > parameter.len() + GROUPS.len() * GROUP_LENGTH);
    }
}

#[test]
fn a_wide_document_parameter_ends_the_companion_payload() {
    let parameter = discriminated(4, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(
        read(&parameter),
        Reading {
            group_companions: Vec::new(),
            generic_relations: GROUPS.len(),
            frame_companions: vec![(None, NEXT_COMPANION)],
            payload_length: 0,
            assumed_payloads: 0,
        }
    );
}
