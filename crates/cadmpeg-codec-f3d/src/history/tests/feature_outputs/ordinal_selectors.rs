// SPDX-License-Identifier: Apache-2.0

use super::native_base_feature;
use crate::records::bodies::DesignBodyBinding;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_ir::ids::BodyId;

const BLOB: &str = "BREP.selected.smbh";

fn binding(stream: &str, offset: u64, selector: u64, history_only: bool) -> DesignBodyBinding {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:{stream}:design-body-binding#{offset}"),
        "stream": stream, "pair_count": 1, "pair_ordinal": 0,
        "asm_body_key": selector, "asm_body_key_offset": offset,
        "entity_suffix": 20 + offset, "entity_suffix_offset": offset + 8,
        "blob_name": BLOB, "blob_name_offset": offset + 16, "history_only": history_only
    }))
    .unwrap()
}

fn keyed(body: &BodyId, ordinal: u32, key: u64) -> BodyNativeKey {
    BodyNativeKey {
        record_index: ordinal + 1,
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            crate::ids::ID_FORMAT,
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
fn history_only_bindings_of_an_ordinal_body_map_are_listed() {
    let bodies = [entity(1), entity(2), entity(3)];
    let keys = [
        keyed(&bodies[0], 0, 1),
        keyed(&bodies[1], 1, 5),
        keyed(&bodies[2], 2, 9),
    ];
    let ordinal_stream = "Design/BulkStream.dat";
    let keyed_stream = "Design2/BulkStream.dat";
    let bindings = [
        binding(ordinal_stream, 0, 0, true),
        binding(ordinal_stream, 32, 1, false),
        binding(ordinal_stream, 64, 2, false),
        binding(keyed_stream, 0, 0, true),
        binding(keyed_stream, 32, 1, false),
        binding(keyed_stream, 64, 7, false),
    ];
    let listed = crate::brep::ordinal_history_only_bindings(&bindings, &keys).unwrap();
    assert_eq!(
        listed,
        std::collections::HashSet::from([bindings[0].id().clone()])
    );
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
    let binding = binding("Design/BulkStream.dat", 0, 0, true);
    for ordinal in [false, true] {
        let ordinal_bindings = if ordinal {
            std::collections::HashSet::from([binding.id().clone()])
        } else {
            std::collections::HashSet::new()
        };
        let bound = crate::history::feature_outputs::bind_source_outputs(
            &[crate::design::stored_results::Producer {
                scope: &scope,
                id: crate::record_ids::neutral_feature_id(&scope),
                group: None,
                results: None,
                history_bindings: Some(vec![&binding]),
            }],
            &mut [],
            &bodies,
            &Default::default(),
            Some(BLOB),
            &keys,
            &ordinal_bindings,
        )
        .unwrap();
        let expected = if ordinal { &by_ordinal } else { &by_key };
        assert_eq!(
            bound.bodies.get(&scope.id),
            Some(&vec![expected.clone()]),
            "{ordinal}"
        );
    }
}
