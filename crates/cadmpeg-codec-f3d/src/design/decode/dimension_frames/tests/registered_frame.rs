// SPDX-License-Identifier: Apache-2.0

use super::document_parameter::{annotation_frame, located, OWNER, SKETCH_ENTITY, STREAM};
use crate::design::test_support::{name_scope_references, parameter_record};
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};

const FRAME: u64 = 388;
pub(super) const SCOPE: u32 = 9;
pub(super) const OTHER_SCOPE: u32 = 10;
/// A record that the other scope lists as a reference member.
pub(super) const MEMBER: u32 = 600;
const LINEAR_FRAME_TYPE: &str = "8C780195-72C0-4a56-A911-E43AB14357F2";
pub(super) const FRAME_BASE_TYPE: &str = "0C3F3829-F0DB-4379-9479-CFEF71087971";
const OTHER_TYPE: &str = "11111111-2222-4333-8444-555555555555";

pub(super) fn owner(record_index: u32, byte_offset: u64) -> DesignParameterOwner {
    DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: cadmpeg_f3d_native::ids::native_design_parameter_owner_id(STREAM, byte_offset),
        byte_offset,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index,
        scope_record_index: SCOPE,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: byte_offset + 40,
        parameter_record_index: record_index + 1,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: record_index + 2,
    })
    .unwrap()
}

pub(super) fn companion(owner: u32, byte_offset: u64) -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#{}",
            cadmpeg_f3d_native::ids::native_scope(STREAM),
            owner + 2
        ),
        byte_offset,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        owner + 2,
        owner,
        std::num::NonZeroU64::MIN,
        byte_offset + 10,
    )
}

/// A circle of `radius` millimetres in the sketch entity `owner`.
pub(super) fn circle(record_index: u32, owner: u32, radius: f64) -> SketchCurveIdentity {
    use cadmpeg_ir::math::{Point3, Vector3};

    SketchCurveIdentity {
        id: format!(
            "{}:curve#{record_index}",
            cadmpeg_f3d_native::ids::native_scope(STREAM)
        ),
        record_index,
        owner_reference: Some(owner),
        geometry_group: None,
        class_tag: DesignClassTag::try_from("375".to_owned()).unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::MIN,
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::arc(
                Point3::new(f64::from(record_index), 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
                0.0,
                std::f64::consts::TAU,
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(false),
    }
}

pub(super) fn sketch_header() -> DesignEntityHeader {
    DesignEntityHeader {
        id: format!(
            "{}:entity#{SKETCH_ENTITY}",
            cadmpeg_f3d_native::ids::native_scope(STREAM)
        ),
        byte_offset: 0,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(format!(
            "0_{SKETCH_ENTITY}"
        ))
        .unwrap(),
        class_tag: DesignClassTag::try_from("269".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    }
}

/// The byte offsets of the frames read from a stream whose dimension frame
/// follows the parameter of an earlier owner of the same scope and a reference
/// member of another scope, which ends the payload of that owner's companion.
/// The type table registers the frame's record to `frame_type`. `scoped` states
/// whether the scope record of the owners is stored.
fn decode(frame_type: &str, scoped: bool) -> (Vec<u64>, u64) {
    decode_measuring(frame_type, scoped, "Linear Dimension-2", &[])
}

/// The offsets that [`decode`] gives where the parameter of the frame has the
/// source kind `kind` and measures 1 mm, and the sketch holds `circles`.
fn decode_measuring(
    frame_type: &str,
    scoped: bool,
    kind: &str,
    circles: &[SketchCurveIdentity],
) -> (Vec<u64>, u64) {
    let mut bytes = parameter_record(
        Some(OWNER + 10),
        "1 mm",
        "Linear Dimension-2",
        Some("mm"),
        "p",
        0.1,
    );
    let member_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 16, 0);
    let frame_offset = u64::try_from(bytes.len()).unwrap();
    let class_tag = bytes.len() + 4;
    annotation_frame(&mut bytes);
    bytes[class_tag..class_tag + 3].copy_from_slice(b"256");
    let owner_offset = u64::try_from(bytes.len()).unwrap();
    bytes.resize(bytes.len() + 64, 0);

    let parameter = |owner: u32, byte_offset: u64| {
        let record = parameter_record(
            Some(owner),
            "1 mm",
            if owner == OWNER {
                kind
            } else {
                "Linear Dimension-2"
            },
            Some("mm"),
            "p",
            0.1,
        );
        let mut parameter = located(&record, byte_offset);
        parameter.record_index = owner + 1;
        parameter
    };
    let scope = |record_index: u32| {
        DesignParameterScope::try_empty(
            &format!(
                "{}:scope#{record_index}",
                cadmpeg_f3d_native::ids::native_scope(STREAM)
            ),
            DesignFeatureKind::Sketch,
            record_index,
        )
        .unwrap()
    };
    let mut other = scope(OTHER_SCOPE);
    name_scope_references(&mut other, [MEMBER]);
    let mut scopes = vec![other];
    if scoped {
        scopes.push(scope(SCOPE));
    }
    let member = DesignRecordHeader {
        id: format!(
            "{}:record#{MEMBER}",
            cadmpeg_f3d_native::ids::native_scope(STREAM)
        ),
        record_index: MEMBER,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        byte_offset: member_offset,
    };
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(frame_type, FRAME_BASE_TYPE, 3, "Fusion", &[FRAME])],
        &[(FRAME, frame_offset)],
    );
    let archive = super::registered_null_locus::archive_with_metastream(&bytes, Some(&meta));
    let offsets = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let inputs = super::super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &[
                parameter(OWNER + 10, 0),
                parameter(OWNER, owner_offset + 10),
            ],
            owners: &[owner(OWNER + 10, 0), owner(OWNER, owner_offset)],
            companions: &[
                companion(OWNER + 10, 0),
                companion(OWNER, owner_offset + 20),
            ],
            scopes: &scopes,
            headers: &[member],
            points: &[],
            curves: circles,
        };
        super::super::decode_dimension_annotation_frames(&inputs, &[sketch_header()])
            .unwrap()
            .0
            .iter()
            .map(|frame| {
                assert_eq!(frame.companion_record_index, None);
                assert_eq!(frame.governing_owner_record_index, OWNER);
                assert_eq!(frame.governing_companion_record_index, OWNER + 2);
                frame.byte_offset()
            })
            .collect()
    });
    (offsets, frame_offset)
}

fn unread(frame_type: &str, count: u32, read: &[u64]) -> Vec<u64> {
    const START: usize = 32;
    let mut bytes = vec![0; START];
    annotation_frame(&mut bytes);
    bytes[START + 4..START + 7].copy_from_slice(b"256");
    bytes[START + 20..START + 24].copy_from_slice(&count.to_le_bytes());
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(frame_type, FRAME_BASE_TYPE, 3, "Fusion", &[FRAME])],
        &[(FRAME, u64::try_from(START).unwrap())],
    );
    let archive = super::registered_null_locus::archive_with_metastream(&bytes, Some(&meta));
    let scope = cadmpeg_f3d_native::ids::native_scope(STREAM);
    let read = read.iter().map(|at| (scope.as_str(), *at)).collect();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        super::super::unread_dimension_frames(scan, &read, &std::collections::HashSet::new())
            .unwrap()
            .into_iter()
            .flat_map(|(stream, offsets)| {
                assert_eq!(stream, scope);
                offsets
            })
            .collect()
    })
}

#[test]
fn a_registered_dimension_frame_that_no_record_reads_is_reported() {
    assert_eq!(unread(LINEAR_FRAME_TYPE, 1, &[]), [32]);
    assert_eq!(unread(LINEAR_FRAME_TYPE, 1, &[31]), [32]);
    assert!(unread(LINEAR_FRAME_TYPE, 1, &[32]).is_empty());
}

#[test]
fn a_record_of_another_type_or_without_a_frame_head_is_not_reported() {
    assert!(unread(OTHER_TYPE, 1, &[]).is_empty());
    for count in [0, 65] {
        assert!(unread(LINEAR_FRAME_TYPE, count, &[]).is_empty());
    }
}

#[test]
fn a_registered_dimension_frame_outside_the_companion_intervals_is_read() {
    let (offsets, frame_offset) = decode(LINEAR_FRAME_TYPE, true);
    assert_eq!(offsets, [frame_offset]);
}

#[test]
fn a_frame_of_another_registered_type_outside_the_intervals_stays_unread() {
    assert!(decode(OTHER_TYPE, true).0.is_empty());
}

#[test]
fn a_registered_dimension_frame_of_an_owner_without_a_scope_stays_unread() {
    assert!(decode(LINEAR_FRAME_TYPE, false).0.is_empty());
}

#[test]
fn a_registered_radial_frame_leaves_a_size_that_circles_share_to_the_companion() {
    let circles = |radii: &[(u32, f64)]| {
        (900..)
            .zip(radii)
            .map(|(index, (owner, radius))| circle(index, *owner, *radius))
            .collect::<Vec<_>>()
    };
    let read = |kind: &str, radii: &[(u32, f64)]| {
        let (offsets, frame_offset) =
            decode_measuring(LINEAR_FRAME_TYPE, true, kind, &circles(radii));
        offsets == [frame_offset]
    };
    let own = SKETCH_ENTITY;
    let shared = [(own, 1.0), (own, 1.0)];
    assert!(!read("Radius Dimension-2", &shared));
    assert!(!read("Diameter Dimension-2", &[(own, 0.5), (own, 0.5)]));
    // One circle of the size, or a second one in another sketch.
    assert!(read("Radius Dimension-2", &[(own, 1.0), (own, 2.0)]));
    assert!(read("Radius Dimension-2", &[(own, 1.0), (own + 1, 1.0)]));
    // Another measure of the frame's parameter.
    assert!(read("Diameter Dimension-2", &shared));
    assert!(read("Linear Dimension-2", &shared));
}
