// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::text::NonBlankString;

use cadmpeg_f3d_native::records::feature::scope_joint::OperandContainer;

#[test]
fn joint_placed_identity_occurrences_count_each_inserted_design_once() {
    let occurrence = |id: &str, scope: &str| -> cadmpeg_ir::products::Occurrence {
        let prototype = if scope == "external" {
            crate::xref::document_definition_id(&format!("{id}.f3d"))
        } else {
            cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product_definition#1").unwrap()
        };
        cadmpeg_ir::products::Occurrence::new(
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{id}")).unwrap(),
            prototype,
            Some(cadmpeg_ir::transform::Transform::identity()),
        )
    };
    let occurrences = [
        occurrence("xref-0-0", "external"),
        occurrence("xref-1-0", "external"),
        occurrence("local", "local"),
    ];
    let external = OperandContainer::External {
        document: NonBlankString::new("7b14bb25-3d8a-422c-9b0c-0805a6ef037c"),
    };
    let named = OperandContainer::Occurrence {
        occurrence: occurrences[1].id.clone(),
        occurrence_path: Vec::new(),
    };
    let missing = OperandContainer::External { document: None };
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(
            &occurrences,
            [&missing, &missing]
        ),
        0
    );
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(
            &occurrences,
            [&missing, &named]
        ),
        1
    );
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(
            &occurrences,
            [&external, &external]
        ),
        1
    );
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(&occurrences, [&named]),
        1
    );
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(
            &occurrences,
            [&named, &external]
        ),
        2
    );
    assert_eq!(
        crate::design::assembly::joint_placed_identity_occurrences(&occurrences, []),
        0
    );
    assert_eq!(
        crate::design::assembly::joint_placed_occurrence_loss(1).map(|loss| loss.code),
        Some(crate::loss::F3dLossCode::JointPlacedOccurrenceUnsolved.kind())
    );
    assert!(crate::design::assembly::joint_placed_occurrence_loss(0).is_none());
}

#[test]
fn placed_occurrences_leave_the_joint_placed_count() {
    use crate::loss::F3dLossCode;
    let other = F3dLossCode::AssemblyRootPathIdentitiesNative.note("1 scope");
    let notes = |count| {
        vec![
            other.clone(),
            crate::design::assembly::joint_placed_occurrence_loss(count).unwrap(),
        ]
    };
    let mut losses = notes(3);
    crate::design::assembly::release_joint_placed(&mut losses, 0);
    assert_eq!(losses, notes(3));
    crate::design::assembly::release_joint_placed(&mut losses, 2);
    assert_eq!(losses, notes(1));
    crate::design::assembly::release_joint_placed(&mut losses, 4);
    assert_eq!(losses, std::slice::from_ref(&other));
    crate::design::assembly::release_joint_placed(&mut losses, 1);
    assert_eq!(losses, [other]);
}

#[test]
fn joint_placed_count_uses_structured_count_not_message_text() {
    let mut note = crate::design::assembly::joint_placed_occurrence_loss(3).unwrap();
    assert_eq!(note.tally(), Some(3));
    note.message = "occurrences could not be placed".into();
    let mut losses = vec![note];
    crate::design::assembly::release_joint_placed(&mut losses, 2);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].tally(), Some(1));

    let uncounted = crate::loss::F3dLossCode::JointPlacedOccurrenceUnsolved
        .note("4 occurrences could not be placed")
        .about(crate::design::assembly::JOINT_PLACED_ROOT);
    let mut losses = vec![uncounted.clone()];
    crate::design::assembly::release_joint_placed(&mut losses, 1);
    assert_eq!(losses, [uncounted]);
}
