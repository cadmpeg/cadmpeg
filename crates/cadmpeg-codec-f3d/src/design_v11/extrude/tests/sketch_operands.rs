// SPDX-License-Identifier: Apache-2.0
//! Extrude profiles from operands without a region selection.

use super::*;
use crate::design_v11::body::tests::noted_with;

/// An extrusion whose profile operand names a Sketch and no region.
fn over_a_sketch() -> (Document, SketchId) {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let sketch = add_sketch(&mut document);
    (document, sketch)
}

/// State the whole `sketch` as what the resolvers show.
fn show_whole(document: &mut Document, sketch: &SketchId) {
    document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
        profile: Some(DesignSelectedProfile::Sketch(sketch.clone())),
        axis: None,
        inferred: false,
    });
}

fn target(stated: &Stated) -> PickTarget {
    let [pick] = picks(&extrude(stated).profile) else {
        panic!("expected one pick")
    };
    pick.target.clone()
}

#[test]
fn a_text_selection_never_states_the_whole_sketch() {
    for shown in [false, true] {
        let (mut document, sketch) = over_a_sketch();
        if shown {
            show_whole(&mut document, &sketch);
        }
        document.records.design_parameter_scopes[0]
            .extrude_profile_mut()
            .unwrap()
            .text_record_index = Some(900);
        let stated = document.stated();
        assert_eq!(
            target(&stated),
            PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch)),
            }
        );
        assert!(noted_with(
            &stated,
            F3dLossCode::FeatureProfileRegionUnresolved,
            "Sketch text record 900"
        ));
        assert!(!stated.noted(F3dLossCode::FeatureProfileWholeSketchAssumed));
    }
}

#[test]
fn a_whole_sketch_that_no_resolver_shows_is_assumed() {
    for (shown, unread, charged) in [
        (true, false, false),
        (true, true, true),
        (false, false, true),
        (false, true, true),
    ] {
        let (mut document, sketch) = over_a_sketch();
        if shown {
            show_whole(&mut document, &sketch);
        }
        document.records.design_parameter_scopes[0]
            .extrude_profile_mut()
            .unwrap()
            .selection_unread = unread;
        let stated = document.stated();
        assert_eq!(target(&stated), PickTarget::Sketch(sketch));
        let code = F3dLossCode::FeatureProfileWholeSketchAssumed.kind();
        let losses = stated.losses.iter().filter(|loss| loss.code == code);
        assert_eq!(losses.count(), usize::from(charged));
    }
}
