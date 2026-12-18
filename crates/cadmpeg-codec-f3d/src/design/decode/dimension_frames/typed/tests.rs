// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use super::decode_typed_dimension_frames;
use crate::design::decode::dimension_frames::DimensionDecodeInputs;
use crate::design::test_support::parameter_record;
use crate::layout::sketch_item_dimension_frame_linear as linear_measurement;
use crate::layout::sketch_item_dimension_frame_text as text_frame;
use crate::records::dimensions::DesignDimensionAnnotationFrame;
use crate::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use crate::test_support::{indexed_header, lp_ascii, lp_utf16, typed_local_reference};
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Point2;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const ASSET_SETTINGS: &str = "23FD63FB-4EBE-4c85-A42B-5D9809AA3499";
const LINEAR_FRAME: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
const ANGULAR_FRAME: &str = "6EEAFDE5-59C4-424D-8EBE-77CDBC562017";
const DIAMETER_FRAME: &str = "664AD49F-207F-4CD5-8555-DD269E9F09EA";
const RADIAL_FRAME: &str = "8EDAC24D-35D4-4591-B8E7-B3EA081C9DF0";
const PAIRED: &str = "855F0A64-6286-4FFC-B918-BC394F600107";
const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
const OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
/// Class tags in type-table order: `256 + ordinal`.
const LINEAR_CLASS: [u8; 3] = *b"257";
const ANGULAR_CLASS: [u8; 3] = *b"258";
const PAIRED_CLASS: [u8; 3] = *b"259";
const DIAMETER_CLASS: [u8; 3] = *b"263";
const RADIAL_CLASS: [u8; 3] = *b"264";
/// A serializer magic of the generation that writes typed references.
const TYPED_MAGIC: u32 = 134_222_000;
const ASSET_SETTINGS_RECORD: u32 = 4;
const FRAME: u32 = 233;
const OWNER: u32 = 70;
const COMPANION: u32 = 72;
const SKETCH: u32 = 201;
/// A record of the sketch container type with no design entity header.
const HEADERLESS_SKETCH: u32 = 203;
const FIRST: u32 = 192;
const SECOND: u32 = 194;
/// A record of the point type that no decoded sketch point carries.
const UNDECODED_POINT: u32 = 196;
/// The payload offset of a companion whose timestamp is at offset 0.
const PAYLOAD: usize = 16;
const GENESIS: u64 = 0x0123_4567;

/// The dimension kind of the frame and of its parameter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Linear,
    Angular,
    Diameter,
    Radial,
}

impl Kind {
    fn source_kind(self) -> &'static str {
        match self {
            Self::Linear => "Linear Dimension-2",
            Self::Angular => "Angular Dimension-2",
            Self::Diameter => "Diameter Dimension-2",
            Self::Radial => "Radial Dimension-2",
        }
    }
}

/// The property block after the operands.
#[derive(Clone, Copy)]
enum Properties {
    /// The byte `0` alone.
    Absent,
    /// `u8 1` and the count `0`.
    Empty,
    /// `u8 1`, the count `1`, and the `EntityGenesis` entry.
    Genesis,
}

/// One typed-reference Linear Dimension frame between the two points, and the
/// stored values each test changes.
#[derive(Clone)]
pub(in crate::design::decode::dimension_frames) struct Frame {
    kind: Kind,
    /// Every reference in the eleven-byte form in place of the typed form.
    plain_references: bool,
    /// The companion interval ends at the paired header.
    end_at_paired: bool,
    primary_class: [u8; 3],
    head_fill: u8,
    marker: u8,
    null_target: u32,
    null_type: &'static str,
    asset_settings: Option<u32>,
    members: Vec<u32>,
    operand_type: &'static str,
    properties: Properties,
    owner: u32,
    owner_type: &'static str,
    stored_member_count: Option<u32>,
    returns: Vec<u32>,
    return_type: &'static str,
    end_of_primary: u8,
    paired_class: [u8; 3],
    paired_head_fill: u8,
    container: u32,
    container_type: &'static str,
    closing_container: u32,
    paired_fill: u8,
    scale: f32,
    flag: u8,
    after_flag: u8,
    sketch_headers: Vec<u32>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            kind: Kind::Linear,
            plain_references: false,
            end_at_paired: false,
            primary_class: LINEAR_CLASS,
            head_fill: 0,
            marker: 1,
            null_target: 0,
            null_type: ASSET_SETTINGS,
            asset_settings: Some(ASSET_SETTINGS_RECORD),
            members: vec![FIRST, SECOND],
            operand_type: POINT,
            properties: Properties::Absent,
            owner: OWNER,
            owner_type: OWNER_TYPE,
            stored_member_count: None,
            returns: vec![SECOND, FIRST],
            return_type: POINT,
            end_of_primary: 0,
            paired_class: PAIRED_CLASS,
            paired_head_fill: 0,
            container: SKETCH,
            container_type: SKETCH_TYPE,
            closing_container: SKETCH,
            paired_fill: 0,
            scale: 1.0,
            flag: 0,
            after_flag: 0,
            sketch_headers: vec![SKETCH],
        }
    }
}

impl Frame {
    /// A frame of `kind` with the measured members of its frame type.
    fn of_kind(kind: Kind) -> Self {
        let (primary_class, members, returns) = match kind {
            Kind::Linear => (LINEAR_CLASS, vec![FIRST, SECOND], vec![SECOND, FIRST]),
            Kind::Angular => (ANGULAR_CLASS, vec![FIRST, SECOND], vec![SECOND, FIRST]),
            Kind::Diameter => (DIAMETER_CLASS, vec![FIRST], vec![FIRST]),
            Kind::Radial => (RADIAL_CLASS, vec![FIRST], vec![FIRST]),
        };
        Self {
            kind,
            primary_class,
            members,
            returns,
            ..Self::default()
        }
    }

    /// Write a reference to `target` of type `type_guid` in the frame's
    /// spelling.
    fn reference(&self, bytes: &mut Vec<u8>, target: u32, type_guid: &str) {
        if self.plain_references {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        } else {
            typed_local_reference(bytes, u64::from(target), type_guid);
        }
    }

    /// The stream bytes: the companion prefix, the frame, and the owner record
    /// that ends the companion's interval. Returns the bytes and the owner
    /// offset.
    fn stream(&self) -> (Vec<u8>, u64) {
        let mut bytes = vec![0; PAYLOAD];
        indexed_header(&mut bytes, self.primary_class, FRAME);
        bytes.extend_from_slice(&[self.head_fill, 0, 0, 0, 0, 0, 0, 0]);
        bytes.push(self.marker);
        let operand_count = u32::try_from(self.members.len() + 1).unwrap();
        bytes.extend_from_slice(&operand_count.to_le_bytes());
        self.reference(&mut bytes, self.null_target, self.null_type);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        for member in &self.members {
            self.reference(&mut bytes, *member, self.operand_type);
            bytes.extend_from_slice(&1u32.to_le_bytes());
        }
        match self.properties {
            Properties::Absent => bytes.push(0),
            Properties::Empty => {
                bytes.push(1);
                bytes.extend_from_slice(&0u32.to_le_bytes());
            }
            Properties::Genesis => {
                bytes.push(1);
                bytes.extend_from_slice(&1u32.to_le_bytes());
                lp_ascii(&mut bytes, "EntityGenesis");
                lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
                bytes.extend_from_slice(&GENESIS.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&annotation(self.kind));
        self.reference(&mut bytes, self.owner, self.owner_type);
        let count = self
            .stored_member_count
            .unwrap_or_else(|| u32::try_from(self.returns.len()).unwrap());
        bytes.extend_from_slice(&count.to_le_bytes());
        for member in &self.returns {
            self.reference(&mut bytes, *member, self.return_type);
        }
        bytes.push(self.end_of_primary);
        let paired_offset = u64::try_from(bytes.len()).unwrap();
        indexed_header(&mut bytes, self.paired_class, FRAME);
        bytes.extend_from_slice(&[0, 0, 0, self.paired_head_fill, 0, 0, 0, 0]);
        self.reference(&mut bytes, self.container, self.container_type);
        bytes.extend_from_slice(&[0; 11]);
        bytes.push(self.paired_fill);
        bytes.extend_from_slice(&self.scale.to_le_bytes());
        bytes.push(self.flag);
        bytes.push(self.after_flag);
        self.reference(&mut bytes, self.closing_container, self.container_type);
        let owner_offset = if self.end_at_paired {
            paired_offset
        } else {
            u64::try_from(bytes.len()).unwrap()
        };
        bytes.resize(bytes.len() + 64, 0);
        (bytes, owner_offset)
    }

    fn metastream(&self) -> Vec<u8> {
        let asset_settings = self.asset_settings.map(u64::from);
        let frame = [u64::from(FRAME)];
        let registered = |kind: Kind| {
            if self.kind == kind {
                &frame[..]
            } else {
                &[][..]
            }
        };
        crate::test_support::streams_fixture::design_metastream_with_magic(
            &[
                (
                    ASSET_SETTINGS,
                    "",
                    18,
                    "CommonData",
                    asset_settings.as_slice(),
                ),
                (LINEAR_FRAME, "", 0, "MSketch", registered(Kind::Linear)),
                (ANGULAR_FRAME, "", 0, "MSketch", registered(Kind::Angular)),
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
                (
                    SKETCH_TYPE,
                    "",
                    0,
                    "MSketch",
                    &[u64::from(SKETCH), u64::from(HEADERLESS_SKETCH)],
                ),
                (DIAMETER_FRAME, "", 0, "MSketch", registered(Kind::Diameter)),
                (RADIAL_FRAME, "", 0, "MSketch", registered(Kind::Radial)),
            ],
            TYPED_MAGIC,
        )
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
    pub(in crate::design::decode::dimension_frames) fn decode_with(
        &self,
        reader: fn(
            &DimensionDecodeInputs<'_>,
            &[DesignEntityHeader],
        ) -> Vec<DesignDimensionAnnotationFrame>,
    ) -> Vec<DesignDimensionAnnotationFrame> {
        let (bytes, owner_offset) = self.stream();
        let dimension = parameter(owner_offset, self.kind);
        let owners = [owner(owner_offset, dimension.record_index)];
        let companions = [companion()];
        let points = [point(FIRST), point(SECOND)];
        let parameters = [dimension];
        let headers = self
            .sketch_headers
            .iter()
            .map(|record| sketch(*record))
            .collect::<Vec<_>>();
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
            reader(&inputs, &headers)
        })
    }

    fn decode(&self) -> Vec<DesignDimensionAnnotationFrame> {
        self.decode_with(|inputs, entities| {
            decode_typed_dimension_frames(inputs, entities, &mut Vec::new()).unwrap()
        })
    }

    /// The codes of the losses that decoding the stream charges.
    fn losses(&self) -> Vec<cadmpeg_ir::report::loss::LossKind> {
        let (bytes, owner_offset) = self.stream();
        let dimension = parameter(owner_offset, self.kind);
        let owners = [owner(owner_offset, dimension.record_index)];
        let companions = [companion()];
        let points = [point(FIRST), point(SECOND)];
        let parameters = [dimension];
        let headers = [sketch(SKETCH)];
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
            let mut losses = Vec::new();
            decode_typed_dimension_frames(&inputs, &headers, &mut losses).unwrap();
            losses.into_iter().map(|loss| loss.code).collect()
        })
    }

    fn is_refused(&self) -> bool {
        self.decode().is_empty()
    }
}

fn parameter(owner_offset: u64, kind: Kind) -> DesignParameter {
    crate::design::decode::parameters::parse_design_parameter(&parameter_record(
        Some(OWNER),
        "1 mm",
        kind.source_kind(),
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

/// The annotation part of a frame of `kind`: the measurement, the 18-byte
/// text frame, the LP-UTF16 prefix and text, and the kind block. The linear
/// frame is a horizontal 1 cm dimension from `FIRST` at the origin to `SECOND`
/// at `(1, 0)`; the angular frame measures a right angle between two lines
/// through the origin; the radial and diameter frames measure a circle of
/// radius 1 cm about the origin.
fn annotation(kind: Kind) -> Vec<u8> {
    const ORIGIN: [f64; 3] = [0.0, 0.0, 0.0];
    const NORMAL: [f64; 3] = [0.0, 0.0, 1.0];
    const UNIT_U: [f64; 3] = [1.0, 0.0, 0.0];
    const UNIT_V: [f64; 3] = [0.0, 1.0, 0.0];
    const LINEAR_KIND_VALUE: u32 = 2;
    let push = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    };
    let mut bytes = Vec::new();
    let (text, text_position, mask) = match kind {
        Kind::Linear => {
            push(&mut bytes, &[0.0, -1.0, 0.0]);
            push(&mut bytes, &[1.0, -1.0, 0.0]);
            push(&mut bytes, &ORIGIN);
            push(&mut bytes, &[1.0, -1.0, 0.0]);
            bytes.push(0);
            push(&mut bytes, &[1.0]);
            push(&mut bytes, &UNIT_U);
            ("10.00 mm", [0.5, -1.0, 0.0], 0x40_0000u64)
        }
        Kind::Angular => {
            let arc = std::f64::consts::FRAC_1_SQRT_2 * 0.5;
            push(&mut bytes, &[std::f64::consts::FRAC_PI_2]);
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 2]);
            bytes.extend_from_slice(&0u32.to_le_bytes());
            push(&mut bytes, &UNIT_U);
            push(&mut bytes, &ORIGIN);
            push(&mut bytes, &UNIT_V);
            push(&mut bytes, &ORIGIN);
            push(&mut bytes, &[arc, arc, 0.0]);
            push(&mut bytes, &[0.5]);
            ("90.0 deg", [arc, arc, 0.0], 0x8000)
        }
        Kind::Diameter | Kind::Radial => {
            push(&mut bytes, &ORIGIN);
            push(&mut bytes, &NORMAL);
            push(&mut bytes, &UNIT_U);
            push(&mut bytes, &[1.0, 0.0, std::f64::consts::TAU]);
            push(&mut bytes, &ORIGIN);
            push(&mut bytes, &UNIT_U);
            bytes.push(u8::from(kind == Kind::Radial));
            push(&mut bytes, &[1.0]);
            if kind == Kind::Radial {
                ("10.00 mm", [1.5, 0.0, 0.0], 0x2_0000)
            } else {
                ("20.00 mm", [1.5, 0.0, 0.0], 0x1_0000)
            }
        }
    };
    bytes.push(0);
    for value in [0.0f32, 0.0, 0.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    lp_utf16(&mut bytes, "");
    lp_utf16(&mut bytes, text);
    push(&mut bytes, &text_position);
    if kind == Kind::Linear {
        bytes.extend_from_slice(&LINEAR_KIND_VALUE.to_le_bytes());
        push(&mut bytes, &[0.0, 0.0]);
    }
    bytes.extend_from_slice(&mask.to_le_bytes());
    bytes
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
        coordinates: if record_index == SECOND {
            Point2::new(1.0, 0.0)
        } else {
            Point2::new(0.0, 0.0)
        },
    })
    .unwrap()
}

/// The design entity header of a Sketch-module record.
fn sketch(record_index: u32) -> DesignEntityHeader {
    DesignEntityHeader {
        id: format!("{}:entity#{record_index}", crate::ids::native_scope(STREAM)),
        byte_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{record_index}"))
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
    assert_eq!(frame.annotation_bytes(), annotation(Kind::Linear));
    assert_eq!(
        View::f64_le_at(frame.annotation_bytes(), linear_measurement::VALUE),
        Some(1.0)
    );
    assert_eq!(
        frame.annotation_bytes()[linear_measurement::LEN + text_frame::STYLE_BYTE],
        0
    );
    assert_eq!(frame.byte_offset(), 16);
}

#[test]
fn a_frame_of_each_frame_type_is_read() {
    for kind in [Kind::Linear, Kind::Angular, Kind::Diameter, Kind::Radial] {
        let frames = Frame::of_kind(kind).decode();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].annotation_bytes(), annotation(kind));
    }
}

#[test]
fn an_eleven_byte_reference_frame_is_no_typed_frame() {
    assert!(Frame {
        plain_references: true,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_header_at_the_end_of_the_companion_keeps_the_native_dimension() {
    assert!(Frame {
        end_at_paired: true,
        ..Frame::default()
    }
    .is_refused());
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
fn each_property_block_form_is_read() {
    let empty = Frame {
        properties: Properties::Empty,
        ..Frame::default()
    }
    .decode();
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].entity_genesis(), None);
    let genesis = Frame {
        properties: Properties::Genesis,
        ..Frame::default()
    }
    .decode();
    assert_eq!(genesis.len(), 1);
    assert_eq!(genesis[0].entity_genesis(), Some(GENESIS));
}

#[test]
fn a_frame_of_one_measured_member_is_read() {
    let frame = Frame {
        members: vec![FIRST],
        returns: vec![FIRST],
        ..Frame::default()
    };
    assert_eq!(frame.decode().len(), 1);
}

#[test]
fn the_paired_flag_byte_one_is_read_and_charged() {
    let frames = Frame {
        flag: 1,
        ..Frame::default()
    }
    .decode();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].typed_paired_flag(), Some(1));
    let flagged = Frame {
        flag: 1,
        ..Frame::default()
    };
    assert_eq!(
        flagged.losses(),
        [crate::loss::F3dLossCode::DimensionPairedFlagUnread.kind()]
    );
    assert!(Frame::default().losses().is_empty());
}

#[test]
fn another_paired_flag_byte_keeps_the_native_dimension() {
    assert!(Frame {
        flag: 2,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn the_null_locus_names_record_zero_or_the_registered_asset_settings() {
    let registered = Frame {
        null_target: ASSET_SETTINGS_RECORD,
        ..Frame::default()
    };
    assert_eq!(registered.decode().len(), 1);
    let zero_unregistered = Frame {
        asset_settings: None,
        ..Frame::default()
    };
    assert_eq!(zero_unregistered.decode().len(), 1);
    assert!(Frame {
        null_target: ASSET_SETTINGS_RECORD,
        asset_settings: None,
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        null_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_asset_settings_record_that_is_sketch_geometry_is_no_null_locus() {
    assert!(Frame {
        null_target: FIRST,
        asset_settings: Some(FIRST),
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_head_off_its_fixed_values_keeps_the_native_dimension() {
    assert!(Frame {
        head_fill: 1,
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        marker: 0,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_count_out_of_range_keeps_the_native_dimension() {
    assert!(Frame {
        members: Vec::new(),
        returns: Vec::new(),
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        members: vec![FIRST, SECOND, FIRST],
        returns: vec![SECOND, FIRST, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_return_run_other_than_the_measured_members_keeps_the_native_dimension() {
    assert!(Frame {
        returns: vec![SECOND, SECOND],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_whose_type_is_not_its_target_type_keeps_the_native_dimension() {
    assert!(Frame {
        operand_type: OWNER_TYPE,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_that_is_no_decoded_sketch_geometry_keeps_the_native_dimension() {
    assert!(Frame {
        members: vec![FIRST, UNDECODED_POINT],
        returns: vec![UNDECODED_POINT, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        owner_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_to_no_decoded_owner_keeps_the_native_dimension() {
    assert!(Frame {
        owner: 999,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_member_count_other_than_the_measured_operands_keeps_the_native_dimension() {
    assert!(Frame {
        stored_member_count: Some(1),
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_return_member_whose_type_is_not_its_target_type_keeps_the_native_dimension() {
    assert!(Frame {
        return_type: OWNER_TYPE,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_primary_part_that_ends_on_a_nonzero_byte_keeps_the_native_dimension() {
    assert!(Frame {
        end_of_primary: 1,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_frame_type_of_another_dimension_kind_keeps_the_native_dimension() {
    assert!(Frame {
        primary_class: ANGULAR_CLASS,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_record_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        paired_class: ANGULAR_CLASS,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_sketch_container_reference_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        container_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_container_reference_to_a_record_with_no_sketch_header_keeps_the_native_dimension() {
    assert!(Frame {
        container: HEADERLESS_SKETCH,
        closing_container: HEADERLESS_SKETCH,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_container_reference_to_a_sketch_header_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        container: FIRST,
        closing_container: FIRST,
        container_type: POINT,
        sketch_headers: vec![SKETCH, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn two_different_sketch_container_references_keep_the_native_dimension() {
    assert!(Frame {
        closing_container: HEADERLESS_SKETCH,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_part_off_its_fixed_values_keeps_the_native_dimension() {
    for frame in [
        Frame {
            paired_head_fill: 1,
            ..Frame::default()
        },
        Frame {
            paired_fill: 1,
            ..Frame::default()
        },
        Frame {
            scale: 2.0,
            ..Frame::default()
        },
        Frame {
            after_flag: 1,
            ..Frame::default()
        },
    ] {
        assert!(frame.is_refused());
    }
}
