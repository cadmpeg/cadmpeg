// SPDX-License-Identifier: Apache-2.0
//! Constructions of feature overrides exchange when a configuration switches,
//! and what an override states beside its operation.

use super::*;

#[test]
fn a_feature_lists_what_it_states_beside_the_operation_that_applies() {
    use crate::design::feature::{BesideOperation, Driver};
    let mut record = unresolved(3);
    let own = record.definition.clone();
    assert_eq!(record.beside_operation(&own).count(), 0);
    record.unstated = Some(crate::topology::Unstated::Members);
    record.driven_by = Some(Driver::Feature(feature(1)));
    record.definition.refine = Some(false);
    let listed = |definition| record.beside_operation(definition).collect::<Vec<_>>();
    assert_eq!(
        listed(&own),
        [BesideOperation::Unstated, BesideOperation::DrivenBy]
    );
    assert_eq!(
        listed(&record.definition),
        [
            BesideOperation::Unstated,
            BesideOperation::DrivenBy,
            BesideOperation::Refine(false),
        ]
    );
}
