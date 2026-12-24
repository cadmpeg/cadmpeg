// SPDX-License-Identifier: Apache-2.0
//! Removal of a feature that creates an occurrence (§4, §6.7).

use std::collections::BTreeMap;

use super::{feature, id, operation, timeline};
use crate::design::construction::Construction;
use crate::design::dimension::Dimension;
use crate::design::edit::EditError;
use crate::design::feature::FeatureOperation;
use crate::design::ops::assembly::{MirrorComponents, MirrorResult, Place, PlaceSet};
use crate::design::ops::body::{Combine, NewComponent};
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::refs::Member;
use crate::design::selection::{Anchor, MemberOrder, Picks, Selection};
use crate::CadIr;
use cadmpeg_core::text::NonBlankString;

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn place() -> FeatureOperation {
    FeatureOperation::Place(Box::new(Place {
        occurrence: id("occurrence", 1),
        placement: None,
        scale: None,
        base: None,
        constraints: Vec::new(),
        packaged: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A Fusion cut-and-paste of the occurrence.
fn cut() -> FeatureOperation {
    let FeatureOperation::Place(mut cut) = place() else {
        panic!("expected a placement")
    };
    cut.source_settings.insert(
        crate::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste").unwrap())),
    );
    FeatureOperation::Place(cut)
}

fn place_set() -> FeatureOperation {
    FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![id("occurrence", 1)],
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn combine() -> FeatureOperation {
    FeatureOperation::Combine(Box::new(Combine {
        target: None,
        tools: unread(),
        op: None,
        tools_after: None,
        new_component: Some(NewComponent {
            occurrence: id("occurrence", 1),
        }),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn mirror() -> FeatureOperation {
    FeatureOperation::MirrorComponents(Box::new(MirrorComponents {
        seeds: unread(),
        plane: Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        },
        results: vec![MirrorResult {
            occurrence: id("occurrence", 1),
            orientation: None,
        }],
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// [`timeline`] without its evaluations, with the operations of features 1 to
/// 3 replaced where stated.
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
    document
        .edit(&crate::report::strictness::Strictness::default())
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
