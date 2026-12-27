// SPDX-License-Identifier: Apache-2.0
//! Removal of a feature that creates an occurrence (§4, §6.7).

use super::{feature, id, operation, timeline};
use crate::edit::Editor;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::{MirrorComponents, MirrorResult, Place, PlaceSet};
use cadmpeg_ir::design::ops::body::{Combine, NewComponent};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection};
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::CadIr;
use std::collections::BTreeMap;

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Input, Picks::Unread)
}

fn place() -> FeatureOperation {
    FeatureOperation::Place(Box::new(Place::new(id("occurrence", 1))))
}

fn cut() -> FeatureOperation {
    let FeatureOperation::Place(mut cut) = place() else {
        panic!("expected a placement")
    };
    cut.source_settings.insert(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste").unwrap())),
    );
    FeatureOperation::Place(cut)
}

fn place_set() -> FeatureOperation {
    FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![id("occurrence", 1)],
        ..PlaceSet::new()
    }))
}

fn combine() -> FeatureOperation {
    FeatureOperation::Combine(Box::new(Combine {
        new_component: Some(NewComponent {
            occurrence: id("occurrence", 1),
        }),
        ..Combine::new(unread())
    }))
}

fn mirror() -> FeatureOperation {
    FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
        results: vec![MirrorResult::new(id("occurrence", 1))],
        ..MirrorComponents::new(
            unread(),
            Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            },
        )
    }))
}

fn with(operations: [Option<FeatureOperation>; 3]) -> CadIr {
    let mut document = timeline();
    document.design.evaluations.clear();
    for (key, stated) in (1..).zip(operations) {
        if let Some(stated) = stated {
            let index = usize::try_from(key - 1).unwrap();
            document.design.features[index] = operation(key, stated);
        }
    }
    document
}

fn remove(document: &mut CadIr, key: u32) -> Result<(), EditError> {
    Editor::new(
        document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(key)))
}

#[test]
fn removing_a_feature_that_creates_an_occurrence_is_refused() {
    let creates = |key| {
        Err(EditError::CreatesOccurrences {
            feature: feature(key),
            occurrences: vec![id("occurrence", 1)],
        })
    };
    for (removed, operations) in [
        (3, [None, None, Some(place())]),
        (3, [None, None, Some(place_set())]),
        (3, [None, None, Some(combine())]),
        (3, [None, None, Some(mirror())]),
        (2, [None, Some(place()), Some(place())]),
        (2, [None, Some(combine()), Some(place())]),
        (3, [None, Some(mirror()), Some(place())]),
        (2, [None, Some(mirror()), Some(cut())]),
    ] {
        let mut document = with(operations);
        let before = document.clone();
        assert_eq!(remove(&mut document, removed), creates(removed));
        assert_eq!(document, before);
    }
}

#[test]
fn removing_a_feature_that_places_an_occurrence_again_is_not_refused() {
    for operations in [
        [None, Some(place()), Some(place())],
        [None, Some(combine()), Some(place())],
        [None, Some(mirror()), Some(cut())],
        [None, None, Some(cut())],
    ] {
        let mut document = with(operations);
        assert_eq!(remove(&mut document, 3), Ok(()));
    }
}
