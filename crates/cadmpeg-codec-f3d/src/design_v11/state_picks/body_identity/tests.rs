// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use crate::records::feature::combine::DesignCombineBodyNode;

fn pair(stream: &str, ordinal: u32, suffix: u64, body: &str) -> DesignBodyBinding {
    let offset = 20 + u64::from(ordinal) * 100;
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        id: format!("{stream}:design-body-binding#{offset}"),
        stream: stream.strip_prefix("f3d:").unwrap().into(),
        component_owner: None,
        component_owner_unresolved: false,
        history_only: false,
        selector_ordinal: false,
        consumers: Vec::new(),
        pair_count: 4,
        pair_ordinal: ordinal,
        asm_body_key: u64::from(ordinal) + 1,
        asm_body_key_offset: offset,
        entity_suffix: suffix,
        entity_suffix_offset: offset + 8,
        blob_name: "BREP.a.smbh".into(),
        blob_name_offset: offset + 20,
        body: Some(BodyId::mint(body).unwrap()),
    })
    .unwrap()
}

fn tail(suffixes: &[u32]) -> TailBodyNodes {
    TailBodyNodes {
        tail_id: "f3d:Design/BulkStream.dat:design-body-reference-tail#40".into(),
        tail_record_index: 10,
        nodes: suffixes
            .iter()
            .enumerate()
            .map(|(index, &suffix)| DesignCombineBodyNode {
                record_index: 20 + u32::try_from(index).unwrap(),
                body_entity_suffix: suffix,
                creating_scope_record_index: 2,
            })
            .collect(),
    }
}

#[test]
fn browser_identity_selects_one_of_two_bodies() {
    let records = Records {
        design_body_bindings: vec![
            pair("f3d:Design/BulkStream.dat", 0, 7, "f3d:brep:entity#1"),
            pair("f3d:Design/BulkStream.dat", 1, 8, "f3d:brep:entity#2"),
        ],
        ..Records::default()
    };
    let selected = collect(&records, &[tail(&[8])], &HeadConsumed::new());
    assert_eq!(
        selected.get(&("f3d:Design/BulkStream.dat".into(), 10)),
        Some(&Some(StoredBody::Held(
            BodyId::mint("f3d:brep:entity#2").unwrap()
        )))
    );
}

#[test]
fn browser_identity_selects_a_body_that_a_later_item_consumes() {
    let stream = "f3d:Design/BulkStream.dat";
    let mut consumed = pair(stream, 0, 7, "f3d:brep:entity#1");
    consumed.history_only = true;
    consumed.body = None;
    let records = Records {
        design_body_bindings: vec![consumed, pair(stream, 1, 8, "f3d:brep:entity#2")],
        ..Records::default()
    };
    let body = BodyId::mint("f3d:brep:entity#1").unwrap();
    let unread = StoredBody::Unread {
        blob: "BREP.a.smbh".into(),
        key: 1,
    };
    for (blob, key, expected) in [
        ("BREP.a.smbh", 1, StoredBody::Held(body.clone())),
        ("BREP.a.smbh", 2, unread.clone()),
        ("BREP.b.smbh", 1, unread),
    ] {
        let head_consumed = HeadConsumed::from([((blob.to_owned(), key), body.clone())]);
        assert_eq!(
            collect(&records, &[tail(&[7])], &head_consumed)
                .values()
                .next(),
            Some(&Some(expected)),
            "{blob} {key}"
        );
    }
}

#[test]
fn an_equal_entity_number_in_another_stream_does_not_bind() {
    let records = Records {
        design_body_bindings: vec![pair("f3d:Other/BulkStream.dat", 0, 7, "f3d:brep:entity#1")],
        ..Records::default()
    };
    assert_eq!(
        collect(&records, &[tail(&[7])], &HeadConsumed::new())
            .values()
            .next(),
        Some(&None)
    );
}

#[test]
fn duplicate_body_map_rows_do_not_choose_one() {
    let records = Records {
        design_body_bindings: vec![
            pair("f3d:Design/BulkStream.dat", 0, 7, "f3d:brep:entity#1"),
            pair("f3d:Design/BulkStream.dat", 1, 7, "f3d:brep:entity#2"),
        ],
        ..Records::default()
    };
    assert_eq!(
        collect(&records, &[tail(&[7])], &HeadConsumed::new())
            .values()
            .next(),
        Some(&None)
    );
}

#[test]
fn a_multi_body_operand_does_not_collapse_to_one_body() {
    let records = Records {
        design_body_bindings: vec![
            pair("f3d:Design/BulkStream.dat", 0, 7, "f3d:brep:entity#1"),
            pair("f3d:Design/BulkStream.dat", 1, 8, "f3d:brep:entity#1"),
        ],
        ..Records::default()
    };
    assert_eq!(
        collect(&records, &[tail(&[7, 8])], &HeadConsumed::new())
            .values()
            .next(),
        Some(&None)
    );
}

#[test]
fn a_current_body_identity_must_be_present_in_every_input_state() {
    use std::sync::Arc;
    let a = BodyId::mint("f3d:brep:entity#1").unwrap();
    let b = BodyId::mint("f3d:brep:entity#2").unwrap();
    let mut pool = EntityPool::default();
    let ai = pool.intern_body(&a);
    let bi = pool.intern_body(&b);
    let mut both = LiveState::default();
    Arc::make_mut(&mut both.bodies).insert(ai);
    Arc::make_mut(&mut both.bodies).insert(bi);
    assert_eq!(bound(&b, &pool, &[&both]), Some(b.clone()));
    assert_eq!(bound(&b, &pool, &[]), None);
    let mut consumed = both.clone();
    Arc::make_mut(&mut consumed.bodies).remove(bi);
    assert_eq!(bound(&b, &pool, &[&both, &consumed]), None);
}

#[test]
fn a_superseded_design_link_does_not_select_a_current_body() {
    let link = |ordinal, id: &str| {
        let value = cadmpeg_core::json!({
            "id": format!("f3d:brep:persistent-design-link#{ordinal}"),
            "target": {"kind":"body", "value":"f3d:brep:entity#1"},
            "design_id":id, "entity_kind":3, "design_reference":3, "ordinal":ordinal
        });
        serde_json::from_str(&value.to_string()).unwrap()
    };
    let records = Records {
        persistent_design_links: vec![link(0, "11"), link(1, "12")],
        design_body_bindings: vec![pair("f3d:Design/BulkStream.dat", 0, 7, "f3d:brep:entity#1")],
        ..Records::default()
    };
    let head_consumed = HeadConsumed::new();
    let current = StoredBodies::new(&records, &head_consumed);
    let body = BodyId::mint("f3d:brep:entity#1").unwrap();
    let design = "f3d:Design/BulkStream.dat";
    assert!(current.linked(design, "11", 3).is_empty());
    assert_eq!(current.linked(design, "12", 3), BTreeSet::from([&body]));
    assert!(current.linked(design, "12", 4).is_empty());
    assert!(current
        .linked("f3d:Other/BulkStream.dat", "12", 3)
        .is_empty());
}

#[test]
fn an_unstored_input_has_no_cached_resolution() {
    let body = BodyId::mint("f3d:brep:entity#3").unwrap();
    let pool = EntityPool::default();
    assert_eq!(bound(&body, &pool, &[]), None);
    let empty = LiveState::default();
    assert_eq!(bound(&body, &pool, &[&empty]), None);
}
