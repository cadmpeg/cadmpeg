// SPDX-License-Identifier: Apache-2.0

use super::*;

const SCHEMA: [u8; 2] = [0x87, 0x89];
const ID: u32 = 7;

fn entity(link: &[u8], octets: &[u8]) -> Vec<u8> {
    let mut body = vec![3, SCHEMA[1], 0x90, 0xea];
    body.extend(ID.to_le_bytes());
    body.extend([0x82, 0x81, 0, 0x82]);
    body.extend(link);
    body.extend(SCHEMA);
    body.extend([0x81; 4]);
    body.push(0x81 + u8::try_from(octets.len()).unwrap());
    body.extend(octets.iter().map(|octet| octet + 0x81));
    body.extend([0x81, 0x20, 0xdd, 0]);
    body
}

fn object(lead: &[u8], groups: &[u8]) -> Vec<u8> {
    [lead, &[0x9e, 0x82], &SCHEMA, groups, &[6]].concat()
}

#[test]
fn a_node_has_its_entity_its_key_and_its_children() {
    let links = [0x82, 0xd1, 0xb6, 0x83, 0x8b, 0x8c];
    for lead in [&[0x10, 0xfe][..], &[0x10], &[0xfe]] {
        for link in [&[][..], &[0x80, 1, 2, 3, 4, 0]] {
            let node = node(
                &object(lead, &links),
                &entity(link, &[1, 0, 0, 0, b'0']),
                ID,
            );
            assert_eq!(
                node,
                Some(LocationNode {
                    entity: Some(0xb6),
                    key: ReportKey::Text("0".to_owned()),
                    children: vec![10, 11],
                })
            );
        }
    }
}

#[test]
fn a_key_is_absent_or_an_integer() {
    let read = |octets: &[u8]| node(&object(&[0x10], &[0x81, 0x81]), &entity(&[], octets), ID);
    assert_eq!(read(&[]).unwrap().key, ReportKey::None);
    assert_eq!(read(&[]).unwrap().entity, None);
    assert_eq!(
        read(&[0x1e, 0, 0, 0]).unwrap().key,
        ReportKey::Integer(0x1e)
    );
    assert_eq!(read(&[9, 0, 0, 0, b'0']), None);
}

#[test]
fn another_form_is_no_node() {
    let whole = object(&[0x10], &[0x82, 0x9f, 0x81]);
    let key = entity(&[], &[]);
    assert!(node(&whole, &key, ID).is_some());
    assert_eq!(node(&whole, &key, ID + 1), None);
    assert_eq!(node(&[&whole[..], &[0]].concat(), &key, ID), None);
    assert_eq!(node(&whole[..whole.len() - 1], &key, ID), None);
    // A null entity, two entities, and another schema.
    for groups in [&[0x82, 0xfe, 0x81][..], &[0x83, 0x9f, 0x9e, 0x81]] {
        assert_eq!(node(&object(&[0x10], groups), &key, ID), None);
    }
    let mut other = whole;
    other[3] = 0x88;
    assert_eq!(node(&other, &key, ID), None);
}
