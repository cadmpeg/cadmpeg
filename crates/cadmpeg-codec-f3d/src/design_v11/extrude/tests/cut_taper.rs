// SPDX-License-Identifier: Apache-2.0

use super::*;

fn removing(operation: DesignExtrudeOperation) -> Form {
    Form {
        operation,
        ..DISTANCE
    }
}

/// An extrusion by 8 mm of one region of a sketch, with `holes` inner loops,
/// tapered by `taper` radians.
fn of_region(operation: DesignExtrudeOperation, holes: usize, taper: f64) -> Stated {
    let mut document = over_face(removing(operation), UP, false);
    let sketch = add_sketch(&mut document);
    let hole = cadmpeg_core::json!([{"entity": "f3d:model:sketch-entity#hole"}]);
    let region = cadmpeg_core::json!({
        "outer": [{"entity": "f3d:model:sketch-entity#rim"}], "holes": vec![hole; holes]
    });
    let selection = cadmpeg_core::json!({
        "record_index": 11, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    let scope = &mut document.records.design_parameter_scopes[0];
    let operand = scope.extrude_mut().unwrap().extrude_profile.as_mut();
    operand.unwrap().region_selection = Some(json::from_value(selection).unwrap());
    scope.profile_regions = json::from_value(cadmpeg_core::json!([{
        "record_index": 101, "selected": {"sketch": sketch, "regions": [region]}
    }]))
    .unwrap();
    let document = length(document, "AlongDistance", 8.0);
    angle(document, "TaperAngle", taper).stated()
}

/// The taper of a cut widens its profile away from the profile plane, as the
/// taper of added material does. An inner loop leaves that an assumption.
#[test]
fn a_cut_states_its_taper_with_the_sign_of_added_material() {
    let assumed = F3dLossCode::FeatureExtrudeToolTaperAssumed;
    for (operation, holes, charged) in [
        (DesignExtrudeOperation::NewBody, 1, false),
        (DesignExtrudeOperation::Join, 1, false),
        (DesignExtrudeOperation::Cut, 0, false),
        (DesignExtrudeOperation::Cut, 1, true),
        (DesignExtrudeOperation::Intersect, 0, true),
    ] {
        for taper in [0.1, -0.1] {
            let stated = of_region(operation, holes, taper);
            let extrude = extrude(&stated);
            assert_eq!(
                extrude.draft,
                Some(ExtrudeDraft {
                    end: Some(negated(1)),
                    start: None,
                    neutral: Some(DraftNeutral::Origin),
                    holes: Some(HoleDraft::WithRegion),
                }),
                "{operation:?}"
            );
            assert_eq!(stated.noted(assumed), charged, "{operation:?} {holes}");
            assert!(!extrude
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("f3d:TaperAngle")));
        }
        let straight = of_region(operation, holes, 0.0);
        assert_eq!(super::extrude(&straight).draft, None);
        assert!(!straight.noted(assumed));
    }
}

/// A profile whose loops are not known can have an inner loop.
#[test]
fn the_taper_of_a_cut_of_an_unresolved_profile_is_an_assumption() {
    let cut = document(removing(DesignExtrudeOperation::Cut));
    let stated = angle(length(cut, "AlongDistance", 8.0), "TaperAngle", 0.1).stated();
    assert!(extrude(&stated).draft.is_some());
    assert!(stated.noted(F3dLossCode::FeatureExtrudeToolTaperAssumed));
}
