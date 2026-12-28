// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the saved result bodies of a derived base
//! scope.

use crate::history::scope_histories::{bind_scope_histories, read_scope_histories};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::feature::derived_base::{
    DesignDerivedBaseOwner, DesignDerivedBaseRun,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn history(source: &str) -> AsmHistory {
    history_with(source, vec![1])
}

fn history_with(source: &str, faces: Vec<i64>) -> AsmHistory {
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
            Some(AsmHistoricalTopology {
                faces: faces.clone().into(),
                ..AsmHistoricalTopology::default()
            }),
            Vec::new(),
        )
    };
    let states = vec![state(3, Some(2)), state(2, None)];
    crate::test_support::history::history(id.clone(), 0, None, false, states)
}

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

fn scope(record: u32, edit: impl FnOnce(&mut DesignParameterScope)) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::native("Derived Base Feature"),
        record,
    )
    .unwrap();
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

fn bound(scopes: &[DesignParameterScope], bindings: &[DesignBodyBinding]) -> Vec<Option<char>> {
    let (found, assumed) = bound_among(&['a', 'b', 'c'], scopes, bindings);
    assert_eq!(assumed, 0);
    found
}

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
fn a_mirrored_component_with_several_bodies_reads_the_one_history_of_them_all() {
    let run = |results: &[u32]| {
        scope(70, |scope| {
            scope.derived_base_run = Some(DesignDerivedBaseRun {
                owner: located(50),
                results: results.iter().copied().map(located).collect(),
                owner_assumed: false,
            });
        })
    };
    let bindings = [binding(89, "b"), binding(90, "b"), binding(92, "a")];
    assert_eq!(bound(&[run(&[89, 90])], &bindings), [Some('b')]);
    assert_eq!(bound(&[run(&[89, 92])], &bindings), [None]);
    assert_eq!(bound(&[run(&[89, 91])], &bindings), [None]);
}

#[test]
fn assumed_result_bodies_select_a_history_only_where_nothing_else_does() {
    let run = |owner_assumed| {
        scope(70, |scope| {
            scope.derived_base_run = Some(DesignDerivedBaseRun {
                owner: located(50),
                results: vec![located(89)],
                owner_assumed,
            });
        })
    };
    let bindings = [binding(89, "b"), binding(92, "a")];
    let read = |faces: &[i64], scopes: &[DesignParameterScope]| {
        let sources = ['a', 'b'];
        let histories = sources.map(|source| history_with(&source.to_string(), faces.to_vec()));
        let mut losses = Vec::new();
        let read = read_scope_histories(
            scopes,
            &bindings,
            &[],
            Default::default(),
            &histories,
            &[],
            &mut losses,
        );
        let edge = F3dLossCode::HistoricalEdgeRecipeHistoryInferred.kind();
        assert!(losses.iter().all(|loss| loss.code != edge), "{losses:?}");
        let id = &scopes[0].id;
        let at = histories
            .iter()
            .position(|history| read.bound.get(id) == Some(&history.id));
        let named = losses.iter().any(|loss| loss.message.contains(id.as_str()));
        (at.map(|at| sources[at]), read.inferred.contains(id), named)
    };
    assert_eq!(read(&[1], &[run(false)]), (Some('b'), false, false));
    assert_eq!(read(&[1], &[run(true)]), (Some('b'), true, false));
    assert_eq!(
        read(&[], &[run(true)]),
        (None, false, false),
        "the state holds no result body"
    );
    let taken = [run(true), mirrored(80, 89)];
    assert_eq!(
        read(&[1], &taken),
        (Some('a'), true, true),
        "the one history that no other scope takes is not the one of the body map"
    );
    for assumed in [false, true] {
        assert_eq!(
            bound_among(&['a'], &[run(assumed)], &bindings),
            (vec![Some('a')], 1),
            "the body map names another blob"
        );
        assert_eq!(
            bound_among(&['b'], &[run(assumed)], &bindings),
            (vec![Some('b')], 0)
        );
    }
}

#[test]
fn assumed_result_bodies_take_no_history_from_the_reading_without_them() {
    let bindings = [binding(89, "b"), binding(90, "b"), binding(92, "a")];
    let others = [vec![], vec![88], vec![89], vec![92], vec![89, 92]];
    let own = F3dLossCode::DerivedBaseHistoryAssumed.kind();
    let mut gained = 0;
    for sources in [&['a'][..], &['b'], &['a', 'b'], &['a', 'b', 'c']] {
        let histories = sources
            .iter()
            .map(|source| history(&source.to_string()))
            .collect::<Vec<_>>();
        for others in &others {
            for results in [&[88][..], &[89], &[92], &[89, 90], &[89, 92]] {
                for identified in [None, Some("a"), Some("b")] {
                    let read = |assumed: bool| {
                        let first = scope(70, |scope| {
                            scope.identity_history =
                                identified.map(|source| format!("{source}.smbh"));
                            scope.derived_base_run = assumed.then(|| DesignDerivedBaseRun {
                                owner: located(50),
                                results: results.iter().copied().map(located).collect(),
                                owner_assumed: true,
                            });
                        });
                        let scopes = std::iter::once(first)
                            .chain((80..).zip(others).map(|(at, body)| mirrored(at, *body)))
                            .collect::<Vec<_>>();
                        let mut losses = Vec::new();
                        let read = read_scope_histories(
                            &scopes,
                            &bindings,
                            &[],
                            Default::default(),
                            &histories,
                            &[],
                            &mut losses,
                        );
                        (scopes[0].id.clone(), read, losses)
                    };
                    let (id, without, before) = read(false);
                    let (_, with, after) = read(true);
                    for (scope, history) in &without.bound {
                        assert_eq!(with.bound.get(scope), Some(history));
                    }
                    gained += with.bound.len() - without.bound.len();
                    assert!(with
                        .inferred
                        .iter()
                        .all(|scope| *scope == id || without.inferred.contains(scope)));
                    assert!(before.iter().all(|loss| after.contains(loss)));
                    assert!(after.iter().all(|loss| before.contains(loss)
                        || loss.code == own && loss.message.contains(id.as_str())));
                }
            }
        }
    }
    assert!(gained > 0);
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
