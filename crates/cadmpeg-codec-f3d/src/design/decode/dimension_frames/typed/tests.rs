// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use super::{decode_typed_dimension_frames, report_unread_paired_flags};
use crate::design::decode::dimension_frames::{
    decode_dimension_annotation_frames, DimensionDecodeInputs,
};
use crate::design::test_support::parameter_record;
use crate::records::dimensions::DesignDimensionAnnotationFrame;
use crate::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use crate::test_support::{indexed_header, typed_local_reference};
use cadmpeg_ir::math::Point2;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const ASSET_SETTINGS: &str = "23FD63FB-4EBE-4c85-A42B-5D9809AA3499";
const LINEAR_FRAME: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
const ANGULAR_FRAME: &str = "6EEAFDE5-59C4-424D-8EBE-77CDBC562017";
const PAIRED: &str = "855F0A64-6286-4FFC-B918-BC394F600107";
const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
const OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
/// Class tags in type-table order: `256 + ordinal`.
const LINEAR_CLASS: [u8; 3] = *b"257";
const ANGULAR_CLASS: [u8; 3] = *b"258";
const PAIRED_CLASS: [u8; 3] = *b"259";
const ASSET_SETTINGS_RECORD: u32 = 4;
const FRAME: u32 = 233;
const OWNER: u32 = 70;
const COMPANION: u32 = 72;
const SKETCH: u32 = 201;
const FIRST: u32 = 192;
const SECOND: u32 = 194;
/// A record of the point type that no decoded sketch point carries.
const UNDECODED_POINT: u32 = 196;
/// The payload offset of a companion whose timestamp is at offset 0.
const PAYLOAD: usize = 16;

/// One typed-reference Linear Dimension frame between the two points, and the
/// stored values each test changes.
#[derive(Clone)]
struct Frame {
    primary_class: [u8; 3],
    null_target: u32,
    null_type: &'static str,
    asset_settings_registered: bool,
    operand_count: u32,
    member_type: &'static str,
    owner: u32,
    container_type: &'static str,
    closing_container: u32,
    flag: u8,
    paired_class: [u8; 3],
    second_member: u32,
    stored_member_count: Option<u32>,
    scale: f32,
    after_flag: u8,
    paired_fill: u8,
    end_of_primary: u8,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            primary_class: LINEAR_CLASS,
            null_target: 0,
            null_type: ASSET_SETTINGS,
            asset_settings_registered: true,
            operand_count: 3,
            member_type: POINT,
            owner: OWNER,
            container_type: SKETCH_TYPE,
            closing_container: SKETCH,
            flag: 0,
            paired_class: PAIRED_CLASS,
            second_member: SECOND,
            stored_member_count: None,
            scale: 1.0,
            after_flag: 0,
            paired_fill: 0,
            end_of_primary: 0,
        }
    }
}

impl Frame {
    /// The stream bytes: the companion prefix, the frame, and the owner record
    /// that ends the companion's interval. Returns the bytes and the owner
    /// offset.
    fn stream(&self) -> (Vec<u8>, u64) {
        let mut bytes = vec![0; PAYLOAD];
        indexed_header(&mut bytes, self.primary_class, FRAME);
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(1);
        bytes.extend_from_slice(&self.operand_count.to_le_bytes());
        typed_local_reference(&mut bytes, u64::from(self.null_target), self.null_type);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        if self.operand_count == 3 {
            for member in [FIRST, self.second_member] {
                typed_local_reference(&mut bytes, u64::from(member), self.member_type);
                bytes.extend_from_slice(&1u32.to_le_bytes());
            }
        }
        bytes.push(0);
        bytes.extend_from_slice(&[0xab; 40]);
        typed_local_reference(&mut bytes, u64::from(self.owner), OWNER_TYPE);
        let members: &[u32] = if self.operand_count == 3 {
            &[self.second_member, FIRST]
        } else {
            &[]
        };
        let count = self
            .stored_member_count
            .unwrap_or_else(|| u32::try_from(members.len()).unwrap());
        bytes.extend_from_slice(&count.to_le_bytes());
        for member in members {
            typed_local_reference(&mut bytes, u64::from(*member), self.member_type);
        }
        bytes.push(self.end_of_primary);
        indexed_header(&mut bytes, self.paired_class, FRAME);
        bytes.extend_from_slice(&[0; 8]);
        typed_local_reference(&mut bytes, u64::from(SKETCH), self.container_type);
        bytes.extend_from_slice(&[0; 11]);
        bytes.push(self.paired_fill);
        bytes.extend_from_slice(&self.scale.to_le_bytes());
        bytes.push(self.flag);
        bytes.push(self.after_flag);
        typed_local_reference(
            &mut bytes,
            u64::from(self.closing_container),
            self.container_type,
        );
        let owner_offset = u64::try_from(bytes.len()).unwrap();
        bytes.resize(bytes.len() + 64, 0);
        (bytes, owner_offset)
    }

    fn metastream(&self) -> Vec<u8> {
        let asset_settings: &[u64] = if self.asset_settings_registered {
            &[u64::from(ASSET_SETTINGS_RECORD)]
        } else {
            &[]
        };
        crate::test_support::streams_fixture::design_metastream(&[
            (ASSET_SETTINGS, "", 18, "CommonData", asset_settings),
            (LINEAR_FRAME, "", 0, "MSketch", &[u64::from(FRAME)]),
            (ANGULAR_FRAME, "", 0, "MSketch", &[]),
            (PAIRED, "", 0, "MSketch", &[]),
            (
                POINT,
                "",
                11,
                "Geometry",
                &[
                    u64::from(FIRST),
                    u64::from(SECOND),
                    u64::from(UNDECODED_POINT),
                ],
            ),
            (OWNER_TYPE, "", 0, "Design", &[u64::from(OWNER)]),
            (SKETCH_TYPE, "", 0, "MSketch", &[u64::from(SKETCH)]),
        ])
    }

    fn archive(&self, bulk: &[u8]) -> Vec<u8> {
        use std::io::{Cursor, Write};

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(STREAM, stored).unwrap();
        zip.write_all(bulk).unwrap();
        zip.start_file(META, stored).unwrap();
        zip.write_all(&self.metastream()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// The frames that `reader` decodes from the stream.
    fn decode_with(
        &self,
        reader: fn(
            &DimensionDecodeInputs<'_>,
            &[DesignEntityHeader],
        ) -> Vec<DesignDimensionAnnotationFrame>,
    ) -> Vec<DesignDimensionAnnotationFrame> {
        let (bytes, owner_offset) = self.stream();
        let dimension = parameter(owner_offset);
        let owners = [owner(owner_offset, dimension.record_index)];
        let companions = [companion()];
        let points = [point(FIRST), point(SECOND)];
        let parameters = [dimension];
        crate::test_support::zip_fixture::with_scan(&self.archive(&bytes), |scan| {
            let inputs = DimensionDecodeInputs {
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
            reader(&inputs, &[sketch()])
        })
    }

    fn decode(&self) -> Vec<DesignDimensionAnnotationFrame> {
        self.decode_with(|inputs, entities| {
            decode_typed_dimension_frames(inputs, entities).unwrap()
        })
    }
}

fn parameter(owner_offset: u64) -> DesignParameter {
    crate::design::decode::parameters::parse_design_parameter(&parameter_record(
        Some(OWNER),
        "1 mm",
        "Linear Dimension-2",
        Some("mm"),
        "d2",
        0.1,
    ))
    .unwrap()
    .expect("generated parameter")
    .into_record(STREAM, owner_offset + 10)
    .expect("located parameter")
}

fn owner(owner_offset: u64, parameter_record_index: u32) -> DesignParameterOwner {
    DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index: OWNER,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 40,
        parameter_record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: COMPANION,
    })
    .unwrap()
}

fn companion() -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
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
    )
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
        class_tag: "260".to_owned().try_into().unwrap(),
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

fn sketch() -> DesignEntityHeader {
    DesignEntityHeader {
        id: format!("{}:entity#{SKETCH}", crate::ids::native_scope(STREAM)),
        byte_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH}"))
            .unwrap(),
        class_tag: DesignClassTag::try_from("262".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(crate::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            crate::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    }
}

#[test]
fn a_typed_reference_frame_reads_its_operands_owner_and_sketch() {
    let frames = Frame::default().decode();
    let [frame] = frames.as_slice() else {
        panic!("one typed frame: {frames:?}");
    };
    let geometry = frame
        .operands()
        .iter()
        .map(|operand| operand.geometry_record_index.map(NonZeroU32::get))
        .collect::<Vec<_>>();
    assert_eq!(geometry, [None, Some(FIRST), Some(SECOND)]);
    assert_eq!(
        frame
            .operands()
            .iter()
            .map(|operand| operand.role)
            .collect::<Vec<_>>(),
        [3, 1, 1]
    );
    assert_eq!(frame.governing_owner_record_index, OWNER);
    assert_eq!(frame.governing_companion_record_index, COMPANION);
    assert_eq!(frame.companion_record_index, Some(COMPANION));
    assert_eq!(frame.owner_reference, SKETCH);
    assert_eq!(frame.typed_paired_flag(), Some(0));
    assert_eq!(frame.annotation_bytes(), [0xab; 40]);
    assert_eq!(frame.byte_offset(), 16);
}

#[test]
fn the_plain_reader_reads_no_typed_reference_frame() {
    let frames = Frame::default().decode_with(|inputs, entities| {
        decode_dimension_annotation_frames(inputs, entities).unwrap()
    });
    assert!(frames.is_empty());
}

#[test]
fn a_typed_frame_states_its_offsets_on_the_wire() {
    let frames = Frame::default().decode();
    let value = cadmpeg_core::serde_erase::json::to_value(&frames[0]).unwrap();
    let operands = &value["operands"];
    assert_eq!(operands[1]["geometry_reference_offset"], 16 + 24 + 55 + 1);
    assert_eq!(operands[1]["role_offset"], 16 + 24 + 55 + 51);
    assert_eq!(value["typed_paired_flag"], 0);
    let owner = value["governing_owner_reference_offset"].as_u64().unwrap();
    assert_eq!(
        value["return_member_offsets"],
        cadmpeg_core::json!([owner + 55, owner + 106])
    );
    let back: DesignDimensionAnnotationFrame =
        cadmpeg_core::serde_erase::json::from_value(value).unwrap();
    assert_eq!(back, frames[0]);
}

#[test]
fn the_paired_flag_byte_one_is_read_and_counted_as_unread() {
    let frames = Frame {
        flag: 1,
        ..Frame::default()
    }
    .decode();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].typed_paired_flag(), Some(1));
    let mut losses = Vec::new();
    report_unread_paired_flags(&frames, &mut losses);
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [crate::loss::F3dLossCode::DimensionPairedFlagUnread.kind()]
    );
    let mut losses = Vec::new();
    report_unread_paired_flags(&Frame::default().decode(), &mut losses);
    assert!(losses.is_empty());
}

#[test]
fn another_paired_flag_byte_keeps_the_native_dimension() {
    let frame = Frame {
        flag: 2,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn the_null_locus_names_record_zero_or_the_registered_asset_settings() {
    let registered = Frame {
        null_target: ASSET_SETTINGS_RECORD,
        ..Frame::default()
    };
    assert_eq!(registered.decode().len(), 1);
    let unregistered = Frame {
        null_target: ASSET_SETTINGS_RECORD,
        asset_settings_registered: false,
        ..Frame::default()
    };
    assert!(unregistered.decode().is_empty());
    let zero_unregistered = Frame {
        asset_settings_registered: false,
        ..Frame::default()
    };
    assert_eq!(zero_unregistered.decode().len(), 1);
    let other_type = Frame {
        null_type: POINT,
        ..Frame::default()
    };
    assert!(other_type.decode().is_empty());
}

#[test]
fn an_owner_reference_to_no_decoded_owner_keeps_the_native_dimension() {
    let frame = Frame {
        owner: 999,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_reference_whose_type_is_not_its_target_type_keeps_the_native_dimension() {
    let member = Frame {
        member_type: OWNER_TYPE,
        ..Frame::default()
    };
    assert!(member.decode().is_empty());
    let container = Frame {
        container_type: POINT,
        ..Frame::default()
    };
    assert!(container.decode().is_empty());
}

#[test]
fn two_different_sketch_container_references_keep_the_native_dimension() {
    let frame = Frame {
        closing_container: FIRST,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_frame_type_of_another_dimension_kind_keeps_the_native_dimension() {
    let frame = Frame {
        primary_class: ANGULAR_CLASS,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_frame_with_the_null_locus_alone_is_not_a_dimension_frame() {
    let frame = Frame {
        operand_count: 1,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_paired_record_of_another_type_keeps_the_native_dimension() {
    let frame = Frame {
        paired_class: ANGULAR_CLASS,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_member_that_is_no_decoded_sketch_geometry_keeps_the_native_dimension() {
    let frame = Frame {
        second_member: UNDECODED_POINT,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_member_count_other_than_the_measured_operands_keeps_the_native_dimension() {
    let frame = Frame {
        stored_member_count: Some(1),
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_primary_part_that_ends_on_a_nonzero_byte_keeps_the_native_dimension() {
    let frame = Frame {
        end_of_primary: 1,
        ..Frame::default()
    };
    assert!(frame.decode().is_empty());
}

#[test]
fn a_paired_part_off_its_fixed_values_keeps_the_native_dimension() {
    for frame in [
        Frame {
            scale: 2.0,
            ..Frame::default()
        },
        Frame {
            after_flag: 1,
            ..Frame::default()
        },
        Frame {
            paired_fill: 1,
            ..Frame::default()
        },
    ] {
        assert!(frame.decode().is_empty());
    }
}
