// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save that mirrors a body and removes the original.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, history_graph, operation, picks, rows, wire};
use crate::F3dCodec;

#[test]
fn a_mirrored_then_removed_body_is_generated_by_the_extrude_that_made_it() {
    // Fusion: Extrude1, a cut, Mirror1 of the body across YZ as a new body,
    // then RemoveBody of the original. The final model holds the copy.
    let bytes = include_bytes!("../../../../corpus/f3d/mirror_remove.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let wire = wire(result.ir());
    let mirror_feature = feature(&wire, "Mirror1");
    let mirror = operation(mirror_feature, "pattern");
    assert_eq!(mirror["seeds"]["kind"], "bodies", "{mirror}");
    assert_eq!(picks(&mirror["seeds"]["bodies"]).len(), 1, "{mirror}");
    assert_eq!(mirror["layout"]["kind"], "mirror", "{mirror}");
    let [plane] = rows(&mirror["layout"]["value"]["plane"]["inputs"]) else {
        panic!("one plane reference: {mirror}");
    };
    let [plane] = picks(&plane["reference"]["value"]) else {
        panic!("one plane pick: {mirror}");
    };
    assert_eq!(
        plane["target"],
        json!({"kind": "principal", "value": {"entity": "yz_plane"}})
    );
    assert_eq!(
        plane["witness"]["point"],
        json!({"x": 0.0, "y": 0.0, "z": 0.0})
    );
    assert_eq!(
        plane["witness"]["direction"],
        json!({"x": 1.0, "y": 0.0, "z": 0.0})
    );
    let removed_feature = feature(&wire, "RemoveBody-Body1");
    let removed = operation(removed_feature, "delete_bodies");
    assert_eq!(removed["retain"], "delete_selected", "{removed}");
    assert_eq!(picks(&removed["bodies"]).len(), 1, "{removed}");

    let mut native = crate::test_support::native_fixture::f3d_native(result.ir());
    assert!(native
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::states)
        .all(|state| state.transition.is_none()));
    native.asm_histories = crate::test_support::design_facts::source_histories(bytes);
    let graph = history_graph(&native);
    let scope_of = |row: &serde_json::Value| {
        native
            .design_parameter_scopes
            .iter()
            .find(|scope| Some(scope.id.as_str()) == row["native_ref"].as_str())
            .expect("feature scope")
    };
    let extrude = scope_of(feature(&wire, "Extrude1"));
    for row in [mirror_feature, removed_feature] {
        let producers = crate::history::body_producers::read(&native, &graph, scope_of(row));
        assert!(
            producers.iter().any(|producer| producer.id == extrude.id),
            "{row}"
        );
    }
    let history = graph
        .history_id(extrude)
        .and_then(|id| native.asm_histories.iter().find(|history| history.id == id))
        .expect("extrude history");
    let state = history
        .states()
        .iter()
        .find(|state| Some(state.state_id) == extrude.history_state_id())
        .expect("extrude state");
    assert_eq!(
        state
            .transition
            .as_ref()
            .expect("transition")
            .topology
            .bodies
            .inserted,
        [1]
    );
}
