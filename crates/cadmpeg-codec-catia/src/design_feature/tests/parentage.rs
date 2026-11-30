// SPDX-License-Identifier: Apache-2.0

use crate::design_feature::tests::{design_object, feature, transfer};
use crate::design_feature::DesignFeatureTransfer;
use crate::native::CatiaNative;
use cadmpeg_ir::document::CadIr;

const PARENT: &str = "synthetic:test:object#parent";
const GROUP: &str = "synthetic:test:object#group";
const CHILD: &str = "synthetic:test:object#child";

/// The owner of each feature of `features` (a design object and its ordinal)
/// over the owner links of `objects`.
fn owners(objects: &[(&str, Option<&str>)], features: &[(&str, u64)]) -> Vec<Option<&'static str>> {
    let native = CatiaNative {
        design_objects: objects
            .iter()
            .map(|(id, owner)| design_object(id, *owner))
            .collect(),
        ..CatiaNative::default()
    };
    let mut transfer = transfer(features);
    transfer.assign_dependencies(&native);
    let ids = [PARENT, GROUP, CHILD].map(|object| (object, feature(object, 0).id));
    transfer
        .operations
        .iter()
        .map(|record| {
            let owner = record.owner.as_ref()?;
            let (object, _) = ids.iter().find(|(_, id)| id == owner)?;
            Some(*object)
        })
        .collect()
}

#[test]
fn assigns_the_nearest_transferred_ancestor_on_an_exact_owner_chain() {
    assert_eq!(
        owners(
            &[(PARENT, None), (CHILD, Some(PARENT))],
            &[(PARENT, 10), (CHILD, 20)]
        ),
        [None, Some(PARENT)]
    );
    assert_eq!(
        owners(
            &[(PARENT, None), (GROUP, Some(PARENT)), (CHILD, Some(GROUP))],
            &[(PARENT, 10), (CHILD, 20)]
        ),
        [None, Some(PARENT)]
    );
}

#[test]
fn a_feature_has_no_owner_that_does_not_precede_it() {
    assert_eq!(
        owners(
            &[(PARENT, None), (CHILD, Some(PARENT))],
            &[(PARENT, 20), (CHILD, 10)]
        ),
        [None, None]
    );
    assert_eq!(owners(&[(CHILD, Some(CHILD))], &[(CHILD, 0)]), [None]);
    assert_eq!(
        owners(
            &[(PARENT, Some(CHILD)), (CHILD, Some(PARENT))],
            &[(PARENT, 0), (CHILD, 0)]
        ),
        [None, None]
    );
    assert_eq!(owners(&[(CHILD, None)], &[]), Vec::<Option<&str>>::new());
}

#[test]
fn the_arena_holds_each_owner_as_the_regeneration_parent() {
    let mut transfer: DesignFeatureTransfer = transfer(&[(PARENT, 10), (CHILD, 20)]);
    let [parent, child] = [PARENT, CHILD].map(|object| feature(object, 0).id);
    transfer.operations[1].owner = Some(parent.clone());
    let mut ir = CadIr::empty();
    transfer.write_arenas(&mut ir).unwrap();
    assert_eq!(ir.model.features.len(), 2);
    assert_eq!(ir.model.feature_regeneration_parent(&child), Some(&parent));
    assert_eq!(ir.model.feature_regeneration_parent(&parent), None);
}
