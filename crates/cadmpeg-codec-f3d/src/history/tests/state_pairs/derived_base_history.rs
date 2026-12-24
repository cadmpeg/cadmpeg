// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the saved result bodies of a derived base
//! scope.

use crate::history::scope_histories::bind_scope_histories;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::loss::F3dLossCode;
use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use crate::records::feature::derived_base::{
    DesignDerivedBaseOwner, DesignDerivedBaseRun, DesignDerivedBaseSource,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// A history of the BREP `source` that stores the states 2 and 3.
fn history(source: &str) -> AsmHistory {
    let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
    let state = |state_id: i64, previous: Option<i64>| {
        (
            AsmDeltaState {
                id: format!("{id}:asm-delta-state#{state_id}"),
                parent: id.clone(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: previous,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )
    };
    let states = vec![state(3, Some(2)), state(2, None)];
    crate::test_support::history::history(id.clone(), 0, None, false, states)
}

/// The body-map pair of the entity `entity_suffix` with the BREP `source`.
fn binding(entity_suffix: u64, source: &str) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        component_owner: None,
        component_owner_unresolved: false,
        history_only: true,
        selector_ordinal: false,
        consumers: Vec::new(),
        id: format!("{STREAM}:design-body-binding#0"),
        stream: "Design/BulkStream.dat".into(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: 1,
        asm_body_key_offset: 0,
        entity_suffix,
        entity_suffix_offset: 8,
        blob_name: format!("BREP.{source}.smbh"),
        blob_name_offset: 16,
        body: None,
    })
    .unwrap()
}

fn located<T>(value: T) -> Located<T> {
    Located { value, offset: 0 }
}

/// A derived base scope on the states 2 and 3, with the changes of `edit`.
fn scope(record: u32, edit: impl FnOnce(&mut DesignParameterScope)) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::native("Derived Base Feature"),
        record,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(3);
            draft.previous_history_state_id = Some(2);
            draft.layout_fixture_tail();
        })
        .unwrap();
    edit(&mut scope);
    scope
}

fn mirrored(record: u32, result: u32) -> DesignParameterScope {
    scope(record, |scope| {
        scope.derived_base_owner = Some(DesignDerivedBaseOwner {
            record_index: located(50),
            repeat_offset: 0,
            result_body: Some(located(result)),
        });
    })
}

/// The BREP whose history each of `scopes` binds, where the BREPs `a`, `b`
/// and `c` store the same states.
fn bound(scopes: &[DesignParameterScope], bindings: &[DesignBodyBinding]) -> Vec<Option<char>> {
    let (found, assumed) = bound_among(&['a', 'b', 'c'], scopes, bindings);
    assert_eq!(assumed, 0);
    found
}

/// The BREP of `sources` whose history each of `scopes` binds, and how many
/// of these histories a loss calls assumed.
fn bound_among(
    sources: &[char],
    scopes: &[DesignParameterScope],
    bindings: &[DesignBodyBinding],
) -> (Vec<Option<char>>, usize) {
    let histories = sources
        .iter()
        .map(|source| history(&source.to_string()))
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    let found = bind_scope_histories(
        scopes,
        bindings,
        &[],
        Default::default(),
        &histories,
        &[],
        &mut losses,
    );
    let assumed = F3dLossCode::DerivedBaseHistoryAssumed.kind();
    let assumed = losses.iter().filter(|loss| loss.code == assumed).count();
    let found = scopes
        .iter()
        .map(|scope| {
            let id = found.get(&scope.id)?;
            let at = histories.iter().position(|history| history.id == *id)?;
            Some(sources[at])
        })
        .collect();
    (found, assumed)
}

/// The entities of both result bodies follow both scopes in record order, so
/// no record range joins one of them to one scope.
#[test]
fn a_mirrored_component_reads_the_history_of_its_saved_result_body() {
    let bindings = [binding(89, "b"), binding(92, "a")];
    assert_eq!(
        bound(&[mirrored(70, 89), mirrored(80, 92)], &bindings),
        [Some('b'), Some('a')]
    );
    assert_eq!(
        bound(&[mirrored(70, 88), mirrored(80, 92)], &bindings),
        [None, Some('a')],
        "no body-map pair names the first result body"
    );
}

#[test]
fn a_source_pair_reads_the_history_of_its_result_body() {
    let pair = scope(70, |scope| {
        scope.derived_base_source = Some(DesignDerivedBaseSource {
            parameter_body: located(87),
            result_body: located(89),
            owner_record: located(50),
            source_body: located(60),
            result_repeat_offset: 0,
            snapshot: None,
        });
    });
    let bindings = [binding(89, "b"), binding(92, "a")];
    assert_eq!(bound(&[pair], &bindings), [Some('b')]);
}

#[test]
fn a_mirrored_component_with_several_bodies_reads_the_one_history_of_them_all() {
    let run = |results: &[u32]| {
        scope(70, |scope| {
            scope.derived_base_run = Some(DesignDerivedBaseRun {
                owner: located(50),
                results: results.iter().copied().map(located).collect(),
            });
        })
    };
    let bindings = [binding(89, "b"), binding(90, "b"), binding(92, "a")];
    assert_eq!(bound(&[run(&[89, 90])], &bindings), [Some('b')]);
    assert_eq!(bound(&[run(&[89, 92])], &bindings), [None]);
    assert_eq!(bound(&[run(&[89, 91])], &bindings), [None]);
}

#[test]
fn a_history_that_the_result_bodies_do_not_confirm_is_assumed() {
    let bindings = [binding(89, "b"), binding(92, "a")];
    let identified = |record, result, source: &str| {
        let mut scope = mirrored(record, result);
        scope.identity_history = Some(format!("{source}.smbh"));
        scope
    };
    for result in [88, 92] {
        assert_eq!(
            bound_among(&['a', 'b'], &[identified(70, result, "b")], &bindings),
            (vec![Some('b')], 0),
            "the persistent identities of the scope select the history"
        );
    }
    assert_eq!(
        bound_among(
            &['a', 'b'],
            &[mirrored(70, 88), mirrored(80, 92)],
            &bindings
        ),
        (vec![Some('b'), Some('a')], 1),
        "the one history that no other scope takes"
    );
    assert_eq!(
        bound_among(&['a'], &[mirrored(80, 89)], &bindings),
        (vec![Some('a')], 1),
        "the body map names another blob than that of the one history"
    );
    assert_eq!(
        bound_among(&['a'], &[mirrored(80, 88)], &bindings),
        (vec![Some('a')], 0),
        "the body map names no blob"
    );
    assert_eq!(
        bound_among(&['a'], &[mirrored(80, 92)], &bindings),
        (vec![Some('a')], 0)
    );
}
