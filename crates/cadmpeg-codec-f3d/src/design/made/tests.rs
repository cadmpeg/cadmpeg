// SPDX-License-Identifier: Apache-2.0

use super::{Made, MadeBodies};
use crate::design::feature_project::paste_copy::tests::{component_body, paste_scope};
use crate::design::features::ordinals;
use crate::design::stored_results;
use crate::design::test_support::synthetic_feature_timelines;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_ir::ids::BodyId;

fn body(id: u32) -> BodyId {
    BodyId::try_from(format!("f3d:model:body#{id}").as_str()).unwrap()
}

#[test]
fn only_the_bodies_that_the_history_gives_are_published() {
    let changed = |bodies: &[u32], unbound: &[u32]| Made::Changed {
        bodies: bodies.iter().copied().map(body).collect(),
        unbound: unbound.iter().copied().map(body).collect(),
        inactive: bodies.is_empty(),
    };
    for (made, makes_a_body, bodies, unbound) in [
        (Made::Unread, false, vec![], vec![]),
        (Made::Named(vec![body(1)]), true, vec![], vec![]),
        (Made::Named(Vec::new()), false, vec![], vec![]),
        (
            Made::NamedInHistory(vec![body(1)]),
            true,
            vec![body(1)],
            vec![],
        ),
        (changed(&[1], &[2]), true, vec![body(1)], vec![body(2)]),
        (changed(&[], &[2]), false, vec![], vec![body(2)]),
    ] {
        assert_eq!(made.makes_a_body(), makes_a_body, "{made:?}");
        assert_eq!(made.published(), (bodies, unbound), "{made:?}");
    }
}

#[test]
fn a_record_names_the_bodies_that_a_decode_without_history_reads() {
    let scopes = [paste_scope(&[], &[20])];
    let timelines = synthetic_feature_timelines(&scopes);
    let made = |bindings: &[_]| {
        let stored = stored_results::read(
            &scopes,
            crate::design::test_support::order_of(&timelines),
            &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
            &BodyRows::new(bindings),
        );
        MadeBodies::named(stored).of(&scopes[0].id).clone()
    };
    let binding = component_body(20, "f3d:model:body#1", 3);
    assert_eq!(made(&[binding]), Made::Named(vec![body(1)]));
    assert_eq!(made(&[]), Made::Unread);
}
