// SPDX-License-Identifier: Apache-2.0
//! The design operation of each kind of record (`catia.md` §7.3.2).

use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::Picks;

use super::*;
use crate::operation::Record;

fn body() -> ContainerId {
    ContainerId::mint("catia:outer:container#body").unwrap()
}

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("catia:outer:feature#{name}")).unwrap()
}

fn record(name: &str, operation: Operation) -> Record {
    Record {
        id: feature_id(name),
        native_ref: format!("catia:outer:design-object#{name}"),
        ordinal: 7,
        operation,
        parents: Vec::new(),
    }
}

/// A feature's parents are an option. A pick names a feature that the
/// container orders before it, and a design object elsewhere.
#[test]
fn parents_name_the_features_that_precede_and_the_objects_that_do_not() {
    let earlier = record("earlier", Operation::Plane);
    let outside = record("outside", Operation::Plane);
    let child = Record {
        parents: vec![earlier.id.clone(), outside.id.clone()],
        ..record("child", Operation::Plane)
    };
    let before = [Member::Feature(earlier.id.clone())];
    let body = body();
    let parents = |place| {
        let options = selections::parents(&child, place, |id| {
            [&earlier, &outside]
                .into_iter()
                .find(|record| record.id == *id)
        })
        .unwrap();
        assert_eq!(
            options.keys().map(CodecName::as_str).collect::<Vec<_>>(),
            ["catia:parents"]
        );
        let Some(NativeOption::OrderedSelection(selection)) = options.values().next() else {
            panic!("an ordered selection");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named picks");
        };
        (
            selection.at.clone(),
            picks
                .as_slice()
                .iter()
                .map(|pick| pick.target.clone())
                .collect::<Vec<_>>(),
        )
    };
    let feature = |record: &Record| PickTarget::Feature(record.id.clone());
    assert_eq!(
        parents(Place::Body {
            container: &body,
            before: &before,
            first: false,
        }),
        (
            Anchor::Input,
            vec![feature(&earlier), PickTarget::Native { within: None }]
        )
    );
    assert_eq!(
        parents(Place::Unordered { container: None }),
        (Anchor::Current, vec![feature(&earlier), feature(&outside)])
    );
}
