// SPDX-License-Identifier: Apache-2.0
//! The loss for a hole whose state is assumed to be that of its thread.

use super::tapped;
use crate::design_v11::records::Records;
use crate::design_v11::StateTailsIndex;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};

/// The message of the loss for the state of a hole that is assumed to be that
/// of its thread, where the two bind `histories`.
fn assumed_result(
    pair: &[DesignParameterScope; 2],
    histories: [&'static str; 2],
    demand: DecodeDemand,
) -> Option<String> {
    let records = Records {
        design_parameter_scopes: pair.to_vec(),
        ..Default::default()
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input_with_demand(&arena, &policy, 0, demand).unwrap();
    let history = |id: &str| Some(histories[usize::from(id != pair[0].id)]);
    let loss = StateTailsIndex::new(&records).assumed_results(&ctx, history)?;
    assert_eq!(loss.code, F3dLossCode::HistoryHoleThreadStateAssumed.kind());
    Some(loss.message)
}

#[test]
fn the_state_of_a_hole_without_a_current_body_is_assumed() {
    let everything = DecodeDemand::everything();
    let one = ["one", "one"];
    let current = tapped();
    assert_eq!(assumed_result(&current, one, everything), None);

    let mut pair = current;
    for scope in &mut pair {
        scope.unbound_outputs = std::mem::take(&mut scope.output_bodies);
    }
    let message = assumed_result(&pair, one, everything).expect("the assumed state");
    assert!(message.starts_with("1 Hole scope(s)"), "{message}");
    assert!(message.contains(&pair[0].id), "{message}");

    assert_eq!(assumed_result(&pair, ["one", "other"], everything), None);
    let stateless = everything.without(Product::StoredStates);
    assert_eq!(assumed_result(&pair, one, stateless), None);

    let mut linked = pair.clone();
    linked[0].linked_scopes = vec![linked[0].record_index, linked[1].record_index];
    assert_eq!(assumed_result(&linked, one, everything), None);

    for (no_result, rolled_back) in [(true, false), (false, true)] {
        let mut unheld = pair.clone();
        unheld[0].tail_flags = Some(DesignScopeTailFlags {
            wide_state: None,
            state_offset: 0,
            no_result,
            rolled_back,
            no_result_offset: 0,
            envelope_offset: None,
        });
        assert_eq!(assumed_result(&unheld, one, everything), None);
    }
}
