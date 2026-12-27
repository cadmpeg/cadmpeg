// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::topology::Unstated;

use super::*;

const RELIEF: &str = "sldprt:history:feature#9";

fn record(key: u32) -> String {
    format!("sldprt:history:feature#{key}")
}

fn feature(key: u32) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(format!("sldprt:model:feature#{key}")).expect("an id"),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("sldprt:Feature"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: cadmpeg_ir::native::native_record_id(record(key)),
    }
}

fn relief(cut: Option<Cut>, bends: Option<[u32; 2]>) -> CornerRelief {
    CornerRelief {
        feature: RELIEF.into(),
        cut,
        bends: bends.map(|bends| bends.map(record)),
    }
}

/// The features of two bends and a relief after them, with the notes that
/// typing `relief` makes.
fn typed_from(relief: CornerRelief) -> (Vec<Feature>, Vec<LossNote>) {
    let mut features = vec![feature(3), feature(4), feature(9), feature(12)];
    let notes = project(&mut features, &[relief]);
    (features, notes)
}

fn stated(feature: &Feature) -> (&[[SetSelection; 2]], &Relief) {
    let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
        panic!("sheet metal: {feature:?}")
    };
    let SheetMetalKind::CornerRelief {
        corners,
        relief,
        centre,
    } = &sheet.kind
    else {
        panic!("a corner relief: {sheet:?}")
    };
    assert_eq!(*centre, CornerReliefCentre::WallEndLines);
    (corners, relief)
}

fn length(millimetres: f64) -> Option<Dimension<PositiveLength>> {
    PositiveLength::new(millimetres).map(Dimension::Literal)
}

#[test]
fn a_relief_states_its_cut_in_millimetres_between_its_two_bends() {
    let (features, notes) = typed_from(relief(Some(Cut::Round(0.004)), Some([3, 4])));
    assert_eq!(notes.len(), 1);
    assert!(notes[0]
        .message
        .contains("(values beside the size of its cut)"));
    assert_eq!(features[2].unstated, Some(Unstated::Members));
    let (corners, cut) = stated(&features[2]);
    assert_eq!(
        *cut,
        Relief::Round {
            diameter: length(8.0)
        }
    );
    let [corner] = corners else {
        panic!("one corner")
    };
    for (selection, bend) in corner.iter().zip([0, 1]) {
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named bend")
        };
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(features[bend].id.clone()))
            }
        );
    }
}

#[test]
fn a_square_cut_states_its_width_and_a_tear_no_size() {
    let (features, _) = typed_from(relief(Some(Cut::Square(0.006)), Some([3, 4])));
    assert_eq!(
        *stated(&features[2]).1,
        Relief::Square { width: length(6.0) }
    );
    let (features, _) = typed_from(relief(Some(Cut::Tear), Some([3, 4])));
    assert_eq!(*stated(&features[2]).1, Relief::Tear);
}

#[test]
fn a_corner_without_two_earlier_bends_is_unread_and_named() {
    for bends in [None, Some([3, 12])] {
        let (features, notes) = typed_from(relief(Some(Cut::Tear), bends));
        let (corners, _) = stated(&features[2]);
        assert!(corners[0]
            .iter()
            .all(|selection| selection.picks == Picks::Unread));
        let [note] = notes.as_slice() else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(
            note.code,
            SldprtLossCode::DesignSheetCornerReliefUnread.kind()
        );
        assert!(note
            .message
            .contains("sldprt:model:feature#9 (the two bends at its corner,"));
    }
}

#[test]
fn a_relief_whose_cut_is_not_read_stays_native_and_named() {
    let (features, notes) = typed_from(relief(None, Some([3, 4])));
    assert!(matches!(
        features[2].definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code,
        SldprtLossCode::DesignSheetCornerReliefUnread.kind()
    );
}
