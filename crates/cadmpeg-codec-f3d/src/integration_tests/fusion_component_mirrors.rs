// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one component Mirror of two components.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDemand, DecodePolicy, Product};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::MirrorComponents;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::layout::{
    derived_base_mirror_companion as presentation, derived_base_mirror_scope as mirror_scope,
    derived_base_source_pair_prefix as source_pair, derived_base_zero_body_owner as bodiless,
    derived_base_zero_body_prefix as zero_body,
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

/// The mirror has one derived base scope, whose tail stores the state after the
/// item.
#[test]
fn the_body_of_one_mirrored_component_stands_from_its_mirror_item_on() {
    let archive = include_bytes!("../../../../corpus/f3d/mirror_component_origin_plane.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .expect("decode the corpus file");
    let design = &result.ir().design;
    let members = design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("a timeline");
    let mirror = design
        .features
        .iter()
        .find(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::MirrorComponents(_)
            )
        })
        .map(|feature| Member::Feature(feature.id.clone()))
        .expect("a component mirror");
    let at = members
        .iter()
        .position(|member| *member == mirror)
        .expect("the mirror is in the timeline");
    let (current, states, unread) = bodies(archive);
    assert!(unread.is_empty(), "{unread:#?}");
    assert!(states.contains(&(at - 1, current - 1)), "{states:?}");
    assert!(states.contains(&(at, current)), "{states:?}");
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
    /// It is in the form without a result body, which names its owner once. It
    /// changes no history state.
    WithoutBody,
}

/// The Mirror with its second scope in the source-pair form, whose result body
/// only a history holds.
fn source_pair_archive(first: &First<'_>) -> Vec<u8> {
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
    const SOURCE_COPY: u64 = 872;

    with_member(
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
                First::SourcePair { .. } | First::OfAnotherOwner | First::WithoutBody => {
                    &[&FIRST, &SECOND]
                }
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
                First::WithoutBody => {
                    replace(
                        FIRST.start + zero_body::ZERO_BODY_MARKER - 1,
                        &[&[1, 2, 0, 0, 0][..], &local(SOURCE_COPY)].concat(),
                        &[&[0, zero_body::ZERO_BODY_MARKER_VALUE][..], &[0; 14]].concat(),
                    );
                    replace(FIRST.start + bodiless::MARKER, &[0; 11], &local(OWNER));
                    replace(
                        FIRST.start + HISTORY_STATE,
                        &SECOND_STATE.to_le_bytes(),
                        &2_u32.to_le_bytes(),
                    );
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
    )
}

fn with_a_source_pair(first: &First<'_>) -> DecodeResult {
    let archive = source_pair_archive(first);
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

/// The one component mirror of the design. It has the timeline position of its
/// item, and no derived base scope of the item is a feature.
fn mirror_at_its_item(ir: &CadIr) -> &MirrorComponents {
    let features = &ir.design.features;
    assert!(
        !features
            .iter()
            .any(|feature| feature.id.as_str().contains("Derived%20Base%20Feature")),
        "{features:#?}"
    );
    let mirrors = features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some((feature, mirror.as_ref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(feature, mirror)] = mirrors[..] else {
        panic!("one component mirror: {mirrors:#?}");
    };
    let id = feature.id.as_str();
    assert!(
        id.contains("timeline-item#") && id.ends_with(&format!(":{OWNER}")),
        "{id}"
    );
    let members = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("a timeline");
    assert_eq!(members[MIRROR], Member::Feature(feature.id.clone()));
    mirror
}

/// The records of the scopes of each loss about result bodies that no feature
/// states.
fn unstated(result: &DecodeResult) -> Vec<Vec<u32>> {
    let native = f3d_native(result.ir());
    let record = |id: &str| {
        native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.id.as_str() == id)
            .map(|scope| scope.record_index)
            .expect("the loss names a scope")
    };
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDerivedBaseResultUnstated.kind())
        .map(|loss| {
            let mut records = loss.subjects().map(record).collect::<Vec<_>>();
            records.sort_unstable();
            records
        })
        .collect()
}

/// The edit names a body of another component as the result of the first scope,
/// and takes the result body of the second scope out of the current model. No
/// result of the mirror holds these bodies.
#[test]
fn a_mirror_that_holds_neither_result_body_reports_both_scopes() {
    for (ownerless, snapshot) in [(&[&SECOND][..], None), (&[&FIRST, &SECOND], Some(1))] {
        let result = with_a_source_pair(&First::Mirror { ownerless });
        mirror_at_its_item(result.ir());
        assert_eq!(snapshot_slot(result.ir()), snapshot);
        assert_eq!(unstated(&result), [[FIRST.record, SECOND.record]]);
    }
}

/// The two scopes of the Mirror are source pairs, and the edit takes the result
/// body of the second one out of the current model.
#[test]
fn a_mirror_reports_the_scope_whose_result_body_only_a_history_holds() {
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
    mirror_at_its_item(unedited.ir());
    assert!(unstated(&unedited).is_empty());

    let result = with_a_source_pair(&First::SourcePair {
        result: FIRST_RESULT_BODY,
        second_source: SOURCE_BODY,
    });
    let ir = result.ir();
    assert_eq!(snapshot_slot(ir), Some(1));
    let mirror = mirror_at_its_item(ir);
    assert_eq!(unstated(&result), [[SECOND.record]]);

    let current = bodies_of(ir);
    let emptied = bodies_of(unedited.ir())
        .into_iter()
        .filter(|(component, count)| current[component] < *count)
        .map(|(component, _)| component)
        .collect::<Vec<_>>();
    let second = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == mirror.results[1].occurrence)
        .expect("the copy of the second component");
    assert_eq!(emptied, std::slice::from_ref(&second.prototype));
}

/// The second scope names a source body without a row in the Design body map,
/// so its body is not read from the history.
#[test]
fn a_mirror_reports_a_scope_whose_body_is_not_captured() {
    let result = with_a_source_pair(&First::SourcePair {
        result: FIRST_RESULT_BODY,
        second_source: PARAMETER_BODY,
    });
    assert_eq!(snapshot_slot(result.ir()), None);
    mirror_at_its_item(result.ir());
    assert_eq!(unstated(&result), [[SECOND.record]]);
}

/// The first scope names a result body without a row in the Design body map. The
/// type of the owner states that each scope belongs to the mirror, so no
/// assumption about a group applies.
#[test]
fn a_mirror_reports_a_scope_whose_body_has_no_row_and_assumes_no_group() {
    let result = with_a_source_pair(&First::SourcePair {
        result: PARAMETER_BODY,
        second_source: SOURCE_BODY,
    });
    mirror_at_its_item(result.ir());
    assert_eq!(unstated(&result), [[FIRST.record, SECOND.record]]);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureDerivedBaseGroupAssumed.kind()));
}

#[test]
fn a_mirror_reports_its_own_scope_beside_a_scope_of_another_owner() {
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
    mirror_at_its_item(result.ir());
    assert_eq!(unstated(&result), [[SECOND.record]]);
}

#[test]
fn a_mirror_reports_no_scope_whose_frame_has_no_result_body() {
    let result = with_a_source_pair(&First::WithoutBody);
    let scope = f3d_native(result.ir())
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == FIRST.record)
        .expect("the scope without a body")
        .clone();
    assert!(scope.derived_base_without_bodies);
    let owner = scope
        .derived_base_bodiless_owner
        .expect("the frame names its owner");
    assert_eq!(u64::from(owner.value), OWNER);
    assert_eq!(
        usize::try_from(owner.offset),
        Ok(FIRST.start + bodiless::RECORD_INDEX)
    );
    mirror_at_its_item(result.ir());
    assert_eq!(unstated(&result), [[SECOND.record]]);
}

/// The suppressed or rolled-back mirror stores no result body.
#[test]
fn a_rolled_back_mirror_reports_no_scope() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/mirror_two_components_rolled.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    assert!(unstated(&result).is_empty());
}

/// An archive with the edited Mirror in two member documents and the unedited
/// one in a third.
fn archive_of_mirrors() -> Vec<u8> {
    let part = source_pair_archive(&First::SourcePair {
        result: FIRST_RESULT_BODY,
        second_source: SOURCE_BODY,
    });
    let whole = include_bytes!("../../../../corpus/f3d/mirror_two_components.f3d");
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[
            ("a.f3d", XREF_ROLE),
            ("b.f3d", XREF_ROLE),
            ("whole.f3d", XREF_ROLE),
        ],
    );
    f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("a.f3d", &part),
            ("b.f3d", &part),
            ("whole.f3d", whole),
        ],
    )
}

/// Each of two member documents has the same scopes, and the loss names each
/// scope once.
#[test]
fn an_archive_reports_the_scopes_of_each_member_once() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(archive_of_mirrors()),
            &DecodeOptions::default(),
        )
        .expect("decode the archive");
    assert_eq!(unstated(&result), [[SECOND.record], [SECOND.record]]);
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureDerivedBaseResultUnstated.kind())
        .flat_map(LossNote::subjects)
        .collect::<Vec<_>>();
    assert!(
        losses[0].contains("a.f3d@") && losses[1].contains("b.f3d@"),
        "{losses:?}"
    );
}

#[test]
fn a_decode_without_modeling_history_reports_no_scope() {
    let document = source_pair_archive(&First::Mirror {
        ownerless: &[&FIRST, &SECOND],
    });
    let options = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::ModelingHistory),
        ..DecodeOptions::default()
    };
    for file in [document, archive_of_mirrors()] {
        let result = F3dCodec
            .decode(&mut Cursor::new(file), &options)
            .expect("decode the edited file");
        assert!(unstated(&result).is_empty());
    }
}
