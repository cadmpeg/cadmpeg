// SPDX-License-Identifier: Apache-2.0
//! A typed-reference dimension frame in a synthetic Design stream, with
//! the stored values each test changes.

use crate::design::decode::dimension_frames::typed::decode_typed_dimension_frames;
use crate::design::decode::dimension_frames::DimensionDecodeInputs;
use crate::design::test_support::parameter_record;
use crate::test_support::zip_fixture::manifest_archive;
use crate::test_support::{indexed_header, lp_utf16, typed_local_reference};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchPoint, SketchPointDraft};
use cadmpeg_ir::math::Point2;
use std::collections::HashSet;

pub(crate) const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
pub(crate) const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
pub(crate) const ASSET_SETTINGS: &str = "23FD63FB-4EBE-4c85-A42B-5D9809AA3499";
pub(crate) const LINEAR_FRAME: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
pub(crate) const ANGULAR_FRAME: &str = "6EEAFDE5-59C4-424D-8EBE-77CDBC562017";
pub(crate) const DIAMETER_FRAME: &str = "664AD49F-207F-4CD5-8555-DD269E9F09EA";
pub(crate) const RADIAL_FRAME: &str = "8EDAC24D-35D4-4591-B8E7-B3EA081C9DF0";
pub(crate) const PAIRED: &str = "855F0A64-6286-4FFC-B918-BC394F600107";
pub(crate) const POINT: &str = "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB";
pub(crate) const OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
pub(crate) const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
pub(crate) const LINEAR_CLASS: [u8; 3] = *b"257";
pub(crate) const ANGULAR_CLASS: [u8; 3] = *b"258";
pub(crate) const PAIRED_CLASS: [u8; 3] = *b"259";
pub(crate) const DIAMETER_CLASS: [u8; 3] = *b"263";
pub(crate) const RADIAL_CLASS: [u8; 3] = *b"264";
/// A serializer magic of the generation that writes typed references.
pub(crate) const TYPED_MAGIC: u32 = 134_222_000;
pub(crate) const ASSET_SETTINGS_RECORD: u32 = 4;
pub(crate) const FRAME: u32 = 233;
pub(crate) const OWNER: u32 = 70;
pub(crate) const UNGOVERNED_OWNER: u32 = 71;
pub(crate) const COMPANION: u32 = 72;
pub(crate) const SKETCH: u32 = 201;
pub(crate) const HEADERLESS_SKETCH: u32 = 203;
pub(crate) const FIRST: u32 = 192;
pub(crate) const SECOND: u32 = 194;
pub(crate) const UNDECODED_POINT: u32 = 196;
/// The payload offset of a companion whose timestamp is at offset 0.
pub(crate) const PAYLOAD: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Linear,
    Angular,
    Diameter,
    Radial,
}

impl Kind {
    pub(crate) fn source_kind(self) -> &'static str {
        match self {
            Self::Linear => "Linear Dimension-2",
            Self::Angular => "Angular Dimension-2",
            Self::Diameter => "Diameter Dimension-2",
            Self::Radial => "Radial Dimension-2",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Properties {
    Absent,
}

/// Reads the frames of a document whose dimensions of the given companions have
/// another record.
type FrameReader = fn(
    &DimensionDecodeInputs<'_>,
    &[DesignEntityHeader],
    &HashSet<(&str, u32)>,
) -> Vec<DesignDimensionAnnotationFrame>;

#[derive(Clone)]
pub(crate) struct Frame {
    pub(crate) kind: Kind,
    pub(crate) plain_references: bool,
    pub(crate) end_after_paired: Option<u64>,
    pub(crate) primary_class: [u8; 3],
    pub(crate) head_fill: u8,
    pub(crate) marker: u8,
    pub(crate) null_target: u32,
    pub(crate) null_type: &'static str,
    pub(crate) asset_settings: Option<u32>,
    pub(crate) members: Vec<u32>,
    pub(crate) operand_type: &'static str,
    pub(crate) properties: Properties,
    pub(crate) owner: u32,
    pub(crate) owner_type: &'static str,
    pub(crate) owner_registration: &'static str,
    /// The companion whose payload holds the frame, if one does.
    pub(crate) holding_companion: Option<u32>,
    pub(crate) payload_shortfall: u64,
    pub(crate) stored_member_count: Option<u32>,
    pub(crate) returns: Vec<u32>,
    pub(crate) return_type: &'static str,
    pub(crate) end_of_primary: u8,
    pub(crate) paired_class: [u8; 3],
    pub(crate) paired_head_fill: u8,
    pub(crate) container: u32,
    pub(crate) container_type: &'static str,
    pub(crate) closing_container: u32,
    pub(crate) paired_fill: u8,
    pub(crate) scale: f32,
    pub(crate) flag: u8,
    pub(crate) after_flag: u8,
    pub(crate) sketch_headers: Vec<u32>,
    /// Whether the record index holds the frame.
    pub(crate) indexed: bool,
    /// The record index of the paired part, where a primary row of the record
    /// index holds that part.
    pub(crate) paired_record: Option<u32>,
    /// The record index of a copy of the frame that follows it.
    pub(crate) copy: Option<u32>,
    /// The offset of the parameter owner, where it is not the end of the
    /// stored frame.
    pub(crate) owner_at: Option<u64>,
    /// A record without typed references states the dimension.
    pub(crate) stated: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            kind: Kind::Linear,
            plain_references: false,
            end_after_paired: None,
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
            owner_registration: OWNER_TYPE,
            holding_companion: Some(COMPANION),
            payload_shortfall: 0,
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
            indexed: true,
            paired_record: None,
            copy: None,
            owner_at: None,
            stated: false,
        }
    }
}

impl Frame {
    pub(crate) fn of_kind(kind: Kind) -> Self {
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

    pub(crate) fn reference(&self, bytes: &mut Vec<u8>, target: u32, type_guid: &str) {
        if self.plain_references {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        } else {
            typed_local_reference(bytes, u64::from(target), type_guid);
        }
    }

    /// The bytes, the offset of the parameter owner, and the offset of the
    /// paired header.
    pub(crate) fn stream(&self) -> (Vec<u8>, u64, u64) {
        let mut bytes = vec![0; PAYLOAD];
        let paired_offset = self.record(&mut bytes, FRAME);
        if let Some(copy) = self.copy {
            self.record(&mut bytes, copy);
        }
        let owner_offset = self.end_after_paired.map_or_else(
            || u64::try_from(bytes.len()).unwrap(),
            |length| paired_offset + length,
        );
        bytes.resize(bytes.len() + 64, 0);
        (bytes, owner_offset, paired_offset)
    }

    /// The length of one stored frame.
    pub(crate) fn length(&self) -> u64 {
        let mut bytes = Vec::new();
        self.record(&mut bytes, FRAME);
        u64::try_from(bytes.len()).unwrap()
    }

    fn record(&self, bytes: &mut Vec<u8>, record_index: u32) -> u64 {
        indexed_header(bytes, self.primary_class, record_index);
        bytes.extend_from_slice(&[self.head_fill, 0, 0, 0, 0, 0, 0, 0]);
        bytes.push(self.marker);
        let operand_count = u32::try_from(self.members.len() + 1).unwrap();
        bytes.extend_from_slice(&operand_count.to_le_bytes());
        self.reference(bytes, self.null_target, self.null_type);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        for member in &self.members {
            self.reference(bytes, *member, self.operand_type);
            bytes.extend_from_slice(&1u32.to_le_bytes());
        }
        match self.properties {
            Properties::Absent => bytes.push(0),
        }
        bytes.extend_from_slice(&annotation(self.kind));
        self.reference(bytes, self.owner, self.owner_type);
        let count = self
            .stored_member_count
            .unwrap_or_else(|| u32::try_from(self.returns.len()).unwrap());
        bytes.extend_from_slice(&count.to_le_bytes());
        for member in &self.returns {
            self.reference(bytes, *member, self.return_type);
        }
        bytes.push(self.end_of_primary);
        let paired_offset = u64::try_from(bytes.len()).unwrap();
        indexed_header(
            bytes,
            self.paired_class,
            self.paired_record.unwrap_or(record_index),
        );
        bytes.extend_from_slice(&[0, 0, 0, self.paired_head_fill, 0, 0, 0, 0]);
        self.reference(bytes, self.container, self.container_type);
        bytes.extend_from_slice(&[0; 11]);
        bytes.push(self.paired_fill);
        bytes.extend_from_slice(&self.scale.to_le_bytes());
        bytes.push(self.flag);
        bytes.push(self.after_flag);
        self.reference(bytes, self.closing_container, self.container_type);
        paired_offset
    }

    pub(crate) fn metastream(&self) -> Vec<u8> {
        let (_, _, paired_offset) = self.stream();
        let mut primary = vec![(u64::from(FRAME), u64::try_from(PAYLOAD).unwrap())];
        let mut secondary = Vec::new();
        match self.paired_record {
            Some(paired) => primary.push((u64::from(paired), paired_offset)),
            None => secondary.push((u64::from(FRAME), paired_offset)),
        }
        if let Some(copy) = self.copy {
            let copy = u64::from(copy);
            primary.push((copy, u64::try_from(PAYLOAD).unwrap() + self.length()));
            secondary.push((copy, paired_offset + self.length()));
        }
        let paired = self.paired_record.map(u64::from);
        let asset_settings = self.asset_settings.map(u64::from);
        let frame = std::iter::once(FRAME)
            .chain(self.copy)
            .map(u64::from)
            .collect::<Vec<_>>();
        let mut owners = vec![u64::from(UNGOVERNED_OWNER)];
        let mut sketches = vec![u64::from(SKETCH), u64::from(HEADERLESS_SKETCH)];
        if self.owner_registration == OWNER_TYPE {
            owners.insert(0, u64::from(OWNER));
        } else if self.owner_registration == SKETCH_TYPE {
            sketches.push(u64::from(OWNER));
        }
        let registered = |class: [u8; 3]| {
            if self.primary_class == class {
                &frame[..]
            } else {
                &[][..]
            }
        };
        crate::test_support::streams_fixture::design_metastream_with_index(
            &[
                (
                    ASSET_SETTINGS,
                    "",
                    18,
                    "CommonData",
                    asset_settings.as_slice(),
                ),
                (LINEAR_FRAME, "", 0, "MSketch", registered(LINEAR_CLASS)),
                (ANGULAR_FRAME, "", 0, "MSketch", registered(ANGULAR_CLASS)),
                (PAIRED, "", 0, "MSketch", paired.as_slice()),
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
                (OWNER_TYPE, "", 0, "Design", &owners),
                (SKETCH_TYPE, "", 0, "MSketch", &sketches),
                (DIAMETER_FRAME, "", 0, "MSketch", registered(DIAMETER_CLASS)),
                (RADIAL_FRAME, "", 0, "MSketch", registered(RADIAL_CLASS)),
            ],
            if self.indexed {
                (&primary, &secondary)
            } else {
                (&[], &[])
            },
            TYPED_MAGIC,
        )
    }

    pub(crate) fn archive(&self, bulk: &[u8]) -> Vec<u8> {
        manifest_archive(&[(STREAM, bulk), (META, &self.metastream())])
    }

    pub(crate) fn decode_with(&self, reader: FrameReader) -> Vec<DesignDimensionAnnotationFrame> {
        let (bytes, owner_offset, _) = self.stream();
        let dimension = parameter(owner_offset, self.kind);
        let owners = [owner(
            OWNER,
            self.owner_at.unwrap_or(owner_offset),
            dimension.record_index,
            COMPANION,
        )];
        let companions = self.holder();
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
            let stated = self
                .stated
                .then(|| (native_stream(owners[0].id()).unwrap(), COMPANION));
            reader(&inputs, &headers, &stated.into_iter().collect())
        })
    }

    pub(crate) fn decode(&self) -> Vec<DesignDimensionAnnotationFrame> {
        self.decode_with(|inputs, entities, stated| {
            decode_typed_dimension_frames(inputs, entities, stated, &mut Vec::new()).unwrap()
        })
    }

    pub(crate) fn losses(&self) -> Vec<cadmpeg_ir::report::loss::LossKind> {
        let (bytes, owner_offset, _) = self.stream();
        let dimension = parameter(owner_offset, self.kind);
        let owners = [owner(
            OWNER,
            owner_offset,
            dimension.record_index,
            COMPANION,
        )];
        let companions = self.holder();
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
            decode_typed_dimension_frames(&inputs, &headers, &HashSet::new(), &mut losses).unwrap();
            losses.into_iter().map(|loss| loss.code).collect()
        })
    }

    fn holder(&self) -> Vec<DesignParameterCompanion> {
        let (_, owner_offset, _) = self.stream();
        self.holding_companion
            .map(|holder| companion(holder, owner_offset - self.payload_shortfall))
            .into_iter()
            .collect()
    }

    pub(crate) fn native(&self) -> cadmpeg_f3d_native::native::F3dNative {
        let (_, owner_offset, _) = self.stream();
        let dimension = parameter(owner_offset, self.kind);
        cadmpeg_f3d_native::native::F3dNative {
            design_parameter_owners: vec![owner(
                OWNER,
                owner_offset,
                dimension.record_index,
                COMPANION,
            )],
            design_parameters: vec![dimension],
            design_parameter_companions: self.holder(),
            sketch_points: vec![point(FIRST), point(SECOND)],
            design_entity_headers: vec![sketch(SKETCH)],
            design_dimension_annotation_frames: self.decode(),
            ..Default::default()
        }
    }
}

pub(crate) fn parameter(owner_offset: u64, kind: Kind) -> DesignParameter {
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

pub(crate) fn owner(
    record_index: u32,
    owner_offset: u64,
    parameter_record_index: u32,
    companion_record_index: u32,
) -> DesignParameterOwner {
    DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: cadmpeg_f3d_native::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 40,
        parameter_record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index,
    })
    .unwrap()
}

pub(crate) fn unscoped_owner(
    record_index: u32,
    owner_offset: u64,
    parameter_record_index: u32,
    companion_record_index: u32,
) -> DesignParameterOwner {
    DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: cadmpeg_f3d_native::ids::native_design_parameter_owner_id(STREAM, owner_offset),
        byte_offset: owner_offset,
        frame_length: 68,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index,
        scope_record_index: 0,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: owner_offset + 100,
        parameter_record_index,
        owned_ordinal: 0,
        variant: None,
        companion_record_index,
    })
    .unwrap()
}

pub(crate) fn annotation_of(
    byte_offset: u64,
    owner: u32,
    sketch: u32,
) -> DesignDimensionAnnotationFrame {
    DesignDimensionAnnotationFrame::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!(
                "{}:design-dimension-annotation-frame#{byte_offset}",
                cadmpeg_f3d_native::ids::native_scope(STREAM)
            ),
            companion_record_index: None,
            governing_companion_record_index: COMPANION,
            byte_offset,
            class_tag: "298".to_owned().try_into().unwrap(),
            record_index: FRAME,
            frame_length: 59,
            operands: vec![
                cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: None,
                    geometry_reference_offset: byte_offset + 25,
                    role: 9,
                    role_offset: byte_offset + 35,
                },
            ],
            entity_genesis: None,
            metadata_absent: true,
            annotation_bytes: Vec::new(),
            annotation_byte_offset: byte_offset + 40,
            governing_owner_record_index: owner,
            governing_owner_reference_offset: byte_offset + 41,
            return_members: Vec::new(),
            paired_class_tag: "287".to_owned().try_into().unwrap(),
            paired_byte_offset: byte_offset + 59,
            owner_reference: sketch,
            owner_reference_offset: byte_offset + 79,
        },
    )
    .unwrap()
}

pub(crate) fn companion(record_index: u32, owner_offset: u64) -> DesignParameterCompanion {
    let start = u64::try_from(PAYLOAD).unwrap();
    DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#{record_index}",
            cadmpeg_f3d_native::ids::native_scope(STREAM)
        ),
        0,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        record_index,
        OWNER,
        std::num::NonZeroU64::MIN,
        0,
    )
    .bound(
        cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(
            start,
            owner_offset - start,
            Vec::new(),
        ),
    )
}

/// The annotation part of a frame of `kind`: the measurement, the 18-byte
/// text frame, the LP-UTF16 prefix and text, and the kind block. The linear
/// frame is a horizontal 1 cm dimension from `FIRST` at the origin to `SECOND`
/// at `(1, 0)`; the angular frame measures a right angle between two lines
/// through the origin; the radial and diameter frames measure a circle of
/// radius 1 cm about the origin.
pub(crate) fn annotation(kind: Kind) -> Vec<u8> {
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

pub(crate) fn point(record_index: u32) -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        class_tag: "260".to_owned().try_into().unwrap(),
        coordinates: if record_index == SECOND {
            Point2::new(1.0, 0.0)
        } else {
            Point2::new(0.0, 0.0)
        },
        ..crate::design::test_support::sketch_point_draft(
            format!(
                "{}:sketch-point#{record_index}",
                cadmpeg_f3d_native::ids::native_scope(STREAM)
            ),
            record_index,
        )
    })
    .unwrap()
}

pub(crate) fn sketch(record_index: u32) -> DesignEntityHeader {
    DesignEntityHeader {
        id: format!(
            "{}:entity#{record_index}",
            cadmpeg_f3d_native::ids::native_scope(STREAM)
        ),
        byte_offset: 0,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(format!(
            "0_{record_index}"
        ))
        .unwrap(),
        class_tag: DesignClassTag::try_from("262".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    }
}
