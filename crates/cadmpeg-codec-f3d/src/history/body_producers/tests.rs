// SPDX-License-Identifier: Apache-2.0

use super::{read, BodyProducerIndex};
use crate::history::edge_recipe_scope::Sources;
use crate::history::scope_graph::ScopeHistoryGraph;
use crate::test_support::history::{delta_state, history, history_scope};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use std::collections::BTreeSet;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SLOT: i64 = 5;

/// A history with the states 9 -> 2 -> `oldest`, whose state 2 makes the body
/// with `SLOT`.
fn made_history(source: &str, oldest: i64) -> AsmHistory {
    let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}:asm-history#1");
    let states = [
        (9, Some(2), Some(SLOT)),
        (2, Some(oldest), Some(SLOT)),
        (oldest, None, None),
    ]
    .map(|(state_id, previous, body)| {
        (
            AsmDeltaState {
                next_ref: previous,
                ..delta_state(format!("{id}:asm-delta-state#{state_id}"), &id, state_id)
            },
            Some(AsmHistoricalTopology {
                bodies: body.into_iter().collect(),
                ..AsmHistoricalTopology::default()
            }),
            body.into_iter()
                .map(|entity_ref| AsmEntityVersion {
                    entity_ref,
                    record_ref: entity_ref,
                })
                .collect(),
        )
    });
    history(id.clone(), 0, None, false, states.into())
}

fn producers(known: bool, sources: &[Option<&str>]) -> BTreeSet<u32> {
    let scope = |kind, record: u32, state, previous| {
        history_scope(
            &format!("{STREAM}:design-parameter-scope#{record}"),
            kind,
            record,
            Some(state),
            Some(previous),
        )
    };
    let mut stitch = scope(DesignFeatureKind::SurfaceStitch, 300, 9, 2);
    stitch.identity_history = known.then(|| "a.smbh".to_owned());
    let operands = sources
        .iter()
        .zip(31..)
        .map(|(source, record)| {
            let mut draft =
                crate::design::test_support::body_recipe_operand_draft(STREAM, 300, record * 10);
            draft.resolved_body_slot = Some(SLOT);
            let mut operand = DesignBodyRecipeOperand::try_new(draft).unwrap();
            operand.resolved_brep_source = source.map(str::to_owned);
            operand
        })
        .collect();
    let native = F3dNative {
        asm_histories: vec![made_history("a.smbh", 1), made_history("b.smbh", 3)],
        design_parameter_scopes: vec![
            scope(DesignFeatureKind::Extrude, 100, 2, 1),
            scope(DesignFeatureKind::Extrude, 200, 2, 3),
            stitch,
        ],
        design_body_recipe_operands: operands,
        ..F3dNative::default()
    };
    let graph = ScopeHistoryGraph::new(
        &native.design_parameter_scopes,
        &[],
        &[],
        Sources {
            operands: &[],
            recipes: &[],
            tags: &[],
            primary_brep: None,
        },
        &[],
        &native.asm_histories,
        &[],
    );
    let stitch = &native.design_parameter_scopes[2];
    let indexed = BodyProducerIndex::new(&native, &graph).read(&native, &graph, stitch);
    let records = |scopes: Vec<&DesignParameterScope>| {
        scopes
            .into_iter()
            .map(|scope| scope.record_index)
            .collect::<BTreeSet<_>>()
    };
    let indexed = records(indexed);
    assert_eq!(records(read(&native, &graph, stitch)), indexed);
    indexed
}

#[test]
fn a_feature_consumes_the_maker_of_an_operand_body_in_the_history_of_that_operand() {
    assert_eq!(producers(true, &[None]), BTreeSet::from([100]));
    assert_eq!(producers(true, &[Some("b.smbh")]), BTreeSet::from([200]));
    assert_eq!(
        producers(true, &[None, Some("b.smbh")]),
        BTreeSet::from([100, 200])
    );
    assert_eq!(producers(false, &[None]), BTreeSet::new());
    assert_eq!(producers(false, &[Some("a.smbh")]), BTreeSet::from([100]));
    assert_eq!(producers(false, &[Some("b.smbh")]), BTreeSet::from([200]));
}
