// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::{OccurrenceId, SolverSettingsId};
use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::scalar::FiniteReal;

#[test]
fn overflowed_scaled_real_is_counted_as_unwritten() {
    let settings = SolverSettings {
        values: BTreeMap::from([(
            "physxRigidBody:sleepThreshold".to_owned(),
            SolverValue::Real {
                value: FiniteReal::new(1e305).expect("finite"),
                dimension: Quantity::of(2, 0, 0, -2),
            },
        )]),
        ..SolverSettings::new(
            SolverSettingsId::mint("test:model:solver#overflow").unwrap(),
            "physx".to_owned(),
            "PhysxRigidBodyAPI".to_owned(),
            SolverTarget::Occurrence {
                occurrence: OccurrenceId::mint("test:model:occ#0").unwrap(),
            }
            .into(),
        )
    };
    let (_schemas, lines, unwritten) = super::lines(&settings, 1e-6);
    assert!(
        lines.iter().all(|line| !line.contains("inf")),
        "unexpected inf in {lines:?}"
    );
    assert_eq!(unwritten, 1);
}
