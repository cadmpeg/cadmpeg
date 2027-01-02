// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one component Mirror of two components.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::layout::{
    derived_base_mirror_companion as presentation, derived_base_mirror_scope as mirror_scope,
    derived_base_source_pair_prefix as source_pair,
};
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::zip_fixture::with_member;
use crate::F3dCodec;

const MIRROR: usize = 11;

fn bodies(bytes: &[u8]) -> (usize, Vec<(usize, usize)>, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = result.ir();
    let members = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("a timeline");
    let limits = DecodePolicy::default().limits;
    let mut states = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| {
            let Evaluated::State(Position::After(member)) = &evaluation.of else {
                return None;
            };
            let at = members.iter().position(|found| found == member)?;
            let state = ir
                .resolved_evaluation_state(&evaluation.id, &limits)
                .expect("the state resolves");
            Some((at, state.records().bodies.len()))
        })
        .collect::<Vec<_>>();
    states.extend(ir.design.scopes[0].current.iter().filter_map(|state| {
        let Position::After(member) = &state.at else {
            return None;
        };
        let at = members.iter().position(|found| found == member)?;
        Some((at, state.bodies.len()))
    }));
    states.sort_unstable();
    let unread = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "history.state-unread")
        .map(|loss| loss.message.clone())
        .collect();
    (ir.geometry.bodies.len(), states, unread)
}

#[test]
fn the_bodies_of_two_mirrored_components_stand_from_their_mirror_item_on() {
    let (current, states, unread) = bodies(include_bytes!(
        "../../../../corpus/f3d/mirror_two_components.f3d"
    ));
    assert_eq!(current, 6);
    assert!(unread.is_empty(), "{unread:#?}");
    assert!(states.contains(&(MIRROR - 1, 4)), "{states:?}");
    assert!(states.contains(&(MIRROR, 6)), "{states:?}");
    for (at, count) in &states {
        assert!(
            if *at < MIRROR {
                *count <= 4
            } else {
                *count == 6
            },
            "{states:?}"
        );
    }
}

#[test]
fn a_mirror_of_two_components_is_one_feature() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/mirror_two_components.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let design = &result.ir().design;
    let [Container::Ordered { members, .. }] = design.containers.as_slice() else {
        panic!("one timeline")
    };
    assert_eq!(members.len(), MIRROR + 1);
    let mirrors = design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some((feature, mirror)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(feature, mirror)] = mirrors.as_slice() else {
        panic!("one component mirror")
    };
    assert_eq!(members[MIRROR], Member::Feature(feature.id.clone()));
    assert_eq!(mirror.results.len(), 2);
    assert!(mirror.plane.resolved.is_some());
    assert_eq!(
        feature.component.as_ref(),
        Some(&design.scopes[0].definition)
    );
}

#[test]
fn a_rolled_back_mirror_of_two_components_makes_no_body() {
    let (current, states, unread) = bodies(include_bytes!(
        "../../../../corpus/f3d/mirror_two_components_rolled.f3d"
    ));
    assert_eq!(current, 4);
    assert!(unread.is_empty(), "{unread:#?}");
    assert!(
        states.iter().all(|(at, count)| *at < MIRROR && *count <= 4),
        "{states:?}"
    );
}

fn member_evaluations(archive: &[u8], entities: u64) -> Option<[usize; 2]> {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = entities;
    let result = F3dCodec.decode(&mut Cursor::new(archive), &options).ok()?;
    Some(["f3d:a.f3d@", "f3d:b.f3d@"].map(|prefix| {
        result
            .ir()
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.id.as_str().starts_with(prefix))
            .count()
    }))
}

#[test]
fn the_states_of_mirrored_components_cost_no_other_state_at_a_larger_limit() {
    let document = include_bytes!("../../../../corpus/f3d/mirror_two_components.f3d");
    let (_, states, _) = bodies(document);
    // The state before the mirror comes from the states of the mirrored
    // components.
    assert!(states.contains(&(MIRROR - 1, 4)), "{states:?}");
    let alone = F3dCodec
        .decode(&mut Cursor::new(document), &DecodeOptions::default())
        .expect("decode the corpus file")
        .ir()
        .design
        .evaluations
        .len();
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("a.f3d", XREF_ROLE), ("b.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("a.f3d", document),
            ("b.f3d", document),
        ],
    );
    let mut above = DecodePolicy::default().limits.max_entities;
    let mut counts = member_evaluations(&archive, above).expect("the default limits suffice");
    assert_eq!(counts, [alone, alone]);
    let mut below = 0;
    while above - below > above / 512 {
        let entities = below + (above - below) / 2;
        match member_evaluations(&archive, entities) {
            Some(found) if found.contains(&alone) => (above, counts) = (entities, found),
            _ => below = entities,
        }
    }
    assert!(
        counts.iter().all(|count| count + 1 >= alone),
        "{counts:?} of {alone} states in a decode that admits {above} entities"
    );
}

/// The first of the two scopes of the Mirror. Its result is body 889.
const FIRST: Scope = Scope {
    record: 779,
    start: 98_019,
    presentation: 98_683,
};
/// The second scope. Its result is body 902.
const SECOND: Scope = Scope {
    record: 840,
    start: 104_699,
    presentation: 105_363,
};

struct Scope {
    record: u32,
    start: usize,
    presentation: usize,
}

fn local(record: u64) -> Vec<u8> {
    [&[1][..], &record.to_le_bytes(), &[0, 0]].concat()
}

/// The timeline item of the Mirror, which both scopes name as their owner.
const OWNER: u64 = 704;
const FIRST_RESULT_BODY: u64 = 889;
/// The only body of its component, which the Mirror copies.
const SOURCE_BODY: u64 = 621;
/// A parameter body, for which the Design body map has no row.
const PARAMETER_BODY: u64 = 880;

/// The first scope of the edited Mirror.
enum First<'a> {
    /// It names no component of its own, and its result is a body of a
    /// component that is stored before that of the scope. The scopes of
    /// `ownerless` do not repeat their owner.
    Mirror { ownerless: &'a [&'a Scope] },
    /// It is in the source-pair form too, with this result body, and the
    /// second scope names this source body. No scope repeats its owner.
    SourcePair { result: u64, second_source: u64 },
    /// It is in the source-pair form too and names another owner. It stores no
    /// current history state, and its preceding one has the number of the
    /// current one of the second scope.
    OfAnotherOwner,
}

/// The Mirror with its second scope in the source-pair form, whose result body
/// only a history holds.
fn with_a_source_pair(first: &First<'_>) -> DecodeResult {
    const NO_COMPONENT: u64 = 703;
    const FIRST_COLLECTION: u64 = 747;
    const EARLIER_BODY: u64 = 699;
    const PAIRED_COLLECTION_REFERENCE: usize = 19;
    const RESULT_BODY: u64 = 902;
    const RESULT_NODE: u64 = 907;
    const RESULT_NODE_HIDDEN: usize = 116_551;
    const RESULT_CONTAINER_LIST: usize = 100_175;
    const EXTRUDE_BODY_RUNS: usize = 84_198;
    const EXTRUDE_NODE: u64 = 703;
    const HISTORY_STATE: usize = 508;
    const PREVIOUS_HISTORY_STATE: usize = 587;
    const SECOND_STATE: u32 = 3;

    let archive = with_member(
        include_bytes!("../../../../corpus/f3d/mirror_two_components.f3d"),
        "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat",
        |payload| {
            let mut payload = payload.to_vec();
            let mut replace = |at: usize, stored: &[u8], bytes: &[u8]| {
                let field = &mut payload[at..at + stored.len()];
                assert_eq!(field, stored, "byte {at}");
                field.copy_from_slice(bytes);
            };
            let ownerless = match *first {
                First::Mirror { ownerless } => ownerless,
                First::SourcePair { .. } | First::OfAnotherOwner => &[&FIRST, &SECOND],
            };
            for scope in ownerless {
                replace(
                    scope.presentation + presentation::OWNER_REFERENCE,
                    &local(OWNER),
                    &local(NO_COMPONENT),
                );
            }
            let mut second_source = SOURCE_BODY;
            let mut pairs = Vec::new();
            match *first {
                First::Mirror { .. } => {
                    replace(
                        FIRST.start + mirror_scope::PAIRED_HEADER + PAIRED_COLLECTION_REFERENCE,
                        &local(FIRST_COLLECTION),
                        &local(NO_COMPONENT),
                    );
                    replace(
                        FIRST.start + mirror_scope::RESULT_BODY_REFERENCE,
                        &local(FIRST_RESULT_BODY),
                        &local(EARLIER_BODY),
                    );
                }
                First::SourcePair {
                    result,
                    second_source: source,
                } => {
                    replace(
                        FIRST.start + mirror_scope::RESULT_BODY_REFERENCE,
                        &local(FIRST_RESULT_BODY),
                        &local(result),
                    );
                    second_source = source;
                    pairs.push((&FIRST, SOURCE_BODY, result));
                }
                First::OfAnotherOwner => {
                    replace(
                        FIRST.start + source_pair::OWNER_RECORD - 1,
                        &local(OWNER),
                        &local(NO_COMPONENT),
                    );
                    for (at, stored, state) in [
                        (HISTORY_STATE, SECOND_STATE, u32::MAX),
                        (PREVIOUS_HISTORY_STATE, 2, SECOND_STATE),
                    ] {
                        replace(
                            FIRST.start + at,
                            &stored.to_le_bytes(),
                            &state.to_le_bytes(),
                        );
                    }
                    pairs.push((&FIRST, SOURCE_BODY, FIRST_RESULT_BODY));
                }
            }
            pairs.push((&SECOND, second_source, RESULT_BODY));
            let one = 1_u32.to_le_bytes();
            let none = 0_u32.to_le_bytes();
            let one_body = |body| [&one[..], &local(body)].concat();
            replace(
                RESULT_CONTAINER_LIST,
                &one_body(RESULT_BODY),
                &one_body(PARAMETER_BODY),
            );
            replace(RESULT_NODE_HIDDEN, &[0], &[1]);
            // The created and the consumed bodies of a later Extrude.
            replace(
                EXTRUDE_BODY_RUNS,
                &[one_body(EXTRUDE_NODE), none.to_vec()].concat(),
                &[none.to_vec(), one_body(RESULT_NODE)].concat(),
            );
            for (scope, source, result) in pairs {
                let pair = scope.start + source_pair::SOURCE_PAIR_COUNT;
                let bytes = [
                    &one[..],
                    &local(source),
                    &local(result),
                    &[source_pair::TERMINATOR_VALUE],
                ]
                .concat();
                payload[pair..pair + bytes.len()].copy_from_slice(&bytes);
            }
            payload
        },
    );
    F3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .expect("decode the edited file")
}

fn snapshot_slot(ir: &CadIr) -> Option<i64> {
    let native = f3d_native(ir);
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == SECOND.record)
        .expect("the source-pair scope");
    let source = scope.derived_base_source.as_ref();
    let snapshot = source.expect("a source pair").snapshot.as_ref();
    snapshot.map(|snapshot| snapshot.body_slot)
}

/// The one derived base feature of the design, which stands at `scope`.
fn derived_base<'a>(ir: &'a CadIr, scope: &Scope) -> &'a Feature {
    let derived = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.id.as_str().contains("Derived%20Base%20Feature"))
        .collect::<Vec<_>>();
    let [feature] = derived[..] else {
        panic!("one derived base feature: {derived:#?}");
    };
    let record = format!(":{}", scope.record);
    assert!(feature.id.as_str().ends_with(&record), "{}", feature.id);
    feature
}

/// How often the decode reports that the scope has no feature.
fn unprojected(result: &DecodeResult, scope: &Scope) -> usize {
    let native = f3d_native(result.ir());
    let mut scopes = native.design_parameter_scopes.iter();
    let found = scopes.find(|found| found.record_index == scope.record);
    let id = found.expect("the scope").id.as_str();
    let losses = result.report().losses.iter();
    losses
        .filter(|loss| loss.code == F3dLossCode::FeatureScopeUnprojected.kind())
        .flat_map(|loss| loss.message.split([' ', ',']))
        .filter(|word| word.trim_end_matches('.') == id)
        .count()
}

#[test]
fn the_body_that_a_scope_names_gives_its_component_beside_a_source_pair_scope_off_the_timeline() {
    let result = with_a_source_pair(&First::Mirror {
        ownerless: &[&SECOND],
    });
    let ir = result.ir();
    assert_eq!(snapshot_slot(ir), None);

    let feature = derived_base(ir, &FIRST);
    assert_eq!(feature.unstated, None);
    assert_eq!(
        [&FIRST, &SECOND].map(|scope| unprojected(&result, scope)),
        [0, 1]
    );
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        ..
    } = &feature.definition.operation
    else {
        panic!("a stored operation with bodies: {feature:#?}");
    };
    let [body] = &bodies[..] else {
        panic!("the one body that the record names: {bodies:?}");
    };
    let owner = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.bodies.contains(body))
        .expect("the component of the body");
    assert_eq!(feature.component.as_ref(), Some(&owner.id));
}

#[test]
fn a_source_pair_scope_on_the_timeline_keeps_the_snapshot_of_its_body() {
    let result = with_a_source_pair(&First::Mirror {
        ownerless: &[&FIRST, &SECOND],
    });
    let ir = result.ir();
    derived_base(ir, &SECOND);
    assert_eq!(snapshot_slot(ir), Some(1));
    // The first scope names the owner in its body run.
    assert_eq!(
        [&FIRST, &SECOND].map(|scope| unprojected(&result, scope)),
        [1, 0]
    );
}

/// The two scopes of the Mirror are source pairs, and the edit takes the result
/// body of the second one out of the current model.
#[test]
fn the_source_pair_scope_of_a_history_only_body_stands_at_the_owner_of_two() {
    let bodies_of = |ir: &CadIr| {
        ir.model
            .product_definitions
            .iter()
            .map(|definition| (definition.id.clone(), definition.bodies.len()))
            .collect::<BTreeMap<_, _>>()
    };
    let unedited = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/mirror_two_components.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let result = with_a_source_pair(&First::SourcePair {
        result: FIRST_RESULT_BODY,
        second_source: SOURCE_BODY,
    });
    let ir = result.ir();
    assert_eq!(snapshot_slot(ir), Some(1));

    let feature = derived_base(ir, &SECOND);
    let items = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("a timeline");
    assert_eq!(items[MIRROR], Member::Feature(feature.id.clone()));

    let current = bodies_of(ir);
    let emptied = bodies_of(unedited.ir())
        .into_iter()
        .filter(|(component, count)| current[component] < *count)
        .map(|(component, _)| component)
        .collect::<Vec<_>>();
    assert_eq!(
        emptied,
        feature.component.clone().into_iter().collect::<Vec<_>>()
    );

    assert_eq!(feature.unstated, None);
    assert_eq!(
        [&FIRST, &SECOND].map(|scope| unprojected(&result, scope)),
        [1, 0]
    );
}

/// The second scope names a source body without a row in the Design body map,
/// so its body is not read from the history.
#[test]
fn a_source_pair_scope_keeps_its_position_where_its_body_is_not_captured() {
    let result = with_a_source_pair(&First::SourcePair {
        result: FIRST_RESULT_BODY,
        second_source: PARAMETER_BODY,
    });
    assert_eq!(snapshot_slot(result.ir()), None);
    derived_base(result.ir(), &SECOND);
}

/// The first scope names a result body without a row in the Design body map.
#[test]
fn the_group_beside_a_body_without_a_row_reports_the_assumption() {
    let result = with_a_source_pair(&First::SourcePair {
        result: PARAMETER_BODY,
        second_source: SOURCE_BODY,
    });
    let feature = derived_base(result.ir(), &SECOND);
    let assumed = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDerivedBaseGroupAssumed.kind())
        .collect::<Vec<_>>();
    let [loss] = assumed[..] else {
        panic!("one assumption: {assumed:#?}");
    };
    assert!(loss.is_about(&feature.id), "{loss:#?}");
}

#[test]
fn a_scope_of_another_owner_does_not_take_the_feature_of_a_source_pair_scope() {
    let result = with_a_source_pair(&First::OfAnotherOwner);
    let native = f3d_native(result.ir());
    let states = |scope: &Scope| {
        native
            .design_parameter_scopes
            .iter()
            .find(|found| found.record_index == scope.record)
            .map(|found| (found.previous_history_state_id(), found.history_state_id()))
    };
    assert_eq!(states(&FIRST), Some((Some(3), None)));
    assert_eq!(states(&SECOND), Some((Some(2), Some(3))));
    derived_base(result.ir(), &SECOND);
}
