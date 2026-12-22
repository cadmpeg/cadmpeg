// SPDX-License-Identifier: Apache-2.0

use super::document_parameter::{located, null_owner_dimension, sketch_entity};
use crate::design::test_support::parameter_record;
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use cadmpeg_ir::math::Point2;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const OWNER: u32 = 70;
const COMPANION: u32 = 72;
const FRAME: u32 = 233;
const FIRST_GEOMETRY: u32 = 192;
const SECOND_GEOMETRY: u32 = 194;
const SKETCH_ENTITY: u32 = 201;
/// The payload offset of a companion whose timestamp is at offset 0.
const PAYLOAD: usize = 16;

/// A synthetic Design archive: the synthetic manifests, `bulk` as the Design
/// `BulkStream`, and, when `registered` names a record, a `MetaStream` whose
/// type table registers `AssetSettings` at that record.
pub(super) fn archive(bulk: &[u8], registered: Option<u64>) -> Vec<u8> {
    use std::io::{Cursor, Write};

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(bulk).unwrap();
    if let Some(record) = registered {
        zip.start_file(META, stored).unwrap();
        zip.write_all(&crate::test_support::streams_fixture::design_metastream(&[
            (
                crate::design::decode::meta::ASSET_SETTINGS_TYPE_GUID,
                "",
                18,
                "CommonData",
                &[record],
            ),
        ]))
        .unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[derive(Clone, Copy)]
enum Frame {
    /// The paired-locus frame: the null locus and two geometry operands.
    LocusPair,
    /// The null-locus pair: the null locus and one geometry operand.
    NullLocusPair,
    /// The counted frame of one geometry operand.
    LocusGroup,
}

/// The parameter between the companion and the frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Between {
    Nothing,
    /// A dimension parameter with the null owner.
    NullOwner,
    /// A document parameter.
    Document,
}

/// The locus-group frame of one geometry operand, up to the next record.
fn locus_group(bytes: &mut Vec<u8>) {
    crate::test_support::indexed_header(bytes, *b"277", FRAME);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(bytes, FIRST_GEOMETRY);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    reference(bytes, SKETCH_ENTITY);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(bytes, FIRST_GEOMETRY);
    bytes.push(0);
}

/// The primary frame of a pair whose null operand stores `null_slot`.
fn locus_pair(bytes: &mut Vec<u8>, second_geometry: bool, null_slot: u32) {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, *b"277", FRAME);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&(2 + u32::from(second_geometry)).to_le_bytes());
    reference(bytes, null_slot);
    bytes.extend_from_slice(&10u32.to_le_bytes());
    reference(bytes, FIRST_GEOMETRY);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    if second_geometry {
        reference(bytes, SECOND_GEOMETRY);
        bytes.extend_from_slice(&1u32.to_le_bytes());
    }
    bytes.resize(start + if second_geometry { 80 } else { 74 }, 0);
}

fn point(record_index: u32) -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        id: format!(
            "{}:sketch-point#{record_index}",
            crate::ids::native_scope(STREAM)
        ),
        record_index,
        owner_reference: None,
        geometry_group: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 0,
        coordinate_offset: 141,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            u64::from(record_index),
            SketchPointClosure::Selector0State0,
            Some(2),
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap()
}

fn reference(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}

/// The number of frames that [`decode_after`] reads directly after the
/// companion.
fn decode(frame: Frame, null_slot: u32, registered: Option<u64>) -> usize {
    decode_after(Between::Nothing, frame, null_slot, registered)
}

/// Decodes one stream that holds a dimension companion, the parameter
/// `between`, a `frame` whose null operand stores `null_slot`, and the owner
/// record that follows the paired record, beside a `MetaStream` that registers
/// `AssetSettings` at `registered`. Returns the number of decoded frames that
/// name the companion.
fn decode_after(between: Between, frame: Frame, null_slot: u32, registered: Option<u64>) -> usize {
    let mut bytes = vec![0; PAYLOAD];
    let between = match between {
        Between::Nothing => None,
        Between::NullOwner => Some(null_owner_dimension()),
        Between::Document => Some(parameter_record(
            None,
            "1 mm",
            "User Parameter",
            Some("mm"),
            "p",
            0.1,
        )),
    }
    .map(|record| {
        bytes.extend_from_slice(&record);
        let mut parameter = located(&record, u64::try_from(PAYLOAD).unwrap());
        parameter.record_index = 5;
        parameter
    });
    match frame {
        Frame::LocusPair => locus_pair(&mut bytes, true, null_slot),
        Frame::NullLocusPair => locus_pair(&mut bytes, false, null_slot),
        Frame::LocusGroup => locus_group(&mut bytes),
    }
    let paired = bytes.len();
    crate::test_support::indexed_header(&mut bytes, *b"273", FRAME);
    bytes.resize(paired + 59, 0);
    let owner_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);

    let dimension = parameter_record(
        Some(OWNER),
        "1 mm",
        "Linear Dimension-2",
        Some("mm"),
        "d",
        0.1,
    );
    let dimension: DesignParameter =
        crate::design::decode::parameters::parse_design_parameter(&dimension)
            .unwrap()
            .expect("generated parameter")
            .into_record(STREAM, owner_offset + 10)
            .expect("located parameter");
    let owner = DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index: OWNER,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 40,
        parameter_record_index: dimension.record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: COMPANION,
    })
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#{COMPANION}",
            crate::ids::native_scope(STREAM)
        ),
        0,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        COMPANION,
        OWNER,
        std::num::NonZeroU64::MIN,
        0,
    );
    let points = [point(FIRST_GEOMETRY), point(SECOND_GEOMETRY)];
    let parameters = between.into_iter().chain([dimension]).collect::<Vec<_>>();
    let entity = sketch_entity(SKETCH_ENTITY);

    crate::test_support::zip_fixture::with_scan(&archive(&bytes, registered), |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &parameters,
            owners: &[owner],
            companions: &[companion],
            scopes: &[],
            headers: &[],
            points: &points,
            curves: &[],
        };
        let companions = match frame {
            Frame::LocusPair => super::super::decode_dimension_locus_pairs(&inputs)
                .unwrap()
                .iter()
                .map(|pair| pair.companion_record_index)
                .collect::<Vec<_>>(),
            Frame::NullLocusPair => {
                super::super::decode_dimension_null_locus_pairs(&inputs, &[], &[])
                    .unwrap()
                    .iter()
                    .map(|pair| pair.companion_record_index)
                    .collect()
            }
            Frame::LocusGroup => super::super::decode_dimension_locus_groups(&inputs, &[entity])
                .unwrap()
                .iter()
                .map(|group| group.companion_record_index)
                .collect(),
        };
        assert!(companions.iter().all(|companion| *companion == COMPANION));
        companions.len()
    })
}

#[test]
fn a_locus_pair_after_a_null_owner_dimension_belongs_to_the_companion_before() {
    for (between, count) in [
        (Between::Nothing, 1),
        (Between::NullOwner, 1),
        (Between::Document, 0),
    ] {
        assert_eq!(decode_after(between, Frame::LocusPair, 0, None), count);
    }
}

#[test]
fn a_null_locus_pair_after_a_null_owner_dimension_belongs_to_the_companion_before() {
    for (between, count) in [
        (Between::Nothing, 1),
        (Between::NullOwner, 1),
        (Between::Document, 0),
    ] {
        assert_eq!(decode_after(between, Frame::NullLocusPair, 0, None), count);
    }
}

#[test]
fn a_locus_group_after_a_null_owner_dimension_belongs_to_the_companion_before() {
    for (between, count) in [
        (Between::Nothing, 1),
        (Between::NullOwner, 1),
        (Between::Document, 0),
    ] {
        assert_eq!(decode_after(between, Frame::LocusGroup, 0, None), count);
    }
}

#[test]
fn the_stream_registration_names_the_null_locus_of_a_locus_pair() {
    assert_eq!(decode(Frame::LocusPair, 0, None), 1);
    assert_eq!(decode(Frame::LocusPair, 4, Some(4)), 1);
    assert_eq!(decode(Frame::LocusPair, 4, None), 0);
    assert_eq!(decode(Frame::LocusPair, 4, Some(5)), 0);
}

#[test]
fn the_stream_registration_names_the_null_locus_of_a_null_locus_pair() {
    assert_eq!(decode(Frame::NullLocusPair, 0, None), 1);
    assert_eq!(decode(Frame::NullLocusPair, 4, Some(4)), 1);
    assert_eq!(decode(Frame::NullLocusPair, 4, None), 0);
    assert_eq!(decode(Frame::NullLocusPair, 4, Some(5)), 0);
}
