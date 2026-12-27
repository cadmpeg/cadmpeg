// SPDX-License-Identifier: Apache-2.0

use super::{
    object_record_with_payload, scan_with_objects, ArchiveVersion, Cause, REV_SURFACE_CLASS,
};

const HOLDER: &str = "rhino:object:record#000000";

fn decode(payload: &[u8]) -> (usize, cadmpeg_ir::codec::DecodeResult) {
    let scan = scan_with_objects(&[object_record_with_payload(
        ArchiveVersion::V5,
        8,
        REV_SURFACE_CLASS,
        payload,
    )]);
    (
        scan.objects[0].range().start,
        crate::decode::decode_for_test(&scan),
    )
}

#[test]
fn a_procedural_surface_object_links_its_construction() {
    let (_, result) = decode(&crate::surfaces::tests::valid_revolution_payload(0x20));
    let geometry = &result.ir().geometry;
    let records = result.ir().native_unknowns("rhino").expect("records");
    let links = records[0].links.iter().map(ToString::to_string);
    let links = links.collect::<Vec<_>>();
    for id in [
        geometry.surfaces[0].id.as_str(),
        geometry.procedural_surfaces[0].id.as_str(),
    ] {
        assert!(links.iter().any(|link| link == id), "{id}: {links:?}");
    }
}

#[test]
fn an_unreadable_procedural_surface_is_given_up_without_a_carrier() {
    let (start, result) = decode(&[0x10]);
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(!result.report().geometry_transferred());
    crate::container::tests::assert_part_given_up(
        result.ir(),
        result.source_fidelity(),
        &result.report().losses,
        ("object-record", start),
        Some(HOLDER),
        HOLDER,
        Cause::Unreadable,
    );
}
