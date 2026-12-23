// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

use super::{component_record, mark, DesignComponentItem, COLLECTION_REFERENCE};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const ITEM: u32 = 212;
const COLLECTION: u32 = 242;

fn header(bytes: &mut Vec<u8>, tag: [u8; 3], record: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&tag);
    bytes.extend_from_slice(&record.to_le_bytes());
}

fn reference(bytes: &mut Vec<u8>, record: u32, guid: Option<&str>) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(record).to_le_bytes());
    if let Some(guid) = guid {
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        bytes.extend_from_slice(guid.as_bytes());
    }
    bytes.extend_from_slice(&[0; 2]);
}

/// A component record, with `flags` after its aggregate reference, and where
/// its paired header starts.
fn record(flags: &[u8], typed: bool) -> (Vec<u8>, usize) {
    let guid = |guid: &'static str| typed.then_some(guid);
    let mut bytes = Vec::new();
    header(&mut bytes, *b"300", 248);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    reference(
        &mut bytes,
        219,
        guid("E03784ED-5E19-4E14-B9F2-3B07017018CD"),
    );
    bytes.extend_from_slice(flags);
    reference(
        &mut bytes,
        249,
        guid("6CCF41D5-40BE-48ED-A834-18F3EAED6C57"),
    );
    reference(
        &mut bytes,
        ITEM,
        guid("B0EEF272-DF39-419E-905C-38FDB5032817"),
    );
    bytes.push(0);
    let paired = bytes.len();
    header(&mut bytes, *b"258", 248);
    bytes.extend_from_slice(&[0; 8]);
    reference(
        &mut bytes,
        COLLECTION,
        guid("3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C"),
    );
    (bytes, paired)
}

#[test]
fn a_component_record_names_its_item_and_its_owner_collection_in_each_form() {
    for (flags, typed, len, item) in [
        (&[0, 0][..], false, 88, 46),
        (&[1, 1][..], false, 88, 46),
        (&[1, 0, 0][..], false, 89, 47),
        (&[0, 0][..], true, 248, 126),
    ] {
        let (bytes, paired) = record(flags, typed);
        assert_eq!(bytes.len(), len);
        assert_eq!(
            component_record(&bytes, paired),
            Some((
                Located {
                    value: ITEM,
                    offset: item + 1
                },
                COLLECTION
            )),
            "{flags:?} {typed}"
        );
    }
}

#[test]
fn a_component_record_with_other_bytes_names_no_item() {
    let (bytes, paired) = record(&[0, 0], false);
    for at in [11, 20, 21, 22, 35, 46, 57, 69, 76, 77, 87] {
        let mut other = bytes.clone();
        other[at] ^= 2;
        assert_eq!(component_record(&other, paired), None, "byte {at}");
    }
    assert_eq!(component_record(&bytes[..87], paired), None);
    assert_eq!(component_record(&bytes, paired - 1), None);
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(component_record(&longer, paired), None);
}

#[test]
fn a_scope_takes_the_item_of_its_owner_collection() {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        DesignFeatureKind::native("Derived Base Feature"),
        322,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let paired = usize::try_from(scope.paired_byte_offset()).unwrap();
    let mut bytes = vec![0; paired];
    header(&mut bytes, *b"258", 322);
    bytes.extend_from_slice(&[0; 8]);
    reference(&mut bytes, COLLECTION, None);
    let item = Located {
        value: ITEM,
        offset: 47,
    };
    let marked = |scope: &DesignParameterScope, created: Option<Located<u32>>, stream: &str| {
        let mut scopes = [scope.clone()];
        let arena = DecodeArena::new();
        let (_, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        mark(
            view,
            stream,
            &HashMap::from([(COLLECTION, created)]),
            &mut scopes,
        );
        scopes[0].component_item
    };
    let found = marked(&scope, Some(item), STREAM).unwrap();
    assert_eq!(
        found,
        DesignComponentItem {
            item,
            collection: Located {
                value: COLLECTION,
                offset: u64::try_from(paired + COLLECTION_REFERENCE + 1).unwrap(),
            },
        }
    );
    assert_eq!(marked(&scope, None, STREAM), None);
    assert_eq!(marked(&scope, Some(item), "f3d:other"), None);

    scope.component_item = Some(found);
    let wire = json::to_value(&scope).unwrap();
    let decoded: DesignParameterScope = json::from_value(wire).unwrap();
    assert_eq!(decoded.component_item, Some(found));
    scope.component_item = Some(DesignComponentItem {
        collection: Located {
            offset: found.collection.offset + 1,
            ..found.collection
        },
        ..found
    });
    let wire = json::to_value(&scope).unwrap();
    assert!(json::from_value::<DesignParameterScope>(wire).is_err());
}
