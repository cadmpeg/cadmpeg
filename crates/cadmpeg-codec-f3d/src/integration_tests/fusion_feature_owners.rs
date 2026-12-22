// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves with a feature of one component stored after the records of
//! another, or with result bodies in another component than the feature.

use cadmpeg_ir::ids::ProductDefinitionId;

use super::decode;

/// The root definition, and the component of the feature whose scope has the
/// record index `scope`.
fn owner(bytes: &[u8], scope: u32) -> (ProductDefinitionId, Option<ProductDefinitionId>) {
    let result = decode(bytes.to_vec());
    let ir = result.ir();
    let suffix = format!(":{scope}");
    let mut features = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.id.as_str().ends_with(&suffix));
    let feature = features.next().expect("the feature of the scope");
    assert!(features.next().is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !format!("{:?}", loss.code).contains("scope.owner")));
    (
        ir.design.scopes[0].definition.clone(),
        feature.component.clone(),
    )
}

/// The second occurrence of A is inserted into the root after component B.
#[test]
fn a_copied_occurrence_belongs_to_the_component_it_is_inserted_into() {
    let (root, owner) = owner(
        include_bytes!("../../../../corpus/f3d/occurrence_moved_second_instance.f3d"),
        525,
    );
    assert_eq!(owner, Some(root));
}

/// The target of the Combine is a body of the root, and the new component lists
/// the feature.
#[test]
fn a_combine_into_a_new_component_belongs_to_that_component() {
    let (root, owner) = owner(
        include_bytes!("../../../../corpus/f3d/combine_new_component.f3d"),
        456,
    );
    assert!(owner.is_some_and(|owner| owner != root));
}
