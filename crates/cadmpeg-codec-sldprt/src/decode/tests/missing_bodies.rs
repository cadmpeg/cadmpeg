// SPDX-License-Identifier: Apache-2.0
//! Count source BODY identities independently of projected topology.

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::report::Severity;

use crate::brep::site::Brep;
use crate::brep::xt_host::{decode_bodies, stored_face_bodies, BodyStream};
use crate::test_support::parasolid::sequence::loopless_nodes;
use cadmpeg_parasolid::test_support::sequence::{sequence_of, F};

fn source() -> Vec<u8> {
    let mut nodes = Vec::new();
    for offset in [0, 30, 60] {
        for (kind, id, mut fields) in loopless_nodes(53) {
            for field in &mut fields {
                if let F::P(target) = field {
                    if *target > 1 {
                        *target += offset;
                    }
                }
            }
            nodes.push((kind, id + offset, fields));
        }
    }
    sequence_of(&nodes).0
}

#[test]
fn missing_bodies_are_counted_when_one_body_survives() {
    let bytes = source();
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    let streams = [stream];
    let mut decoded = decode_bodies(
        &service_decode_context(),
        &streams,
        &"Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    )
    .unwrap();
    assert_eq!(decoded.bodies.len(), 3);
    decoded.losses.clear();
    super::super::append_missing_body_loss(&streams, &mut decoded).unwrap();
    assert!(decoded.losses.is_empty());
    decoded.bodies.truncate(1);
    super::super::append_missing_body_loss(&streams, &mut decoded).unwrap();
    assert_eq!(decoded.losses.len(), 1);
    assert_eq!(
        decoded.losses[0].code.to_string(),
        "sldprt/geometry.bodies-not-transferred"
    );
    assert_eq!(decoded.losses[0].severity, Severity::Error);
    assert!(decoded.losses[0]
        .message
        .starts_with("2 stored face-bearing body/bodies"));
}

#[test]
fn source_body_identities_are_scoped_to_each_stream() {
    let bytes = source();
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    let streams = [stream.clone(), stream];
    assert_eq!(stored_face_bodies(&streams).unwrap().len(), 6);
}

#[test]
fn empty_bodies_and_missing_body_records_do_not_invent_a_count() {
    let mut nodes = loopless_nodes(53);
    nodes.retain(|(kind, _, _)| *kind != 14);
    let (bytes, _) = sequence_of(&nodes);
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    let mut decoded = Brep::default();
    super::super::append_missing_body_loss(&[stream], &mut decoded).unwrap();
    assert!(decoded.losses.is_empty());

    let mut nodes = loopless_nodes(53);
    nodes.retain(|(kind, _, _)| *kind != 12);
    let (bytes, _) = sequence_of(&nodes);
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    super::super::append_missing_body_loss(&[stream], &mut decoded).unwrap();
    assert!(decoded.losses.is_empty());
}

#[test]
fn region_ownership_counts_a_body_when_the_shell_body_is_null() {
    let mut nodes = loopless_nodes(53);
    for (kind, _, fields) in &mut nodes {
        if *kind == 13 {
            fields[2] = F::P(1);
        }
    }
    let (bytes, _) = sequence_of(&nodes);
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    let mut decoded = Brep::default();
    super::super::append_missing_body_loss(&[stream], &mut decoded).unwrap();
    assert_eq!(decoded.losses.len(), 1);
    assert!(decoded.losses[0]
        .message
        .starts_with("1 stored face-bearing body/bodies"));
}

#[test]
fn conflicting_shell_and_region_owners_do_not_supply_a_body_count() {
    let mut nodes = loopless_nodes(53);
    for (kind, _, fields) in &mut nodes {
        if *kind == 19 {
            fields[2] = F::P(999);
        }
    }
    let (bytes, _) = sequence_of(&nodes);
    let header = crate::parasolid::stream_header(&bytes).unwrap().unwrap();
    let stream = BodyStream::new(
        &bytes,
        &header,
        "Contents/Config-0-Partition".to_owned().try_into().unwrap(),
    );
    assert!(stored_face_bodies(&[stream]).unwrap().is_empty());
}
