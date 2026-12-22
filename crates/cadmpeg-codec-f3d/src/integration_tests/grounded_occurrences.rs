// SPDX-License-Identifier: Apache-2.0
//! The grounding that a design states for its component occurrences.

use std::collections::BTreeMap;

use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::empty_attribute_occurrences::{
    grounded_local_component_design, Grounding,
};

const NEW_COMPONENT: &str = "54F9ACE8-B5B8-4A6E-B582-64F629511DE4";
const PIN: &str = "21E03EC1-0E53-406D-A852-6D088D4D1E95";

/// The stated grounding of the occurrence of each record 401 to 404, and the
/// loss codes.
fn grounding(state: Grounding) -> (BTreeMap<u32, Option<bool>>, Vec<String>) {
    let (bulk, meta) = grounded_local_component_design(state);
    let result = super::decode(f3d_with_breps_and_design(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
    ));
    super::assert_valid(&result);
    let ir = result.ir();
    assert_eq!(ir.model.occurrences.len(), 4);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one design scope: {:#?}", ir.design.scopes)
    };
    let stated = (401..=404)
        .map(|record| {
            let mut occurrences = ir
                .model
                .occurrences
                .iter()
                .filter(|occurrence| occurrence.id.as_str().contains(&format!("{record:012}")));
            let occurrence = occurrences.next().expect("the occurrence of a record");
            assert!(occurrences.next().is_none(), "one occurrence of {record}");
            let design = scope.occurrences.get(&occurrence.id);
            (record, design.and_then(|design| design.grounded))
        })
        .collect();
    let losses = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    (stated, losses)
}

#[test]
fn an_occurrence_states_whether_it_is_grounded_to_its_parent() {
    for to_parent in [&[][..], &[401, 403], &[402], &[401, 402, 403, 404]] {
        let (stated, losses) = grounding(Grounding {
            to_parent,
            item_type: NEW_COMPONENT,
        });
        for (record, grounded) in stated {
            assert_eq!(grounded, Some(to_parent.contains(&record)), "{record}");
        }
        assert!(!losses.contains(&"assembly.occurrence-pin-native".to_owned()));
    }
}

/// A pin fixes an occurrence that is not grounded to its parent.
#[test]
fn a_pin_leaves_the_other_occurrences_unstated() {
    let (stated, losses) = grounding(Grounding {
        to_parent: &[401],
        item_type: PIN,
    });
    assert_eq!(
        stated,
        BTreeMap::from([(401, Some(true)), (402, None), (403, None), (404, None)])
    );
    assert_eq!(
        losses
            .iter()
            .filter(|code| *code == "assembly.occurrence-pin-native")
            .count(),
        1
    );
}
