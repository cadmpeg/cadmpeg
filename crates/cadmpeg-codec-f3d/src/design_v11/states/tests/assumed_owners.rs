// SPDX-License-Identifier: Apache-2.0
//! The reading of scopes that a derive item is only assumed to own takes nothing
//! from the reading without them.

use std::collections::{BTreeMap, BTreeSet};

use super::owned_states::{document, run_of, STREAM};
use super::*;
use cadmpeg_ir::design::ops::dressup::{Thread, ThreadSpec};
use cadmpeg_ir::design::selection::{PickTarget, Picked, Witness};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Vector3;

/// The items beside the derive: the name, and the state and the preceding state
/// of the scope tail, where one is read.
const ITEMS: [(&str, Option<[Option<i64>; 2]>); 8] = [
    ("a2", Some([Some(2), Some(1)])),
    ("a3", Some([Some(3), Some(2)])),
    ("a4", Some([Some(4), Some(3)])),
    ("b", None),
    ("unplace", Some([None, None])),
    ("place1", Some([None, None])),
    ("derive", Some([None, None])),
    ("thread", Some([None, None])),
];

/// The preceding state and the state of the assumed scopes.
const SCOPES: [&[(i64, i64)]; 6] = [
    &[(1, 2)],
    &[(2, 3)],
    &[(3, 4)],
    &[(2, 4)],
    &[(3, 3)],
    &[(1, 2), (2, 3)],
];

/// The losses that can name an assumption in a state that the derive gains: the owner
/// of its bodies, and the occurrence poses.
const OF_STATE: [F3dLossCode; 2] = [
    F3dLossCode::HistoryStateOwnerAssumed,
    F3dLossCode::HistoryStatePosesAssumed,
];

struct Stated {
    states: BTreeMap<String, (EvaluationStatus, Option<BTreeMap<String, String>>)>,
    features: BTreeMap<String, String>,
    current: String,
    losses: BTreeSet<(String, String)>,
}

fn thread_with_a_native_pick() -> FeatureOperation {
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 1.0e3),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let pick = Picked {
        witness: Some(Witness {
            surface: Some(InlineSurface::Plane(plane)),
            ..Default::default()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    };
    FeatureOperation::Thread(Box::new(Thread::new(
        crate::design_v11::selections::selection(vec![pick]).unwrap(),
        cadmpeg_core::serde_erase::json::from_value::<ThreadSpec>(cadmpeg_core::json!({})).unwrap(),
    )))
}

fn states(ir: &CadIr) -> BTreeMap<String, (EvaluationStatus, Option<BTreeMap<String, String>>)> {
    let limits = cadmpeg_core::decode::ResourceLimits::default();
    let mut chains = ir.state_chains();
    ir.design
        .evaluations
        .iter()
        .enumerate()
        .map(|(index, evaluation)| {
            let content = evaluation.content.as_ref().map(|_| {
                let chain = chains.chain(index, &limits).expect("the chain resolves");
                let mut records = BTreeMap::new();
                if chain.root.is_some() {
                    let geometry = &ir.geometry;
                    records.extend(record_texts(&geometry.bodies, &geometry.faces));
                }
                for delta in chain.deltas() {
                    for removed in &delta.removed {
                        match removed {
                            RecordRef::Body(id) => records.remove(id.as_str()),
                            RecordRef::Face(id) => records.remove(id.as_str()),
                            _ => None,
                        };
                    }
                    records.extend(record_texts(&delta.records.bodies, &delta.records.faces));
                }
                records
            });
            (
                format!("{:?}", evaluation.of),
                (evaluation.status.clone(), content),
            )
        })
        .collect()
}

fn record_texts<'a>(
    bodies: &'a [Body],
    faces: &'a [cadmpeg_ir::topology::Face],
) -> impl Iterator<Item = (String, String)> + 'a {
    let bodies = bodies
        .iter()
        .map(|body| (body.id.as_str().to_owned(), format!("{body:?}")));
    let faces = faces
        .iter()
        .map(|face| (face.id.as_str().to_owned(), format!("{face:?}")));
    bodies.chain(faces)
}

/// The document of `names` with the derive `source` and the scopes that it is
/// assumed to own. Without a scope, the document is the one that a decoder without
/// the assumed reading gives.
fn stated(
    items: &[(&str, Option<[Option<i64>; 2]>)],
    scopes: &[(i64, i64)],
    smbh: &[u8],
    geometry: &Topology,
) -> Stated {
    let names = items.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let mut design = design(&names, names[names.len() - 1], geometry.bodies.clone());
    design.ir.geometry = geometry.clone();
    let mut tails = Tails::new();
    let mut owner = 0;
    for (record, (name, tail)) in (10_u32..).zip(items) {
        let id = feature_id(name);
        let item = (STREAM.to_owned(), u64::from(record));
        design.scope.items.insert(id.clone(), item);
        if let Some([state, previous]) = *tail {
            let tail = Tail {
                state,
                previous,
                flags: None,
                history: None,
                linked: &[],
            };
            tails.insert((STREAM, u64::from(record)), tail);
        }
        let feature = design
            .ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == id)
            .expect("the feature");
        if *name == "thread" {
            feature.definition.operation = thread_with_a_native_pick();
        }
        if *name != "source" {
            continue;
        }
        owner = record;
        let FeatureOperation::Stored {
            bodies,
            native_options,
            ..
        } = &mut feature.definition.operation
        else {
            panic!("a link");
        };
        if !scopes.is_empty() {
            *bodies = Some(Vec::new());
            native_options.insert(
                crate::design_v11::stored::consumed::suffix_option(),
                crate::design_v11::stored::consumed::suffix_list([8]).expect("one body"),
            );
        }
    }
    let records = document(
        (72..)
            .zip(scopes)
            .map(|(record, states)| run_of(record, *states, owner))
            .collect(),
        &(10..).take(items.len()).collect::<Vec<_>>(),
    );
    let (losses, _) =
        super::starts::project_records(&mut design, &tails, smbh, &[], (records, "BREP.body.smbh"));
    let losses = losses
        .iter()
        .flat_map(|loss| {
            let code = loss.code.local_code().to_owned();
            let named = names
                .iter()
                .filter(|name| {
                    let id = feature_id(name);
                    loss.message
                        .split(|c: char| c.is_whitespace() || ",;".contains(c))
                        .any(|word| word.trim_end_matches([':', '.']) == id.as_str())
                })
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>();
            let named = if named.is_empty() {
                vec![String::new()]
            } else {
                named
            };
            named.into_iter().map(move |name| (code.clone(), name))
        })
        .collect();
    Stated {
        states: states(&design.ir),
        features: design
            .ir
            .design
            .features
            .iter()
            .filter(|feature| feature.id != feature_id("source"))
            .map(|feature| (feature.id.to_string(), format!("{feature:?}")))
            .collect(),
        current: format!("{:?}", design.ir.design.scopes),
        losses,
    }
}

/// Each timeline of the derive and `count` of [`ITEMS`] whose stored states rise.
fn timelines(count: usize) -> Vec<Vec<(&'static str, Option<[Option<i64>; 2]>)>> {
    let mut found = vec![Vec::new()];
    for _ in 0..count {
        found = found
            .into_iter()
            .flat_map(|items: Vec<(&'static str, Option<[Option<i64>; 2]>)>| {
                ITEMS
                    .into_iter()
                    .filter(|item| {
                        let state = item.1.and_then(|[state, _]| state);
                        items.iter().all(|earlier| {
                            earlier.0 != item.0
                                && (state.is_none()
                                    || earlier.1.and_then(|[state, _]| state) < state)
                        })
                    })
                    .map(|item| [items.as_slice(), &[item]].concat())
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    found
        .into_iter()
        .flat_map(|items| {
            let tails = [None, Some([None, None])];
            (0..=items.len()).flat_map(move |at| {
                let items = items.clone();
                tails.map(move |tail| {
                    let mut items = items.clone();
                    items.insert(at, ("source", tail));
                    items
                })
            })
        })
        .collect()
}

#[test]
fn the_assumed_scopes_take_nothing_from_the_reading_without_them() {
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 3,
        bodies: 3,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "three bodies");
    let geometry = &decoded.ir().geometry;
    let of_state = OF_STATE.map(|code| code.kind().local_code().to_owned());
    let results = F3dLossCode::FeatureBaseFeatureStateBodyAssumed.kind();
    let results = (results.local_code().to_owned(), "source".to_owned());
    let mut gained = 0;
    let mut wrong = BTreeMap::new();
    for items in (0..=2).flat_map(timelines) {
        let names = items.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        let without = stated(&items, &[], &smbh, geometry);
        for scopes in SCOPES {
            let with = stated(&items, scopes, &smbh, geometry);
            let gains = with.states.len() > without.states.len();
            gained += usize::from(gains);
            let mut fail = |what: String| {
                wrong
                    .entry(what)
                    .or_insert_with(|| format!("{names:?} {scopes:?}"));
            };
            for (of, state) in &without.states {
                if with.states.get(of) != Some(state) {
                    let text = format!("{state:?} -> {:?}", with.states.get(of));
                    let text = text.chars().take(400).collect::<String>();
                    fail(format!("the state {of} changes: {text}"));
                }
            }
            for (feature, text) in &without.features {
                if with.features[feature] != *text {
                    fail(format!("the feature {feature} changes"));
                }
            }
            if with.current != without.current {
                fail("the current state changes".to_owned());
            }
            for loss in with.losses.difference(&without.losses) {
                if *loss != results && !(gains && of_state.contains(&loss.0)) {
                    fail(format!("the loss {loss:?} is new"));
                }
            }
            for loss in without.losses.difference(&with.losses) {
                if loss.1 != "source" {
                    fail(format!("the loss {loss:?} is not charged"));
                }
            }
        }
    }
    assert!(gained > 0, "no assumed scope gives a state");
    assert!(wrong.is_empty(), "{wrong:#?}");
}
