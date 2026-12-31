// SPDX-License-Identifier: Apache-2.0

use super::native_base_feature;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_ir::ids::BodyId;

const BLOB: &str = "BREP.selected.smbh";

fn history_only_binding(selector: u64, selector_ordinal: bool) -> DesignBodyBinding {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-body-binding#0",
        "stream": "Design/BulkStream.dat", "pair_count": 1, "pair_ordinal": 0,
        "asm_body_key": selector, "asm_body_key_offset": 0,
        "entity_suffix": 20, "entity_suffix_offset": 8,
        "blob_name": BLOB, "blob_name_offset": 16, "history_only": true,
        "selector_ordinal": selector_ordinal
    }))
    .unwrap()
}

fn keyed(body: &BodyId, ordinal: u32, key: u64) -> BodyNativeKey {
    BodyNativeKey {
        record_index: ordinal + 1,
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            cadmpeg_f3d_native::ids::ID_FORMAT,
        ),
        body: body.clone(),
        body_ordinal: ordinal,
        source_brep: Some(BLOB.into()),
        asm_body_key: Some(key),
    }
}

fn entity(slot: u32) -> BodyId {
    BodyId::mint(format!("f3d:brep/selected.smbh/brep:entity#{slot}")).unwrap()
}

#[test]
fn a_history_only_binding_of_an_ordinal_body_map_selects_by_ordinal() {
    let (_, scope, _, template) = native_base_feature();
    let by_ordinal = entity(1);
    let by_key = entity(2);
    let keys = [keyed(&by_ordinal, 0, 1), keyed(&by_key, 1, 0)];
    let bodies = [&by_ordinal, &by_key].map(|id| {
        let mut body = template.clone();
        body.id = id.clone();
        body
    });
    for ordinal in [false, true] {
        let binding = history_only_binding(0, ordinal);
        let bound = crate::history::feature_outputs::bind_source_outputs(
            &crate::design::stored_results::StoredResults {
                producers: vec![crate::design::stored_results::Producer {
                    scope: &scope,
                    id: crate::record_ids::neutral_feature_id(&scope),
                    group: None,
                    results: None,
                    history_bindings: Some(vec![&binding]),
                }],
                named: std::collections::HashMap::new(),
            },
            &mut [],
            &bodies,
            &Default::default(),
            Some(BLOB),
            &keys,
        )
        .unwrap();
        let expected = if ordinal { &by_ordinal } else { &by_key };
        assert_eq!(
            *bound.made.of(&scope.id),
            crate::design::made::Made::NamedInHistory(vec![expected.clone()]),
            "{ordinal}"
        );
    }
}
