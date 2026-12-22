// SPDX-License-Identifier: Apache-2.0
//! The motion and the limits that a joint states from the six freedom slots of
//! its joint record and its motion record.

use std::f64::consts::PI;
use std::io::{Cursor, Write};

use super::*;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};

const JOINT_TYPE: &str = "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5";
const MOTION_TYPE: &str = "8C188F11-5D1B-4E1C-8E87-AF7214CA3C83";
const JOINT: u32 = 10;
const SCOPE: u32 = 11;
const MOTION: u32 = 20;
/// The freedom code of each slot of a joint that is not a ball joint.
const CODES: [u32; 6] = [0, 1, 2, 6, 7, 8];

/// One freedom, with values in radians or centimetres.
#[derive(Clone, Copy, Default)]
struct Freedom {
    code: u32,
    /// The minimum, the maximum and the rest of an enabled range.
    range: Option<[f64; 3]>,
    /// The expression that drives the freedom, and its value.
    driven: Option<(&'static str, f64)>,
}

fn free(code: u32) -> Freedom {
    Freedom {
        code,
        ..Freedom::default()
    }
}

/// The parent run with one parent, and an absent property block.
fn parents(out: &mut Vec<u8>, parent: u32) {
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(out, u64::from(parent));
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.push(0);
}

/// The six slots, where `lane` writes the content of a filled slot.
fn slots(out: &mut Vec<u8>, freedoms: &[Freedom], lane: impl Fn(&mut Vec<u8>, Freedom)) {
    for code in CODES {
        let freedom = freedoms.iter().find(|freedom| freedom.code == code);
        out.extend_from_slice(&u32::from(freedom.is_some()).to_le_bytes());
        if let Some(freedom) = freedom {
            lane(out, *freedom);
        }
    }
}

/// The version-5 joint record of `docs/formats/f3d.md`, "Joint freedoms".
fn joint_record(out: &mut Vec<u8>, freedoms: &[Freedom]) {
    indexed_header(out, *b"331", JOINT);
    parents(out, SCOPE);
    slots(out, freedoms, |out, freedom| {
        push_reference_u64(out, u64::from(JOINT));
        let enabled = u8::from(freedom.range.is_some());
        out.extend_from_slice(&[enabled; 3]);
        out.extend_from_slice(&[0; 9]);
        let [minimum, maximum, rest] = freedom.range.unwrap_or_default();
        for value in [maximum, minimum, rest] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&freedom.code.to_le_bytes());
    });
}

/// The version-3 motion record of the same section, with one child reference
/// for each filled slot.
fn motion_record(out: &mut Vec<u8>, freedoms: &[Freedom]) {
    indexed_header(out, *b"368", MOTION);
    parents(out, JOINT);
    out.extend_from_slice(&u32::try_from(freedoms.len()).unwrap().to_le_bytes());
    for child in (30_u64..).take(freedoms.len()) {
        push_reference_u64(out, child);
    }
    out.extend_from_slice(&[0; 4]);
    slots(out, freedoms, |out, freedom| {
        out.push(0);
        let (expression, value) = freedom.driven.unwrap_or_default();
        lp_utf16(out, expression);
        let maximum = match freedom.range {
            Some([_, maximum, _]) if freedom.code < 3 => maximum,
            _ => PI,
        };
        out.extend_from_slice(&maximum.to_le_bytes());
        let word: u32 = if freedom.driven.is_some() { 2 } else { 3 };
        out.extend_from_slice(&word.to_le_bytes());
        out.extend_from_slice(&freedom.code.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    });
}

fn record_type(offset: u64, guid: &str, version: u32, entity: u32) -> SegmentType {
    SegmentType::try_new(
        format!("f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#{offset}"),
        SegmentTypeData {
            byte_offset: offset,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: offset,
            base_type_guid: BaseTypeGuid::Absent,
            version,
            version_offset: offset,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(vec![u64::from(entity)]),
        },
    )
    .unwrap()
}

/// The motion and the limits that the joint feature states.
fn stated(freedoms: &[Freedom]) -> (JointMotion, Vec<AxisLimits>) {
    let mut bulk = Vec::new();
    joint_record(&mut bulk, freedoms);
    indexed_header(&mut bulk, *b"285", SCOPE);
    bulk.extend_from_slice(&[0; 10]);
    push_reference_u64(&mut bulk, u64::from(JOINT));
    motion_record(&mut bulk, freedoms);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, options);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", options)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let scopes = [DesignParameterScope::empty(
        &scope(SCOPE),
        DesignFeatureKind::Assemble,
        SCOPE,
    )];
    let types = [
        record_type(0, JOINT_TYPE, 5, JOINT),
        record_type(1, MOTION_TYPE, 3, MOTION),
    ];
    let (motions, _) = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::decode::joint_motion::decode_joint_motions(scan, &scopes, &types)
    })
    .unwrap();
    let [motion] = motions.as_slice() else {
        panic!("one motion: {motions:?}")
    };

    let origin = |name: &str| {
        connector(
            Operand::occurrence(occurrence(name), format!("{name}-origin"), Vec::new()),
            STORED,
        )
    };
    let fixed = JointForm::Fixed {
        angle: finite(0.0),
        offset: [finite(0.0); 3],
        limits: None,
    };
    let joint = joint("slots", SCOPE, fixed, [origin("a"), origin("b")]);
    let mut features = [unresolved("slots", &joint)];
    restate(
        &mut features,
        &[joint],
        &[(
            SCOPE,
            Source {
                motion: Some(motion),
                ..Source::default()
            },
        )],
    );
    let JointKind::Motion { motion, limits, .. } = &the_joint(&features[0]).kind else {
        panic!("a motion")
    };
    (motion.clone(), limits.clone())
}

fn rotation(axis: FrameAxis, minimum: f64, maximum: f64, rest: f64) -> AxisLimits {
    let angle = |value| Some(Dimension::Literal(Angle::new(value).unwrap()));
    AxisLimits::Rotation {
        axis,
        limits: Some(Bounds {
            min: angle(minimum),
            max: angle(maximum),
        }),
        rest: angle(rest),
    }
}

/// `values` in millimetres.
fn translation(axis: FrameAxis, minimum: f64, maximum: f64, rest: f64) -> AxisLimits {
    let length = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
    AxisLimits::Translation {
        axis,
        limits: Some(Bounds {
            min: length(minimum),
            max: length(maximum),
        }),
        rest: length(rest),
    }
}

/// A rotation about z from -0.5 to 1.25 radians, at rest at 0.25.
const LIMITED_ROTATION: Freedom = Freedom {
    code: 2,
    range: Some([-0.5, 1.25, 0.25]),
    driven: None,
};

/// A translation from -2.5 to 7.5 mm, at rest at 5 mm.
fn limited_translation(code: u32) -> Freedom {
    Freedom {
        range: Some([-0.25, 0.75, 0.5]),
        ..free(code)
    }
}

#[test]
fn a_cylindrical_joint_with_two_ranges_states_both() {
    assert_eq!(
        stated(&[LIMITED_ROTATION, limited_translation(8)]),
        (
            JointMotion::Cylindrical { axis: FrameAxis::Z },
            vec![
                rotation(FrameAxis::Z, -0.5, 1.25, 0.25),
                translation(FrameAxis::Z, -2.5, 7.5, 5.0),
            ]
        )
    );
}

#[test]
fn a_pin_slot_joint_with_two_ranges_states_both() {
    assert_eq!(
        stated(&[LIMITED_ROTATION, limited_translation(6)]),
        (
            JointMotion::PinSlot {
                axis: FrameAxis::Z,
                slide: FrameAxis::X,
            },
            vec![
                rotation(FrameAxis::Z, -0.5, 1.25, 0.25),
                translation(FrameAxis::X, -2.5, 7.5, 5.0),
            ]
        )
    );
}

#[test]
fn a_planar_joint_keeps_its_kind_where_two_of_its_freedoms_are_driven() {
    let driven = |code, expression, value| Freedom {
        driven: Some((expression, value)),
        ..free(code)
    };
    assert_eq!(
        stated(&[driven(2, "0.5 rad", 0.5), free(6), driven(7, "3 mm", 0.3)]),
        (JointMotion::Planar { axis: FrameAxis::Z }, Vec::new())
    );
}

#[test]
fn a_joint_with_one_freedom_names_its_axis() {
    for (code, motion) in [
        (0, JointMotion::Revolute { axis: FrameAxis::X }),
        (1, JointMotion::Revolute { axis: FrameAxis::Y }),
        (2, JointMotion::Revolute { axis: FrameAxis::Z }),
        (6, JointMotion::Slider { axis: FrameAxis::X }),
        (7, JointMotion::Slider { axis: FrameAxis::Y }),
        (8, JointMotion::Slider { axis: FrameAxis::Z }),
    ] {
        assert_eq!(stated(&[free(code)]), (motion, Vec::new()), "code {code}");
    }
}
