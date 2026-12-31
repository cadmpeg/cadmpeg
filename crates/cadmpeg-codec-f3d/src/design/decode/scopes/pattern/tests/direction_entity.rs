// SPDX-License-Identifier: Apache-2.0
//! The entity that the selection operand of a direction record names.

use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::patterns::DesignPatternAxisEntity;

const SELECTION: u32 = 100;
const DIRECT: (&str, u32) = ("5A1BF548-241F-46FD-9FB5-E4B05126EB9D", 1);
const TRACKED: (&str, u32) = ("90055C05-546C-4EE7-B3C9-3DD922AD0C9C", 0);
const CURVE: (&str, u32) = ("E2CEFD18-D755-4E09-8E7F-953A2F6D43F8", 0);

fn selection(identities: &[u64]) -> Vec<u8> {
    let mut identity = vec![0; 10];
    for value in identities {
        identity.extend_from_slice(&value.to_le_bytes());
    }
    crate::design::test_support::nested_selection_envelope(
        *b"369",
        SELECTION,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
        [*b"257", *b"306", *b"359", *b"360"],
        &identity,
        *b"400",
        SELECTION + 4,
    )
}

fn read(
    bytes: &[u8],
    selection: (&'static str, u32),
    identity: (&'static str, u32),
) -> Option<DesignPatternAxisEntity> {
    let rows =
        [(SELECTION, selection), (SELECTION + 3, identity)].map(|(record, (guid, version))| {
            crate::design::test_support::design_type(
                guid,
                None,
                version,
                "Fusion",
                vec![u64::from(record)],
            )
        });
    let registrations = crate::metastream::sole_types(rows.iter().map(|row| &**row));
    super::super::selection_entity(
        bytes,
        &IndexedRecordOffsets::build(bytes),
        &registrations,
        SELECTION,
    )
}

#[test]
fn a_direction_selection_names_an_axis_or_a_sketch_curve_by_its_identity_type() {
    let axis = selection(&[503]);
    let entity = read(&axis, DIRECT, TRACKED).unwrap();
    assert_eq!(entity.identity.value, 503);
    assert_eq!((entity.curve, entity.curve_secondary), (None, None));

    for secondary in [0, 7] {
        let curve = selection(&[secondary, 300, 11]);
        let entity = read(&curve, DIRECT, CURVE).unwrap();
        assert_eq!(entity.identity.value, 300);
        assert_eq!(entity.curve.unwrap().value, 11);
        assert_eq!(
            entity.curve_secondary.map(|secondary| secondary.value),
            (secondary != 0).then_some(secondary)
        );
        for located in [Some(entity.identity), entity.curve, entity.curve_secondary]
            .into_iter()
            .flatten()
        {
            let at = usize::try_from(located.offset).unwrap();
            assert_eq!(View::u64_le_at(&curve, at), Some(located.value));
        }
        assert_eq!(read(&curve, DIRECT, TRACKED), None);
    }

    assert_eq!(read(&axis, DIRECT, CURVE), None);
    assert_eq!(read(&axis, (DIRECT.0, 2), TRACKED), None);
    assert_eq!(read(&axis, DIRECT, (TRACKED.0, 1)), None);
    assert_eq!(read(&axis, TRACKED, TRACKED), None);
}
