// SPDX-License-Identifier: Apache-2.0
//! A `Component Insert` scope whose construction does not decode, in a root
//! design whose external design is carried in the same bundle.

use cadmpeg_ir::codec::{DecodeOptions, DecodeResult};
use cadmpeg_ir::products::Storage;
use std::io::Cursor;

use crate::test_support::assembly_fixture::{
    f3d_with_xref_placements_and_records, f3z_archive, XREF_ROLE,
};
use crate::test_support::component_insert_fixture::{headed_matrix_insert, unbound_matrix_insert};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dLossCode;

const CARRIER: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];
const INSERTION_CM: [f64; 3] = [4.0, 5.0, 6.0];
const PLACED_CARRIER: u32 = 10;
const RELATION: u32 = 11;

fn root(relation_carrier: u32) -> Vec<u8> {
    root_with(unbound_matrix_insert(
        relation_carrier,
        RELATION,
        INSERTION_CM,
    ))
}

fn root_with((insert, records): (Vec<u8>, [(&str, u64, u64); 2])) -> Vec<u8> {
    f3d_with_xref_placements_and_records(
        "assembly-design",
        "root.f3d",
        &[("member.f3d", XREF_ROLE, CARRIER)],
        None,
        &insert,
        &records,
    )
}

fn decode(members: &[(&str, &[u8])]) -> DecodeResult {
    crate::test_support::archive_session::decode(
        &mut Cursor::new(f3z_archive("root.f3d", members)),
        &DecodeOptions::default(),
    )
    .expect("synthetic bundle decodes")
}

fn charged(result: &DecodeResult, code: F3dLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn top_level(result: &DecodeResult) -> Vec<&cadmpeg_ir::products::Occurrence> {
    result
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| !occurrence.id.as_str().contains('@'))
        .collect()
}

#[test]
fn insert_joins_the_bundle_member_that_its_relation_carrier_places() {
    let root = root(PLACED_CARRIER);
    let member = f3d_with_smbh(&synthetic_geometry_smbh());
    let result = decode(&[("root.f3d", &root), ("member.f3d", &member)]);

    let [occurrence] = top_level(&result)[..] else {
        panic!(
            "one top-level occurrence: {:#?}",
            result.ir().model.occurrences
        );
    };
    assert_eq!(
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("f3d:xref:reference#0-occurrence-0")
    );
    assert_eq!(occurrence.transform.unwrap().rows()[0][3], 10.0);
    let definition = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)
        .expect("member definition");
    assert!(!matches!(definition.storage, Storage::External(_)));
    assert_eq!(definition.bodies.len(), 1);
    assert!(!charged(
        &result,
        F3dLossCode::ComponentInsertContainerAssumed
    ));
    assert!(!charged(
        &result,
        F3dLossCode::ComponentInsertLegacyFrameAssumed
    ));
    assert!(!charged(
        &result,
        F3dLossCode::FeatureComponentInsertMembershipAssumed
    ));
}

#[test]
fn insert_joins_its_member_whichever_head_its_scope_stores() {
    let member = f3d_with_smbh(&synthetic_geometry_smbh());
    for head in [
        &[0; 10][..],
        &[0; 14],
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        let root = root_with(headed_matrix_insert(
            head,
            PLACED_CARRIER,
            RELATION,
            INSERTION_CM,
        ));
        let result = decode(&[("root.f3d", &root), ("member.f3d", &member)]);
        let [occurrence] = top_level(&result)[..] else {
            panic!("one top-level occurrence for the head {head:?}");
        };
        assert_eq!(occurrence.transform.unwrap().rows()[0][3], 10.0);
        let native = cadmpeg_f3d_native::native::F3dNative::load_inner(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            result.ir().native.namespace_any("f3d").unwrap(),
        )
        .unwrap();
        let placements = native
            .design_parameter_scopes
            .iter()
            .filter_map(|scope| scope.component_insert_placement())
            .map(|placement| (placement.carrier_record_index, placement.matrix.is_some()))
            .collect::<Vec<_>>();
        assert_eq!(placements, [(Some(PLACED_CARRIER), true)], "{head:?}");
        assert!(!charged(
            &result,
            F3dLossCode::FeatureComponentInsertMembershipAssumed
        ));
    }
}

#[test]
fn insert_whose_relation_carrier_no_reference_places_keeps_its_unresolved_prototype() {
    let root = root(PLACED_CARRIER + 2);
    let member = f3d_with_smbh(&synthetic_geometry_smbh());
    let result = decode(&[("root.f3d", &root), ("member.f3d", &member)]);

    let top_level = top_level(&result);
    assert_eq!(top_level.len(), 2, "{top_level:#?}");
    let unresolved = top_level
        .iter()
        .find(|occurrence| occurrence.prototype.as_str().ends_with("/unresolved"))
        .expect("unresolved insert occurrence");
    assert_eq!(
        unresolved.transform.unwrap().rows()[..3]
            .iter()
            .map(|row| row[3])
            .collect::<Vec<_>>(),
        [40.0, 50.0, 60.0]
    );
    assert!(charged(
        &result,
        F3dLossCode::ComponentInsertContainerAssumed
    ));
}
