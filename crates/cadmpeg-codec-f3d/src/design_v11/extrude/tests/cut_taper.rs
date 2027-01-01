// SPDX-License-Identifier: Apache-2.0

use super::*;

fn removing(operation: DesignExtrudeOperation) -> Form {
    Form {
        operation,
        ..DISTANCE
    }
}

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
                    neutral: Some(DraftNeutral::Origin),
                    holes: Some(HoleDraft::WithRegion),
                    ..ExtrudeDraft::new()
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

#[test]
fn the_taper_of_a_cut_of_an_unresolved_profile_is_an_assumption() {
    let cut = document(removing(DesignExtrudeOperation::Cut));
    let stated = angle(length(cut, "AlongDistance", 8.0), "TaperAngle", 0.1).stated();
    assert!(extrude(&stated).draft.is_some());
    assert!(stated.noted(F3dLossCode::FeatureExtrudeToolTaperAssumed));
}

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
            sides: [cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeWall {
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

fn of_start(document: Document) -> Stated {
    let document = length(document, "AlongDistance", 8.0);
    angle(document, "TaperAngle", 0.1).stated()
}

fn origin_draft(taper: usize) -> ExtrudeDraft {
    ExtrudeDraft {
        end: Some(negated(taper)),
        neutral: Some(DraftNeutral::Origin),
        holes: Some(HoleDraft::WithRegion),
        ..ExtrudeDraft::new()
    }
}

#[test]
fn a_one_sided_taper_runs_from_a_start_parallel_to_the_profile() {
    let native = cadmpeg_ir::codec_name!("f3d:TaperAngle");
    let offset = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..DISTANCE
    };
    let stated = of_start(length(document(offset), "ProfileOffset", 2.0));
    assert!(matches!(
        extrude(&stated).origin,
        Some(ExtrudeOrigin::Offset(_))
    ));
    assert_eq!(extrude(&stated).draft, Some(origin_draft(2)));
    assert!(!extrude(&stated).native_options.contains_key(&native));

    let at_face = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    for (normal, parallel) in [(UP, true), (Vector3::new(0.8, 0.0, 0.6), false)] {
        let start = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
        let stated = of_start(over_face(at_face, normal, false).groups([start]));
        assert!(matches!(
            extrude(&stated).origin,
            Some(ExtrudeOrigin::Faces { .. })
        ));
        assert_eq!(extrude(&stated).draft, parallel.then(|| origin_draft(1)));
        assert_ne!(
            extrude(&stated).native_options.contains_key(&native),
            parallel
        );
    }
}

#[test]
fn a_symmetric_taper_from_an_offset_start_is_an_option() {
    let form = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..to(DesignExtrudeExtent::SymmetricDistance)
    };
    let stated = of_start(length(document(form), "ProfileOffset", 2.0));
    assert_eq!(extrude(&stated).draft, None);
    assert!(extrude(&stated)
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:TaperAngle")));
}
