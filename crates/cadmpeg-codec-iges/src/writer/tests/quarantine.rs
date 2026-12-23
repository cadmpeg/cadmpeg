// SPDX-License-Identifier: Apache-2.0
//! The semantic writer omits the part stub of a quarantined record and names it.

use crate::test_support::decode;
use crate::test_support::plan_at;
use crate::IgesVersion;

use cadmpeg_ir::report::export::WritePath;

use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

/// A file whose second Directory Entry pair carries a non-integer Parameter Data pointer.
fn quarantined_directory_file() -> Vec<u8> {
    let mut bytes = owned_test_file(&[
        OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: "POINT".into(),
            status: "00000000",
            parameters: "116,1,2,3,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: "BROKEN".into(),
            status: "00000000",
            parameters: "116,4,5,6,0;".into(),
        },
    ]);
    let parameter = bytes
        .chunks_exact(81)
        .position(|line| line[72] == b'D')
        .map(|first| (first + 2) * 81 + 8)
        .expect("Directory card");
    bytes[parameter..parameter + 8].copy_from_slice(b"     abc");
    bytes
}

#[test]
fn a_quarantined_record_stub_is_written_as_an_omitted_native_record() {
    let decoded = decode(quarantined_directory_file());
    crate::test_support::given_up_part_bytes(&decoded, ("directory-entry", 3));
    let stub = decoded.ir().native.namespace_any("iges").unwrap().arenas()["unknowns"][0]
        .id()
        .to_owned();

    let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None).unwrap();
    assert!(matches!(
        plan.report().write_path(),
        WritePath::Synthesized { .. }
    ));
    let mut written = Vec::new();
    let report = plan.write_to(&mut written).unwrap();

    // The cards of the quarantined record are no native records: its part
    // keeps their bytes.
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.message.contains("cards of no typed entity")),
        "{:?}",
        report.losses
    );
    // The decode charged the part, so no write loss names its stub.
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.message.contains(&stub)));
    assert!(!written.is_empty());

    let round_trip = decode(written);
    assert_eq!(round_trip.ir().geometry.points.len(), 1);
    assert!(!round_trip
        .ir()
        .native
        .namespace_any("iges")
        .unwrap()
        .arenas()
        .contains_key("unknowns"));
}
