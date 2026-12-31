// SPDX-License-Identifier: Apache-2.0
//! The loss for a hole whose state is assumed to be that of its thread.

use super::tapped;
use crate::design_v11::body::tests::scope_at;
use crate::design_v11::records::Records;
use crate::design_v11::StateTailsIndex;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopeTailFlags,
};

/// The message of the loss for the state of the hole `scopes[0]`, where that
/// hole and the other scopes bind `histories`.
fn assumed_result(
    scopes: &[DesignParameterScope],
    histories: [&'static str; 2],
    demand: DecodeDemand,
) -> Option<String> {
    let records = Records {
        design_parameter_scopes: scopes.to_vec(),
        ..Default::default()
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input_with_demand(&arena, &policy, 0, demand).unwrap();
    let history = |id: &str| Some(histories[usize::from(id != scopes[0].id)]);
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

    // The scope that links the thread can be the hole or another one.
    for own in [true, false] {
        let mut linked = pair.to_vec();
        let mut item = scope_at(DesignScopePayload::Thread(None), 50);
        let holder = if own { &mut linked[0] } else { &mut item };
        holder.linked_scopes = vec![holder.record_index, pair[1].record_index];
        linked.push(item);
        assert_eq!(assumed_result(&linked, one, everything), None);
    }

    let mut without_result = pair.clone();
    without_result[0].tail_flags = Some(DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: true,
        rolled_back: false,
        no_result_offset: 0,
        envelope_offset: None,
    });
    assert_eq!(assumed_result(&without_result, one, everything), None);
}
