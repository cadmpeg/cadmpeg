// SPDX-License-Identifier: Apache-2.0
//! Instance names of fixed local occurrence frames.

use super::{
    carrier, guid, placed, project_carriers, two_component_stream,
    DesignComponentOccurrencePlacement, COMPONENT_BODY, DOCUMENT_ROOT, ROOT_BODY,
};

#[test]
fn a_named_fixed_carrier_names_its_occurrence_with_a_loss() {
    const NAMED: &str = "5e0f1c84-2b6a-4d39-9c1e-7a3b8d2f6e41";
    const UNNAMED: &str = "c3a7e2d9-81f4-4b6e-a05c-2d9e6b1f8a37";
    let named = carrier(
        100,
        NAMED,
        DesignComponentOccurrencePlacement::Base,
        DOCUMENT_ROOT,
    )
    .with_instance_name("Bracket:Left".to_owned())
    .unwrap();
    let unnamed = carrier(
        500,
        UNNAMED,
        placed(2, crate::xref::IDENTITY_ROWS),
        DOCUMENT_ROOT,
    );
    let projection = project_carriers(
        &[named, unnamed],
        &two_component_stream(Some(276)),
        &[COMPONENT_BODY, ROOT_BODY],
    );
    let name = |key: &str| {
        projection
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence.id == crate::record_ids::neutral_component_occurrence_id(&guid(key))
            })
            .expect("occurrence")
            .name
            .clone()
    };
    assert_eq!(name(NAMED).as_deref(), Some("Bracket:Left"));
    assert_eq!(name(UNNAMED), None);
    let codes = projection
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [crate::loss::F3dLossCode::LocalOccurrenceInstanceNameAssumed.kind()]
    );
    assert!(projection.losses[0]
        .message
        .starts_with("1 local occurrence(s)"));
}
