// SPDX-License-Identifier: Apache-2.0
//! A current body that no history stores is inherited by every state, with
//! the loss that says its placement is the current one.

use super::*;

#[test]
fn a_current_body_in_no_history_is_inherited_by_every_state_with_a_loss() {
    let definition =
        ProductDefinitionId::mint("test:design:definition#root").expect("identity grammar");
    let bodies = [
        body("kept", None).id,
        BodyId::mint("f3d:mesh:entity#imported").expect("identity grammar"),
    ]
    .into_iter()
    .collect::<BTreeSet<_>>();
    let (held, inherited) = held(&bodies, &["f3d:brep:"]);
    assert_eq!(held, vec![BTreeSet::from([body("kept", None).id])]);
    let loss = inherited_bodies(&definition, &inherited).expect("a loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyInherited.kind());
    assert!(
        loss.message.contains("f3d:mesh:entity#imported")
            && !loss.message.contains("f3d:brep:entity#kept"),
        "{}",
        loss.message
    );
    assert!(inherited_bodies(&definition, &BTreeSet::new()).is_none());
}
