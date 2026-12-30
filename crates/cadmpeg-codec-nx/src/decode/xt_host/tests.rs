// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the state that the NX host applies to a decoded part.

use std::collections::BTreeMap;

use cadmpeg_ir::topology::Color;
use cadmpeg_ir::AnnotationBuilder;

use super::attach_stated_colors;

#[test]
fn a_stated_color_replaces_the_color_of_a_parasolid_attribute() {
    let gray = |level| Color::new(level, level, level, 1.0).expect("a color");
    let [attribute, body_color, own] = [0.25, 0.5, 0.75].map(gray);
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.bodies[0].color = Some(attribute);
    for face in &mut ir.geometry.faces {
        face.color = Some(attribute);
    }
    let faces = [0, 1].map(|index: usize| ir.geometry.faces[index].id.clone());
    let [with_own, of_the_body] = faces;
    let body = ir.geometry.bodies[0].id.clone();
    attach_stated_colors(
        &mut ir,
        &mut AnnotationBuilder::new(),
        &BTreeMap::from([(body, body_color)]),
        &BTreeMap::from([(with_own, Some(own)), (of_the_body, None)]),
    )
    .expect("the cube takes the colors");
    assert_eq!(ir.geometry.bodies[0].color, Some(body_color));
    let colors: Vec<_> = ir.geometry.faces.iter().map(|face| face.color).collect();
    assert_eq!(colors[..3], [Some(own), None, Some(attribute)]);
}

#[test]
fn groups_of_pruned_streams_are_withheld_and_reported() {
    use crate::loss::NxLossCode;
    use crate::test_support::decode_prt;
    use crate::test_support::test_bytes::zlib_compress;
    use crate::test_support::test_prt::{
        append_rmfastload_table, many_face_partition_stream, prt_with_named_payloads,
    };
    use crate::test_support::test_streams::parasolid_group_partition_stream;

    // Stream 0 is selected by RMFastLoad; stream 1 (with GROUP record) and
    // stream 2 are pruned.
    let mut part_payload = zlib_compress(&many_face_partition_stream(1_000));
    part_payload.extend(zlib_compress(&parasolid_group_partition_stream()));
    part_payload.extend(zlib_compress(&many_face_partition_stream(2_000)));
    let mut rm_payload = b"UGS::Solid::Topol".to_vec();
    append_rmfastload_table(&mut rm_payload, 1_000..1_050);

    let decoded = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part_payload),
        ("/Root/FastLoad/RMFastLoad", rm_payload),
    ]));
    assert!(
        !decoded
            .ir()
            .model
            .attributes
            .iter()
            .any(|attr| attr.name == "XT_GROUP"),
        "group from pruned stream 1 must be withheld"
    );
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == NxLossCode::AttributeRecordUnresolved.kind()
                && loss.message.contains("GROUP records from 1 stream(s)")
        }),
        "expected withheld-group loss, got: {:?}",
        decoded.report().losses
    );
}

#[test]
fn pruned_stream_carriers_report_a_loss() {
    use crate::test_support::decode_prt;
    use crate::test_support::test_bytes::zlib_compress;
    use crate::test_support::test_prt::{
        append_rmfastload_table, many_face_partition_stream, prt_with_named_payloads,
    };

    let mut stream0 = many_face_partition_stream(1_000);
    // Extra unreferenced plane (xmt 600) dropped by drop_unused_carriers after body selection.
    let mut extra_plane = cadmpeg_parasolid::test_support::fixed_record::record(50, 91);
    cadmpeg_parasolid::test_support::fixed_record::put_ref(&mut extra_plane, 2, 600);
    extra_plane[18] = b'+';
    cadmpeg_parasolid::test_support::fixed_record::put_vec3(&mut extra_plane, 19, [1.0, 0.0, 0.0]);
    cadmpeg_parasolid::test_support::fixed_record::put_vec3(&mut extra_plane, 43, [0.0, 0.0, 1.0]);
    cadmpeg_parasolid::test_support::fixed_record::put_vec3(&mut extra_plane, 67, [1.0, 0.0, 0.0]);
    stream0.extend(extra_plane);
    let mut part_payload = zlib_compress(&stream0);
    part_payload.extend(zlib_compress(&many_face_partition_stream(2_000)));
    let mut rm_payload = b"UGS::Solid::Topol".to_vec();
    append_rmfastload_table(&mut rm_payload, 1_000..1_050);

    let decoded = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part_payload),
        ("/Root/FastLoad/RMFastLoad", rm_payload),
    ]));
    assert_eq!(
        decoded.ir().geometry.surfaces.len(),
        50,
        "unused extra plane must be dropped after body selection"
    );
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "nx/geometry.carrier-not-transferred"),
        "expected carrier-not-transferred loss after pruning unused carriers, got: {:?}",
        decoded.report().losses
    );
}
