// SPDX-License-Identifier: Apache-2.0

use super::curves::curve_record_head;
use crate::design::decode::sketch::{
    decode_derived_sketch_point_record, decode_sketch_point_companion, decode_sketch_point_record,
    is_derived_sketch_point_type, SKETCH_CONTAINER_TYPE_GUID, SKETCH_POINT_COMPANION_TYPE,
    SKETCH_POINT_TYPE_GUID,
};
use crate::records::sketch_geometry::{
    SketchPointClosure, SketchPointCompanion, SketchPointCompanionReferenceEncoding,
    SketchPointRecordForm,
};
use crate::test_support::lp_ascii;
use std::collections::HashMap;

const POINT: u32 = 41;
const COMPANION: u32 = 43;
const OWNER: u32 = 17;
const LINE: &str = "DCA267ED-D615-4934-B64F-AD805E8003E2";
const ARC: &str = "F0130424-8B7E-4092-93C9-1CA807482534";

fn push_header(out: &mut Vec<u8>, class_tag: &str, record_index: u32) {
    out.extend_from_slice(&u32::try_from(class_tag.len()).unwrap().to_le_bytes());
    out.extend_from_slice(class_tag.as_bytes());
    out.extend_from_slice(&record_index.to_le_bytes());
}

fn push_reference(out: &mut Vec<u8>, target: u32, type_guid: Option<&str>) {
    out.push(1);
    out.extend_from_slice(&u64::from(target).to_le_bytes());
    if let Some(type_guid) = type_guid {
        lp_ascii(out, type_guid);
    }
    out.extend_from_slice(&[0; 2]);
}

fn tagged_point_payload(
    version: u32,
    inline_typed: bool,
    selector: u64,
    state: u8,
    padded_paired_reference: bool,
) -> Vec<u8> {
    let mut payload = Vec::new();
    push_header(&mut payload, "257", POINT);
    payload.extend_from_slice(&[0; 9]);
    payload.push(1);
    payload.extend_from_slice(&1u32.to_le_bytes());
    lp_ascii(&mut payload, "pt_tag");
    lp_ascii(&mut payload, "IntrinsicMetaTypeuint64");
    payload.extend_from_slice(&500u64.to_le_bytes());
    let paired_type = inline_typed.then_some(SKETCH_POINT_COMPANION_TYPE.0);
    push_reference(&mut payload, COMPANION, paired_type);
    payload.extend(std::iter::repeat_n(0, if version == 11 { 8 } else { 7 }));
    for value in [1.25f64, -2.5, 0.25] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&selector.to_le_bytes());
    payload.push(state);
    payload.extend(std::iter::repeat_n(0, if version == 8 { 8 } else { 12 }));
    payload.extend_from_slice(&1.0f32.to_le_bytes());
    payload.extend_from_slice(&1.0f32.to_le_bytes());
    payload.extend_from_slice(&[0, 1, 0, 0, 0]);
    push_reference(&mut payload, COMPANION, paired_type);
    if padded_paired_reference {
        payload.extend_from_slice(&[0; 4]);
    }
    push_reference(
        &mut payload,
        OWNER,
        inline_typed.then_some(SKETCH_CONTAINER_TYPE_GUID),
    );
    payload
}

#[test]
fn point_record_parser_closes_every_versioned_three_coordinate_form() {
    let cases = [
        (8, false, 0, 0, false),
        (10, false, 0, 1, false),
        (10, true, 0, 1, false),
        (10, true, 1, 0, false),
        (10, true, 2, 1, false),
        (10, true, 4, 0, false),
        (11, true, 0, 0, false),
    ];
    for (version, inline_typed, selector, state, padded) in cases {
        let decoded = decode_sketch_point_record(
            &tagged_point_payload(version, inline_typed, selector, state, padded),
            version,
        )
        .expect("synthetic point form");
        assert_eq!(decoded.record_form.class_version(), version);
        assert_eq!(
            decoded.record_form.uses_inline_typed_references(),
            inline_typed
        );
        assert_eq!(decoded.record_form.persistent_id(), Some(500));
        assert_eq!(decoded.paired_reference, COMPANION);
        assert_eq!(decoded.coordinates, [1.25, -2.5]);
        assert_eq!(decoded.record_form.depth(), 0.25 * 10.0);
        assert_eq!(
            decoded.record_form.closure(),
            SketchPointClosure::from_pair(selector, state)
        );
    }
    for (inline_typed, selector, state) in [
        (false, 1, 0),
        (false, 2, 1),
        (false, 4, 0),
        (true, 1, 1),
        (true, 4, 1),
    ] {
        assert!(decode_sketch_point_record(
            &tagged_point_payload(10, inline_typed, selector, state, false),
            10,
        )
        .is_none());
    }
    for (selector, state) in [(0, 0), (0, 1), (1, 0), (1, 1), (2, 1), (4, 0), (4, 1)] {
        for padded_paired_reference in [false, true] {
            let decoded = decode_sketch_point_record(
                &tagged_point_payload(11, false, selector, state, padded_paired_reference),
                11,
            )
            .expect("synthetic version-11 point");
            assert_eq!(
                decoded.record_form,
                SketchPointRecordForm::Version11 {
                    depth: 0.25 * 10.0,
                    entity_genesis: None,
                    padded_paired_reference,
                    derived_type: false,
                    companion_prefix_present_zero: false,
                    persistent_id: std::num::NonZeroU64::new(500).unwrap(),
                    flags: [false; 8],
                    closure: SketchPointClosure::from_pair(selector, state).unwrap(),
                }
            );
            assert_eq!(
                decoded.record_form.closure(),
                SketchPointClosure::from_pair(selector, state)
            );
        }
    }
    for (selector, state) in [(2, 0), (4, 2), (3, 0), (0, 2)] {
        assert!(decode_sketch_point_record(
            &tagged_point_payload(11, false, selector, state, false),
            11,
        )
        .is_none());
    }
}

#[test]
fn a_point_reads_its_identity_beside_another_property() {
    let plain = tagged_point_payload(11, false, 0, 1, false);
    let extended = crate::test_support::with_another_property(&plain, 21);
    let [expected, point] = [plain, extended].map(|payload| {
        decode_sketch_point_record(&payload, 11).expect("synthetic version-11 point")
    });
    assert_eq!(point.record_form, expected.record_form);
    assert_eq!(point.record_form.persistent_id(), Some(500));
    assert_eq!(point.coordinates, expected.coordinates);
    assert_eq!(point.paired_reference, expected.paired_reference);
}

#[test]
fn version_zero_point_retains_its_one_flag_and_source_local_identity() {
    let mut payload = Vec::new();
    push_header(&mut payload, "257", POINT);
    payload.extend_from_slice(&[0; 10]);
    push_reference(&mut payload, COMPANION, None);
    payload.push(1);
    payload.extend_from_slice(&1.25f64.to_le_bytes());
    payload.extend_from_slice(&(-2.5f64).to_le_bytes());
    payload.extend_from_slice(&[0; 20]);
    payload.extend_from_slice(&1.0f32.to_le_bytes());
    payload.extend_from_slice(&[0; 12]);
    payload.extend_from_slice(&1.0f32.to_le_bytes());
    payload.extend_from_slice(&1.0f32.to_le_bytes());
    payload.extend_from_slice(&[1, 1, 0, 0, 0, 0, 1, 0, 0, 0]);
    push_reference(&mut payload, COMPANION, None);
    push_reference(&mut payload, OWNER, None);
    let decoded = decode_sketch_point_record(&payload, 0).expect("version-0 point");
    assert_eq!(
        decoded.record_form,
        SketchPointRecordForm::Version0 { flag: true }
    );
    assert_eq!(decoded.record_form.persistent_id(), None);
    assert_eq!(decoded.record_form.flags(), [1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(decoded.coordinates, [1.25, -2.5]);
    assert_eq!(decoded.record_form.depth(), 0.0);
    assert_eq!(decoded.record_form.closure(), None);
}

#[test]
fn point_companion_retains_both_prefixes_and_reference_encodings() {
    let types = HashMap::from([
        (POINT, (SKETCH_POINT_TYPE_GUID, 11, "Geometry")),
        (71, (LINE, 2, "Geometry")),
        (72, (ARC, 0, "Geometry")),
    ]);
    for prefix_present_zero in [false, true] {
        for record_form in [
            SketchPointRecordForm::version11(500, SketchPointClosure::Selector0State0, None, 0.0),
            SketchPointRecordForm::Version11InlineTyped {
                depth: 0.0,
                entity_genesis: None,
                trailing_reference: OWNER,
                companion_prefix_present_zero: false,
                persistent_id: std::num::NonZeroU64::new(500).unwrap(),
                flags: [false; 8],
                closure: SketchPointClosure::Selector0State0,
            },
        ] {
            let reference_encoding = SketchPointCompanionReferenceEncoding::for_form(&record_form);
            if prefix_present_zero
                && reference_encoding == SketchPointCompanionReferenceEncoding::InlineTyped
            {
                continue;
            }
            let mut payload = Vec::new();
            push_header(&mut payload, "258", COMPANION);
            if prefix_present_zero {
                payload.extend_from_slice(&[0; 9]);
                payload.extend_from_slice(&[1, 0, 0, 0, 0]);
            } else {
                payload.extend_from_slice(&[0; 10]);
            }
            payload.extend_from_slice(&2u32.to_le_bytes());
            let inline_typed =
                reference_encoding == SketchPointCompanionReferenceEncoding::InlineTyped;
            push_reference(&mut payload, 71, inline_typed.then_some(LINE));
            push_reference(&mut payload, 72, inline_typed.then_some(ARC));
            payload.push(0);
            push_reference(
                &mut payload,
                POINT,
                inline_typed.then_some(SKETCH_POINT_TYPE_GUID),
            );
            assert_eq!(
                decode_sketch_point_companion(&payload, POINT, record_form.clone(), &types),
                Some((
                    record_form
                        .clone()
                        .with_companion_prefix_present_zero(prefix_present_zero)
                        .expect("version-11 form carries the companion prefix"),
                    SketchPointCompanion {
                        incident_curves: vec![71, 72],
                    }
                ))
            );
        }
    }
}

/// A derived sketch-point record: the primary frame stores the property block,
/// and the nested base-type frame stores eight zero bytes and the version-11
/// members without a property block.
fn derived_point_stream(nested_property_block: bool) -> (Vec<u8>, usize) {
    let base = tagged_point_payload(11, false, 4, 0, false);
    let property_block = 20..70;
    let mut bytes = Vec::new();
    push_header(&mut bytes, "256", POINT);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&base[property_block.clone()]);
    let nested_at = bytes.len();
    if nested_property_block {
        bytes.extend_from_slice(&base);
    } else {
        bytes.extend_from_slice(&base[..19]);
        bytes.extend_from_slice(&base[property_block.end..]);
    }
    (bytes, nested_at)
}

fn derived_point_meta(secondary_at: Option<usize>) -> crate::metastream::MetaStream {
    crate::metastream::MetaStream {
        types: vec![
            crate::design::test_support::design_type(
                "00D157C2-2332-4BD5-BB53-048C4081D1C3",
                Some(SKETCH_POINT_TYPE_GUID),
                0,
                "MSketch",
                vec![u64::from(POINT)],
            ),
            crate::design::test_support::design_type(
                SKETCH_POINT_TYPE_GUID,
                None,
                11,
                "Geometry",
                Vec::new(),
            ),
        ],
        records: vec![crate::design::test_support::primary_record(
            u64::from(POINT),
            0,
        )],
        secondary_records: secondary_at
            .map(|at| crate::design::test_support::primary_record(u64::from(POINT), at))
            .into_iter()
            .collect(),
    }
}

#[test]
fn derived_point_reads_the_nested_base_record_with_the_primary_properties() {
    let (bytes, nested_at) = derived_point_stream(false);
    for secondary_at in [None, Some(nested_at)] {
        let meta = derived_point_meta(secondary_at);
        let frames = crate::design::decode::meta::design_primary_frames(&bytes, &meta).unwrap();
        assert!(is_derived_sketch_point_type(frames[0].design_type));
        let decoded = decode_derived_sketch_point_record(&bytes, &meta, &frames[0])
            .expect("derived sketch point");
        assert_eq!(decoded.coordinates, [1.25, -2.5]);
        assert_eq!(decoded.paired_reference, COMPANION);
        assert_eq!(decoded.owner_reference, Some(OWNER));
        assert_eq!(decoded.coordinate_offset, 108);
        assert_eq!(decoded.record_form.persistent_id(), Some(500));
        assert!(matches!(
            decoded.record_form,
            SketchPointRecordForm::Version11 {
                derived_type: true,
                closure: SketchPointClosure::Selector4State0,
                ..
            }
        ));
    }
}

#[test]
fn derived_point_nested_record_stores_no_property_block() {
    let (bytes, nested_at) = derived_point_stream(true);
    let meta = derived_point_meta(Some(nested_at));
    let frames = crate::design::decode::meta::design_primary_frames(&bytes, &meta).unwrap();
    assert!(decode_derived_sketch_point_record(&bytes, &meta, &frames[0]).is_none());
}

fn geometry_group(members: &[u32], sketch: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_header(&mut bytes, "258", 50);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    push_header(&mut bytes, "259", 50);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&1.0f32.to_le_bytes());
    bytes.extend_from_slice(&1.0f32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for &member in members {
        push_reference(&mut bytes, member, None);
    }
    bytes.extend_from_slice(&[0; 4]);
    push_reference(&mut bytes, sketch, None);
    bytes
}

#[test]
fn sketch_geometry_group_validates_the_complete_member_sequence() {
    use crate::design::decode::sketch::parse_sketch_geometry_group;
    let bytes = geometry_group(&[41, 60], OWNER);
    assert_eq!(bytes.len(), 90 + 11 * 2);
    let group = parse_sketch_geometry_group(&bytes).unwrap();
    assert_eq!(group.sketch, OWNER);
    assert_eq!(group.ordinal, 3);
    assert_eq!(group.members, [41, 60]);
    for offset in [11, 20, 29, 41, 48, 49, 50, 61, 70, 97] {
        let mut invalid = bytes.clone();
        invalid[offset] ^= 1;
        assert!(
            parse_sketch_geometry_group(&invalid).is_none(),
            "offset {offset}"
        );
    }
    for offset in [62, 66] {
        let mut invalid = bytes.clone();
        invalid[offset..offset + 4].copy_from_slice(&2.0f32.to_le_bytes());
        assert!(parse_sketch_geometry_group(&invalid).is_none());
    }
    assert!(parse_sketch_geometry_group(&bytes[..bytes.len() - 1]).is_none());
    let mut extended = bytes.clone();
    extended.push(0);
    assert!(parse_sketch_geometry_group(&extended).is_none());
    assert!(parse_sketch_geometry_group(&geometry_group(&[60, 41], OWNER)).is_none());
    assert!(parse_sketch_geometry_group(&geometry_group(&[41, 41], OWNER)).is_none());
    let mut missing_zeros = bytes.clone();
    missing_zeros.drain(97..101);
    assert_eq!(missing_zeros.len(), 86 + 11 * 2);
    let short = parse_sketch_geometry_group(&missing_zeros).unwrap();
    assert_eq!(short.sketch, OWNER);
    assert_eq!(short.ordinal, 3);
    assert_eq!(short.members, [41, 60]);
    for partial in [1, 2, 3] {
        let mut invalid = bytes.clone();
        invalid.drain(97..97 + partial);
        assert!(
            parse_sketch_geometry_group(&invalid).is_none(),
            "{partial} zero byte(s) removed"
        );
    }
    for extra in [1, 4] {
        let mut invalid = bytes.clone();
        invalid.splice(97..97, std::iter::repeat_n(0, extra));
        assert!(
            parse_sketch_geometry_group(&invalid).is_none(),
            "{} zero bytes",
            4 + extra
        );
    }
    let mut short_extended = missing_zeros.clone();
    short_extended.push(0);
    assert!(parse_sketch_geometry_group(&short_extended).is_none());
    for selector in [2, 0xff] {
        let mut long = bytes.clone();
        long[97] = selector;
        assert!(
            parse_sketch_geometry_group(&long).is_none(),
            "long tail selector {selector}"
        );
        let mut short = missing_zeros.clone();
        short[97] = selector;
        assert!(
            parse_sketch_geometry_group(&short).is_none(),
            "short tail selector {selector}"
        );
    }
    let mut empty_short = geometry_group(&[], OWNER);
    empty_short.drain(75..79);
    assert_eq!(empty_short.len(), 86);
    let empty = parse_sketch_geometry_group(&empty_short).unwrap();
    assert_eq!(empty.sketch, OWNER);
    assert!(empty.members.is_empty());
}

fn group_stream(members: &[u32], group_owner: u32) -> (Vec<u8>, crate::metastream::MetaStream) {
    use crate::design::test_support::{design_type, primary_record};
    let mut point = tagged_point_payload(11, false, 0, 0, false);
    point[4..7].copy_from_slice(b"256");
    let tail = point.len() - 11;
    point[tail + 1..tail + 9].copy_from_slice(&50u64.to_le_bytes());
    let mut companion = Vec::new();
    push_header(&mut companion, "257", COMPANION);
    companion.extend_from_slice(&[0; 10]);
    companion.extend_from_slice(&0u32.to_le_bytes());
    companion.push(0);
    push_reference(&mut companion, POINT, None);
    let group = geometry_group(members, group_owner);
    let mut owner = Vec::new();
    push_header(&mut owner, "260", OWNER);
    let mut curve = curve_record_head("261", 60, 700);
    push_reference(&mut curve, 50, None);
    let mut bytes = Vec::new();
    let mut records = Vec::new();
    for (id, frame) in [
        (41, point),
        (43, companion),
        (50, group),
        (17, owner),
        (60, curve),
    ] {
        records.push(primary_record(id, bytes.len()));
        bytes.extend_from_slice(&frame);
    }
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(SKETCH_POINT_TYPE_GUID, None, 11, "Geometry", vec![41]),
            design_type(SKETCH_POINT_COMPANION_TYPE.0, None, 0, "Geometry", vec![43]),
            design_type(
                "67F4EECB-EB2C-48E6-8A25-1751E9924EAE",
                None,
                0,
                "MSketch",
                vec![50],
            ),
            design_type(
                "0F551F3B-B195-4486-93D0-711CB83482CE",
                None,
                0,
                "Geometry",
                vec![],
            ),
            design_type(SKETCH_CONTAINER_TYPE_GUID, None, 0, "MSketch", vec![17]),
            design_type(
                "00000000-0000-0000-0000-000000000001",
                None,
                0,
                "Geometry",
                vec![60],
            ),
        ],
        records,
        secondary_records: vec![],
    };
    (bytes, meta)
}

type GroupDecode = (
    Vec<crate::records::sketch_geometry::SketchPoint>,
    Vec<crate::records::sketch_geometry::SketchCurveIdentity>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
);

fn decode_group_stream(bytes: &[u8], meta: &crate::metastream::MetaStream) -> GroupDecode {
    use crate::design::decode::sketch::{
        decode_sketch_curve_identities_from_stream, decode_sketch_points_from_stream,
    };
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let points = decode_sketch_points_from_stream(
        bytes,
        meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    let curves = decode_sketch_curve_identities_from_stream(
        bytes,
        meta,
        "Design/BulkStream.dat",
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    (points, curves, losses, given_up)
}

/// The group frame is unread: no group is admitted and one loss says so.
fn assert_group_unread(bytes: &[u8], meta: &crate::metastream::MetaStream) {
    let (groups, losses, given_up) = decode_group_records(bytes, meta);
    assert!(groups.is_empty());
    assert!(losses.is_empty(), "{losses:?}");
    let [frame] = given_up.as_slice() else {
        panic!("one given-up group frame: {given_up:?}");
    };
    assert_eq!(
        frame.reason().0,
        cadmpeg_ir::unknown::part::Cause::Undecoded
    );
}

#[test]
fn sketch_group_resolves_point_and_curve_owners() {
    let (bytes, meta) = group_stream(&[41, 60], OWNER);
    let (points, curves, losses, _) = decode_group_stream(&bytes, &meta);
    assert_eq!(points[0].owner_reference, Some(OWNER));
    assert_eq!(points[0].geometry_group, Some(50));
    assert_eq!(curves[0].owner_reference, Some(OWNER));
    assert_eq!(curves[0].geometry_group, Some(50));
    assert!(losses.is_empty());
    let (bytes, meta) = group_stream(&[41, 60], 43);
    assert_group_unread(&bytes, &meta);
    for nested in [b"256".as_slice(), b"260".as_slice()] {
        let (mut bytes, meta) = group_stream(&[41, 60], OWNER);
        let group_start = usize::try_from(meta.records[2].bulk_offset).unwrap();
        bytes[group_start + 34..group_start + 37].copy_from_slice(nested);
        assert_group_unread(&bytes, &meta);
    }
    let (mut bytes, meta) = group_stream(&[41, 60], OWNER);
    let group_start = usize::try_from(meta.records[2].bulk_offset).unwrap();
    bytes[group_start + 37..group_start + 41].copy_from_slice(&51u32.to_le_bytes());
    assert_group_unread(&bytes, &meta);
}

#[test]
fn unreadable_group_keeps_point_and_curve_values_without_its_owner_join() {
    let (mut bytes, mut meta) = group_stream(&[41, 60], OWNER);
    meta.types[5].type_guid = "DCA267ED-D615-4934-B64F-AD805E8003E2"
        .to_owned()
        .try_into()
        .unwrap();
    meta.types[5].version = 2;
    let mut geometry = Vec::new();
    for value in [
        1.0f64, 2.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        geometry.extend_from_slice(&value.to_le_bytes());
    }
    geometry.extend_from_slice(&[0, 0]);
    geometry.extend_from_slice(&[0; 7]);
    geometry.extend_from_slice(&0u32.to_le_bytes());
    geometry.push(1);
    geometry.extend_from_slice(&0u32.to_le_bytes());
    geometry.push(1);
    geometry.extend_from_slice(&[0; 12]);
    geometry.extend_from_slice(&1.0f32.to_le_bytes());
    geometry.extend_from_slice(&1.0f32.to_le_bytes());
    geometry.push(0);
    geometry.extend_from_slice(&0u32.to_le_bytes());
    meta.types.push(crate::design::test_support::design_type(
        crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.0,
        None,
        9,
        crate::design::decode::sketch::SKETCH_CURVE_BASE_TYPE.1,
        Vec::new(),
    ));
    let owner_at = bytes.len() - 11;
    bytes.splice(owner_at..owner_at, geometry);
    let group_start = usize::try_from(meta.records[2].bulk_offset).unwrap();
    bytes[group_start + 34..group_start + 37].copy_from_slice(b"256");
    let (points, curves, stream_losses, _) = decode_group_stream(&bytes, &meta);
    assert!(stream_losses.is_empty());
    let (groups, losses, given_up) = decode_group_records(&bytes, &meta);
    assert!(groups.is_empty());
    assert_eq!(points.len(), 1);
    assert_eq!(
        points[0].coordinates(),
        cadmpeg_ir::math::Point2::new(12.5, -25.0)
    );
    assert_eq!(points[0].owner_reference, None);
    assert_eq!(points[0].geometry_group, None);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].primary_id.get(), 700);
    assert!(
        matches!(curves[0].geometry, Some(crate::records::sketch_geometry::SketchCurveGeometry::Line { start, .. }) if start.get() == cadmpeg_ir::math::Point3::new(10.0, 20.0, 0.0))
    );
    assert_eq!(curves[0].owner_reference, None);
    assert_eq!(curves[0].geometry_group, None);
    assert!(losses.is_empty(), "{losses:?}");
    let [frame] = given_up.as_slice() else {
        panic!("one given-up group frame: {given_up:?}");
    };
    assert_eq!(frame.span().1.start, group_start);
}

#[test]
fn sketch_group_assigns_an_unlisted_backlink_to_the_group_sketch() {
    for (members, kind, record) in [([60], "point", 41), ([41], "curve", 60)] {
        let (bytes, meta) = group_stream(&members, OWNER);
        let (points, curves, losses, _) = decode_group_stream(&bytes, &meta);
        assert_eq!(points[0].owner_reference, Some(OWNER));
        assert_eq!(points[0].geometry_group, Some(50));
        assert_eq!(curves[0].owner_reference, Some(OWNER));
        assert_eq!(curves[0].geometry_group, Some(50));
        let [loss] = losses.as_slice() else {
            panic!("one membership loss for the {kind}");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::SketchGeometryGroupMemberUnlisted.kind()
        );
        assert!(loss.message.starts_with(&format!(
            "1 sketch {kind} record(s) in Design/BulkStream.dat, first record {record},"
        )));
    }
}

fn decode_group_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> (
    Vec<crate::records::sketch_geometry::SketchGeometryGroup>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    let (points, curves, mut losses, mut given_up) = decode_group_stream(bytes, meta);
    let groups = crate::design::decode::sketch::decode_sketch_geometry_groups_from_stream(
        bytes,
        meta,
        "Design/BulkStream.dat",
        &points,
        &curves,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    (groups, losses, given_up)
}

#[test]
fn sketch_geometry_group_keeps_ordinal_and_member_run() {
    let (mut bytes, meta) = group_stream(&[41, 60], OWNER);
    let group_start = usize::try_from(meta.records[2].bulk_offset).unwrap();
    let (groups, losses, given_up) = decode_group_records(&bytes, &meta);
    let [group] = groups.as_slice() else {
        panic!("one sketch geometry group");
    };
    assert_eq!(group.record_index, 50);
    assert_eq!(group.byte_offset, u64::try_from(group_start).unwrap());
    assert!(group
        .id
        .ends_with(&format!(":sketch-geometry-group#{group_start}")));
    assert_eq!(group.ordinal, 3);
    assert_eq!(group.members, [41, 60]);
    assert_eq!(group.sketch_reference, OWNER);
    assert!(losses.is_empty());
    assert!(given_up.is_empty());
    bytes[group_start + 21..group_start + 25].copy_from_slice(&9u32.to_le_bytes());
    let (groups, losses, _) = decode_group_records(&bytes, &meta);
    assert_eq!(groups[0].ordinal, 9);
    assert!(losses.is_empty());
}

#[test]
fn sketch_geometry_group_without_the_zero_run_keeps_its_members_and_owners() {
    let (mut bytes, mut meta) = group_stream(&[41, 60], OWNER);
    let group_start = usize::try_from(meta.records[2].bulk_offset).unwrap();
    let zero_run = group_start + 75 + 11 * 2;
    bytes.drain(zero_run..zero_run + 4);
    for record in &mut meta.records {
        if record.bulk_offset > u64::try_from(group_start).unwrap() {
            record.bulk_offset -= 4;
        }
    }
    let (groups, losses, _) = decode_group_records(&bytes, &meta);
    let [group] = groups.as_slice() else {
        panic!("one sketch geometry group");
    };
    assert_eq!(group.members, [41, 60]);
    assert_eq!(group.sketch_reference, OWNER);
    assert!(losses.is_empty());
    let (points, curves, _, _) = decode_group_stream(&bytes, &meta);
    assert_eq!(points[0].owner_reference, Some(OWNER));
    assert_eq!(curves[0].owner_reference, Some(OWNER));
}

#[test]
fn sketch_geometry_group_reports_a_member_without_a_backlink() {
    let (bytes, meta) = group_stream(&[41, 55, 60], OWNER);
    let (groups, losses, _) = decode_group_records(&bytes, &meta);
    assert_eq!(groups[0].members, [41, 55, 60]);
    let [loss] = losses.as_slice() else {
        panic!("one unbacklinked-member loss");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::SketchGeometryGroupMemberUnbacklinked.kind()
    );
    assert!(loss.message.starts_with(
        "1 sketch geometry group member reference(s) in Design/BulkStream.dat, first group 50 member 55,"
    ));
}

#[test]
fn sketch_geometry_group_does_not_create_legacy_sketch_header() {
    use std::io::{Cursor, Write};
    let bulk = geometry_group(&[41, 60], OWNER);
    assert!(crate::design::decode::sketch::parse_legacy_sketch_member_run(&bulk, 0, 50).is_some());
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "67F4EECB-EB2C-48E6-8A25-1751E9924EAE",
            "",
            0,
            "MSketch",
            &[50],
        )],
        &[(50, 0)],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(&meta).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        assert!(crate::design::decode::sketch::decode_entity_headers(scan)
            .unwrap()
            .is_empty());
    });
}

#[test]
fn unreadable_point_keeps_sibling_points_and_curves() {
    use crate::design::test_support::primary_record;
    use crate::records::identity::ReferenceRun;

    for failure in ["members", "owner", "companion", "coordinates"] {
        let (mut bytes, mut meta) = group_stream(&[41, 42, 60], OWNER);
        let first = decode_sketch_point_record(
            &bytes[..usize::try_from(meta.records[1].bulk_offset).unwrap()],
            11,
        )
        .unwrap();
        let coordinate_offset = usize::try_from(first.coordinate_offset).unwrap();
        let companion_start = usize::try_from(meta.records[1].bulk_offset).unwrap();
        let companion_end = usize::try_from(meta.records[2].bulk_offset).unwrap();
        let mut sibling = bytes[..companion_start].to_vec();
        sibling[7..11].copy_from_slice(&42u32.to_le_bytes());
        let reference_start = coordinate_offset - 8 - 11;
        sibling[reference_start - 8..reference_start].copy_from_slice(&600u64.to_le_bytes());
        sibling[reference_start + 1..reference_start + 9].copy_from_slice(&44u64.to_le_bytes());
        let repeated_start = sibling.len() - 22;
        sibling[repeated_start + 1..repeated_start + 9].copy_from_slice(&44u64.to_le_bytes());
        let mut sibling_companion = bytes[companion_start..companion_end].to_vec();
        sibling_companion[7..11].copy_from_slice(&44u32.to_le_bytes());
        let owner_start = sibling_companion.len() - 11;
        sibling_companion[owner_start + 1..owner_start + 9].copy_from_slice(&42u64.to_le_bytes());
        meta.records.push(primary_record(42, bytes.len()));
        bytes.extend_from_slice(&sibling);
        meta.records.push(primary_record(44, bytes.len()));
        bytes.extend_from_slice(&sibling_companion);
        meta.types[0].entities = ReferenceRun::unlocated(vec![41, 42]);
        meta.types[1].entities = ReferenceRun::unlocated(vec![43, 44]);
        match failure {
            "members" => bytes[coordinate_offset - 1] = 2,
            "owner" => {
                bytes[companion_start - 10..companion_start - 2]
                    .copy_from_slice(&999u64.to_le_bytes());
            }
            "companion" => bytes[companion_start + 11] = 2,
            "coordinates" => {
                bytes[coordinate_offset..coordinate_offset + 8]
                    .copy_from_slice(&f64::NAN.to_le_bytes());
            }
            _ => panic!("unexpected branch"),
        }
        let (points, curves, losses, given_up) = decode_group_stream(&bytes, &meta);
        assert_eq!(points.len(), 1, "{failure}");
        assert_eq!(points[0].record_index, 42, "{failure}");
        assert_eq!(
            points[0].coordinates(),
            cadmpeg_ir::math::Point2::new(12.5, -25.0)
        );
        assert_eq!(curves.len(), 1, "{failure}");
        assert!(losses.is_empty(), "{failure}: {losses:?}");
        let [frame] = given_up.as_slice() else {
            panic!("{failure}: one given-up point frame: {given_up:?}");
        };
        let (cause, text) = frame.reason();
        assert_eq!(
            cause,
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            "{failure}"
        );
        assert!(text.contains("record 41 version 11"), "{text}");
    }
}

#[test]
fn version_eleven_selector_one_state_one_closes_both_reference_forms() {
    for inline_typed in [false, true] {
        let payload = tagged_point_payload(11, inline_typed, 1, 1, false);
        let point = decode_sketch_point_record(&payload, 11).unwrap();
        assert_eq!(
            point.record_form.closure(),
            Some(SketchPointClosure::Selector1State1)
        );
        assert_eq!(point.coordinates, [1.25, -2.5]);
        assert_eq!(point.record_form.depth(), 2.5);
        assert_eq!(point.paired_reference, COMPANION);
        assert_eq!(point.record_form.persistent_id(), Some(500));
        assert_eq!(point.record_form.flags(), [0; 8]);
        let version_ten = tagged_point_payload(10, inline_typed, 1, 1, false);
        assert!(decode_sketch_point_record(&version_ten, 10).is_none());
        for length in [payload.len() - 1, payload.len() - 11] {
            assert!(decode_sketch_point_record(&payload[..length], 11).is_none());
        }
        let mut extended = payload;
        extended.push(0);
        assert!(decode_sketch_point_record(&extended, 11).is_none());
    }
}

#[test]
fn a_legacy_sketch_header_does_not_depend_on_the_name_of_the_asset_folder() {
    use std::io::{Cursor, Write};
    let bulk = geometry_group(&[41, 60], OWNER);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "11111111-2222-3333-4444-555555555555",
            "",
            0,
            "MSketch",
            &[50],
        )],
        &[(50, 0)],
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [("BulkStream", &bulk), ("MetaStream", &meta)] {
        zip.start_file(
            format!("FusionAssetName[Active]/Design1/{name}.dat"),
            stored,
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    let archive = zip.finish().unwrap().into_inner();
    let renamed =
        crate::test_support::zip_fixture::with_design_asset_base(&archive, "Fusion Asset: 100%");
    for archive in [archive, renamed] {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let headers = crate::design::decode::sketch::decode_entity_headers(scan).unwrap();
            let [header] = headers.as_slice() else {
                panic!("one legacy sketch header: {headers:#?}")
            };
            assert_eq!(header.entity_id.suffix(), 50);
            assert_eq!(
                header.member_values().copied().collect::<Vec<_>>(),
                [41, 60]
            );
        });
    }
}
