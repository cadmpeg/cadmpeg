// SPDX-License-Identifier: Apache-2.0
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

pub(in crate::design::feature_project) fn fixture() -> (DesignParameterScope, DesignBodyBinding) {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::BaseFeature,
        10,
    )
    .unwrap();
    let binding = DesignBodyBinding::try_from(DesignBodyBindingWire {
        id: "f3d:Design/BulkStream.dat:design-body-binding#10".to_owned(),
        stream: "Design/BulkStream.dat".to_owned(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: 7,
        asm_body_key_offset: 10,
        entity_suffix: 20,
        entity_suffix_offset: 18,
        blob_name: "BREP.body".to_owned(),
        blob_name_offset: 30,
        state: cadmpeg_f3d_native::records::bodies::DesignBodyBindingState {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            body: Some(cadmpeg_ir::ids::BodyId::try_from("f3d:model:body#1").unwrap()),
        },
    })
    .unwrap();
    (scope, binding)
}
