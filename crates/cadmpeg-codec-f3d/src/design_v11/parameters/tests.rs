// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::ids::FeatureId;

use crate::design::parameters::Parameter;
use crate::design_v11::tests::parameter;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

/// A parameter whose owner is a Thread with no timeline item belongs to the
/// Hole that the Thread names, without a position; the Hole's own parameters
/// keep theirs, and a Thread with a timeline item keeps its parameters.
#[test]
fn a_hole_thread_parameter_takes_no_place_in_the_list_of_its_hole() {
    use super::OwnerPlace;
    const HOLE: &str = "f3d:model:feature#hole:10";
    const THREAD: &str = "f3d:model:feature#thread:40";
    let threaded = |key: &str| Parameter {
        hole: Some(FeatureId::mint(HOLE).unwrap()),
        ..parameter(key, Some(THREAD), "4 mm", "mm", 0.4)
    };
    let legacy = [
        parameter("d3", Some(HOLE), "3.3 mm", "mm", 0.33),
        parameter("d4", Some(HOLE), "118 deg", "deg", 2.0),
        threaded("d5"),
        threaded("d6"),
    ];
    let place = |key: &str, list: u32, ordinal: u32| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), list),
                ordinal,
                owner_index: ordinal,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            },
        )
    };
    let places = HashMap::from([
        place("d3", 10, 0),
        place("d4", 10, 1),
        place("d5", 40, 0),
        place("d6", 40, 1),
    ]);
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let project = |features: BTreeSet<&str>| {
        let mut losses = Vec::new();
        let projected = super::project(
            &legacy,
            &places,
            &scopes,
            &BTreeSet::new(),
            &features,
            &mut losses,
        );
        assert!(losses.is_empty(), "{losses:?}");
        projected
            .iter()
            .map(|parameter| {
                let Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(owner)) =
                    &parameter.owner
                else {
                    panic!("a feature owner")
                };
                (
                    parameter.name.as_ref().unwrap().as_str().to_owned(),
                    (owner.as_str().to_owned(), parameter.position),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let at = |owner: &str, position: Option<u32>| (owner.to_owned(), position);
    assert_eq!(
        project(BTreeSet::from([HOLE])),
        BTreeMap::from([
            ("d3".to_owned(), at(HOLE, Some(0))),
            ("d4".to_owned(), at(HOLE, Some(1))),
            ("d5".to_owned(), at(HOLE, None)),
            ("d6".to_owned(), at(HOLE, None)),
        ])
    );
    assert_eq!(
        project(BTreeSet::from([HOLE, THREAD])),
        BTreeMap::from([
            ("d3".to_owned(), at(HOLE, Some(0))),
            ("d4".to_owned(), at(HOLE, Some(1))),
            ("d5".to_owned(), at(THREAD, Some(0))),
            ("d6".to_owned(), at(THREAD, Some(1))),
        ])
    );
    let mut losses = Vec::new();
    let projected = super::project(
        &legacy[2..],
        &places,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from(["f3d:model:feature#extrude:20"]),
        &mut losses,
    );
    assert!(projected.is_empty(), "{projected:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerOutsideTimeline.kind()
    );
    assert!(loss.message.starts_with("2 "), "{}", loss.message);
    let unresolved = [Parameter {
        owner: crate::design::parameters::Owner::Unresolved(42),
        ..threaded("d5")
    }];
    let mut losses = Vec::new();
    let projected = super::project(
        &unresolved,
        &places,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([HOLE]),
        &mut losses,
    );
    assert!(projected.is_empty(), "{projected:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()
    );
}
