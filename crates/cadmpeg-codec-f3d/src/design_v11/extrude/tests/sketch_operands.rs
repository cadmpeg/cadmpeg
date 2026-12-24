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
    show(document, DesignSelectedProfile::Sketch(sketch.clone()));
}

/// State `profile` as what the resolvers show.
fn show(document: &mut Document, profile: DesignSelectedProfile) {
    document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
        profile: Some(profile),
        axis: None,
        axis_sense: None,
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
fn a_text_selection_states_no_other_part_of_the_sketch() {
    let region = |sketch: &SketchId| -> DesignSelectedProfile {
        let rim = "f3d:model:sketch-entity#rim";
        json::from_value(cadmpeg_core::json!({
            "kind": "regions",
            "value": {
                "sketch": sketch,
                "regions": [{"outer": [{"entity": rim}], "holes": []}]
            }
        }))
        .unwrap()
    };
    for shown in 0..3 {
        let (mut document, sketch) = over_a_sketch();
        match shown {
            0 => {}
            1 => show_whole(&mut document, &sketch),
            _ => show(&mut document, region(&sketch)),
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
fn an_unread_selection_record_of_an_extrude_is_assumed_to_select_the_sketch() {
    for (shown, unread, charged) in [
        (true, false, false),
        (true, true, true),
        (false, false, false),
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

#[test]
fn a_curve_selection_without_a_region_is_assumed_to_select_the_sketch() {
    let (mut document, sketch) = over_a_sketch();
    let selection = cadmpeg_core::json!({
        "id": format!("{STREAM}:profile-curves#700"),
        "scope_record_index": document.records.design_parameter_scopes[0].record_index,
        "group_record_index": 100,
        "group_member_ordinal": 0,
        "record_index": 101,
        "byte_offset": 700,
        "owner_text": "42",
        "owner_text_offset": 740,
        "sketch_scope_record_index": 40,
        "sketch_scope_offset": 760,
        "identity_record_offset": 800,
        "identity_end_offset": 900,
        "groups": []
    });
    document
        .records
        .design_profile_curve_selections
        .push(json::from_value(selection).unwrap());
    let stated = document.stated();
    assert_eq!(target(&stated), PickTarget::Sketch(sketch));
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureProfileWholeSketchAssumed,
        "no region is read"
    ));
}
