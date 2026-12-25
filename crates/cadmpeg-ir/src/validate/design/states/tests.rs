// SPDX-License-Identifier: Apache-2.0

use super::{records, States};
use crate::topology::body_reach::tests::cube_with_every_use;
use crate::validate::design::fixture::document;

#[test]
fn a_state_on_the_current_geometry_holds_each_record_that_its_bodies_name() {
    let mut ir = document();
    ir.geometry = cube_with_every_use();
    let states = States::new(&ir);
    states.check_read().unwrap();
    let evaluation = ir.design.evaluations[0].id.as_str();
    for (arena, id, _) in records(&ir.geometry) {
        assert_eq!(
            states.holds_id(evaluation, arena.label(), id),
            Some(true),
            "{id}"
        );
    }
}
