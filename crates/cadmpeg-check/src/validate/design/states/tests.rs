// SPDX-License-Identifier: Apache-2.0

use super::{records, States};
use cadmpeg_ir::test_support::design::document;
use cadmpeg_ir::test_support::topology::cube_with_every_use;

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

#[test]
fn an_ordered_container_rollback_naming_no_member_has_no_built_extent() {
    use crate::validate::design::index::{DesignIndex, StateAt};
    use cadmpeg_ir::design::container::{Container, Rollback};
    use cadmpeg_ir::design::evaluation::Position;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::queries::design::DesignRecords;
    use cadmpeg_ir::test_support::design::{feature, id};
    let mut ir = document();
    if let Container::Ordered { rollback, .. } = &mut ir.design.containers[0] {
        *rollback = Some(Rollback::Before(Member::Feature(feature("missing"))));
    }
    let container_id = ir.design.containers[0].id().clone();
    let records = DesignRecords::new(&ir);
    let index = DesignIndex::with_records(records);
    let after = Position::After(Member::Container(container_id));
    let _ = id::<cadmpeg_ir::ids::FeatureId>("feature", "missing");
    assert!(index
        .state_features(StateAt::Position(
            cadmpeg_ir::queries::design::PositionKey::of(&after)
        ))
        .is_none());
}
