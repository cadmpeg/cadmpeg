// SPDX-License-Identifier: Apache-2.0

use super::super::name_records;
use crate::feature::schema::SchemaClass;

fn recipe(tail: &[u8]) -> Option<Vec<u8>> {
    let payload = [
        b"\xf7\x01\x04\x83\x95\xf6\x02Sweep 1\0\xf6\x00".as_slice(),
        tail,
    ]
    .concat();
    let mut records = name_records(&payload);
    let record = records.next()?;
    assert!(records.next().is_none());
    assert_eq!(record.feature_id, 4);
    assert_eq!(record.root_schema_class, SchemaClass::Protrusion);
    Some(record.recipe.to_vec())
}

#[test]
fn a_name_record_states_any_complete_recipe_name() {
    assert_eq!(recipe(b"featvarswp\0"), Some(b"featvarswp".to_vec()));
    for tail in [
        b"featvarswp".to_vec(),
        b"\0".to_vec(),
        b"feat\x01\0".to_vec(),
        [vec![b'a'; 65], vec![0]].concat(),
    ] {
        assert_eq!(recipe(&tail), None, "{tail:02x?}");
    }
}
