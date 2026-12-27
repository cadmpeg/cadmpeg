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

    let append_group = |stream: &mut Vec<u8>, node_id: u32| {
        stream.extend_from_slice(&90_u16.to_be_bytes());
        stream.extend_from_slice(&10_u16.to_be_bytes());
        stream.extend_from_slice(&node_id.to_be_bytes());
        for reference in [3_u16, 4, 5, 6] {
            stream.extend_from_slice(&reference.to_be_bytes());
        }
        stream.push(4);
        stream.extend_from_slice(&8_u16.to_be_bytes());
        stream.extend_from_slice(&[0, 1, 0, 1]);
    };
    let mut s0 = many_face_partition_stream(1_000);
    append_group(&mut s0, 11);
    let mut s1 = many_face_partition_stream(2_000);
    append_group(&mut s1, 22);
    let mut part_payload = zlib_compress(&s0);
    part_payload.extend(zlib_compress(&s1));
    let mut rm_payload = b"UGS::Solid::Topol".to_vec();
    append_rmfastload_table(&mut rm_payload, 1_000..1_050);

    let decoded = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part_payload),
        ("/Root/FastLoad/RMFastLoad", rm_payload),
    ]));
    let group_attrs: Vec<_> = decoded
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attr| attr.name == "XT_GROUP")
        .collect();
    assert_eq!(group_attrs.len(), 1, "only live stream 0 group should emit");
    assert!(group_attrs[0].id.as_str().starts_with("nx:xt:group#s0-"));
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == NxLossCode::AttributeRecordUnresolved.kind()
                && loss.message.contains("GROUP records from 1 stream(s)")
        }),
        "expected withheld-group loss, got: {:?}",
        decoded.report().losses
    );
}
