// SPDX-License-Identifier: Apache-2.0
//! Admission of legacy values as formula candidates.

use crate::native::CatiaNative;
use crate::test_support::test_legacy_run::Run;

/// One named value and one inline value.
fn legacy_values() -> CatiaNative {
    let mut run = Run::new(&[]);
    run.identity(1).value_head("LENGTH", 10);
    run.identity(2)
        .text("name", "Width")
        .real_value("LENGTH", 12.5)
        .head("Pad", 11);
    run.identity(3).field_real("Depth", 4.0);
    CatiaNative::decode(&run.closed())
}

fn assert_first_candidate_refused(native: &CatiaNative) {
    crate::test_support::with_entity_limit(0, |ctx| {
        let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) =
            crate::formula::transfer_parameters(
                ctx,
                &crate::native::named_records::NamedRecords::new(&[], native),
                native,
                &crate::decode::ModelingGraphScope::Unscoped,
                None,
            )
        else {
            panic!("legacy candidate must exceed the zero entity limit");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::Entities
        );
        assert_eq!(limit.used, 0);
        assert_eq!(limit.operation, "admit CATIA formula candidate");
    });
}

#[test]
fn each_legacy_value_charges_the_entity_limit() {
    let mut typed = legacy_values();
    typed.legacy_entity_runs[0].fields.clear();
    let mut inline = legacy_values();
    inline.legacy_entity_runs[0].typed_values.clear();
    for native in [typed, inline] {
        assert_first_candidate_refused(&native);
    }
}

#[test]
fn legacy_candidates_transfer_under_service_profile() {
    let native = legacy_values();
    let transfer = crate::test_support::with_service_context(|ctx| {
        crate::formula::transfer_parameters(
            ctx,
            &crate::native::named_records::NamedRecords::new(&[], &native),
            &native,
            &crate::decode::ModelingGraphScope::Unscoped,
            None,
        )
    })
    .expect("transfer parameters");
    assert_eq!(transfer.parameters.len(), 2);
}
