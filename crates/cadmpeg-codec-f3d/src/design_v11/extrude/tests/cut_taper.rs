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
fn region_document(operation: DesignExtrudeOperation, holes: usize, taper: f64) -> Document {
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
    angle(document, "TaperAngle", taper)
}

fn of_region(operation: DesignExtrudeOperation, holes: usize, taper: f64) -> Stated {
    region_document(operation, holes, taper).stated()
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

/// The wall of a cut has an inner side, as an inner loop has. A wall-thickness
/// parameter makes the wall without a wall record, and a record without the
/// thin flag makes no wall.
#[test]
fn the_taper_of_a_walled_cut_is_an_assumption() {
    for (thin, held, charged) in [
        (None, None, false),
        (None, Some("Side1WallThickness"), true),
        (None, Some("Side2WallThickness"), true),
        (Some(false), None, false),
        (Some(true), None, true),
    ] {
        let mut cut = region_document(DesignExtrudeOperation::Cut, 0, 0.1);
        let scope = &mut cut.records.design_parameter_scopes[0];
        scope.extrude_mut().unwrap().extrude_walls = thin.map(|thin| DesignExtrudeWalls {
            thin,
            thin_offset: 0,
            sides: [crate::records::feature::extrude::DesignExtrudeWall {
                location: DesignExtrudeWallLocation::Side1,
                location_offset: 0,
                owner: None,
            }; 2],
        });
        if let Some(role) = held {
            cut = length(cut, role, 1.0);
        }
        let stated = cut.stated();
        assert!(extrude(&stated).draft.is_some(), "{thin:?} {held:?}");
        assert_eq!(
            stated.noted(F3dLossCode::FeatureExtrudeToolTaperAssumed),
            charged,
            "{thin:?} {held:?}"
        );
    }
}
