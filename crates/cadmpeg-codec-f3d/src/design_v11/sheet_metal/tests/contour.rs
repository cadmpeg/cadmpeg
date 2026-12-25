// SPDX-License-Identifier: Apache-2.0
//! What a contour flange of the version-7 frame states.

use super::*;

/// A version-7 contour flange with 40 mm along its direction, under a rule with
/// a bend radius of 5 mm.
fn current_contour_flange(
    extent: &str,
    side: &str,
    against: Option<u32>,
    own_radius: bool,
) -> DesignContourFlangeOperation {
    let mut current = cadmpeg_core::json!({
        "extent": extent,
        "side": side,
        "profile_group": {"value": 100, "offset": 0},
        "bend_radius_override": own_radius,
    });
    if let Some(against) = against {
        current["against_owner"] = cadmpeg_core::json!({"value": against, "offset": 0});
    }
    json::from_value(cadmpeg_core::json!({
        "operation": {"value": 4, "offset": 0},
        "carrier": {"value": 120, "offset": 0},
        "inline_thickness": {"value": 0.2, "offset": 0},
        "travel": {"owner": {"value": 20, "offset": 0}},
        "rule": {
            "record_index": 160,
            "reference_assumed": false,
            "bend_radius": {"value": 0.5, "offset": 0},
            "thickness": {"value": 0.2, "offset": 0},
            "k_factor": {"value": 0.44, "offset": 0},
        },
        "current": current,
    }))
    .unwrap()
}

#[test]
fn a_current_contour_flange_states_its_extent_and_side() {
    let length = |value| NativeOption::Length(mm(value, Length::new).unwrap());
    let distance = cadmpeg_ir::codec_name!("f3d:contour_flange_distance");
    let against = cadmpeg_ir::codec_name!("f3d:contour_flange_against_distance");
    let symmetric = cadmpeg_ir::codec_name!("f3d:contour_flange_symmetric");
    let side = cadmpeg_ir::codec_name!("f3d:contour_flange_side");
    let direction = cadmpeg_ir::codec_name!("f3d:contour_flange_direction");
    for (extent, stored_side, owner, second) in [
        ("one_side", "side_one", None, None),
        ("symmetric", "side_two", None, None),
        ("two_sides", "centered", Some(40), Some(1.0)),
    ] {
        let stored = current_contour_flange(extent, stored_side, owner, false);
        let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
        let options = &sheet(&stated).native_options;
        assert_eq!(options.get(&distance), Some(&length(40.0)));
        assert_eq!(options.get(&against), second.map(length).as_ref());
        assert_eq!(options.get(&symmetric).is_some(), extent == "symmetric");
        assert!(matches!(
            options.get(&side),
            Some(NativeOption::Text(Dimension::Literal(side))) if side.as_str() == stored_side
        ));
        assert!(matches!(
            options.get(&direction),
            Some(NativeOption::Text(Dimension::Literal(text))) if text.as_str() == "profile_normal"
        ));
        assert!(!stated.lost("the direction"));
        assert!(!stated.lost("a control of the operation frame"));
        assert!(!stated.noted(F3dLossCode::ContourOwnerVectorDirectionAssumed));
    }
}

#[test]
fn a_current_contour_flange_without_a_second_distance_is_marked() {
    let stored = current_contour_flange("two_sides", "side_one", Some(999), false);
    let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
    assert!(stated.lost("the second distance"));
}

#[test]
fn a_current_contour_flange_takes_the_radius_of_its_rule_unless_it_has_its_own() {
    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius");
    for own_radius in [false, true] {
        let stored = current_contour_flange("one_side", "side_one", None, own_radius);
        let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
        assert_eq!(
            sheet(&stated).native_options.get(&name),
            (!own_radius)
                .then(|| NativeOption::Length(mm(5.0, Length::new).unwrap()))
                .as_ref()
        );
        assert_eq!(stated.lost("the bend radius"), own_radius);
        assert!(!stated.noted(F3dLossCode::ContourRuleRadiusAssumed));
    }
}

#[test]
fn an_earlier_contour_flange_whose_settings_override_the_radius_states_no_rule_radius() {
    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius");
    for (mask, owner) in [(0, None), (4, Some(170)), (4, None), (0, Some(170))] {
        let overridden = mask == 4 || owner.is_some();
        let mut stored = current_contour_flange("one_side", "side_one", None, false);
        stored.current = None;
        stored.travel = None;
        stored.settings = Some(Located {
            value: SETTINGS,
            offset: 0,
        });
        let mut settings = settings(Some(0.2));
        settings.mask = mask;
        settings.inputs = DesignSheetMetalSettingsInputs::V2 {
            slots: [None, owner, None, None, None, None, None],
        };
        let mut document = flange_document(DesignScopePayload::ContourFlange(Some(stored)));
        document.records.design_sheet_metal_settings = vec![settings];
        let stated = document.stated();
        assert_eq!(
            sheet(&stated).native_options.contains_key(&name),
            !overridden
        );
        assert_eq!(stated.lost("the bend radius"), overridden);
        assert_eq!(
            stated.noted(F3dLossCode::ContourRuleRadiusAssumed),
            !overridden
        );
    }
}

#[test]
fn a_contour_owner_of_an_assumed_role_states_the_distance_with_a_loss() {
    for assumed in [false, true] {
        let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
            "operation": {"value": 3, "offset": 0},
            "travel": {
                "owner": {"value": 20, "offset": 0},
                "owner_role_assumed": assumed,
            },
        }))
        .unwrap();
        let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::ContourVectorOwnerDistanceRoleAssumed,
                "AlongDistance owner"
            ),
            assumed
        );
        assert_eq!(
            sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:contour_flange_distance")],
            NativeOption::Length(mm(40.0, Length::new).unwrap())
        );
    }
}

#[test]
fn a_contour_rule_that_no_settings_record_names_is_the_linked_rule_with_a_loss() {
    for assumed in [false, true] {
        let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
            "operation": {"value": 3, "offset": 0},
            "rule": {
                "record_index": 160,
                "reference_assumed": assumed,
                "bend_radius": {"value": 0.5, "offset": 0},
                "thickness": {"value": 0.2, "offset": 0},
                "k_factor": {"value": 0.44, "offset": 0},
            },
        }))
        .unwrap();
        let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::ContourSettingsRuleReferenceAssumed,
                "registered rule 160 "
            ),
            assumed
        );
        assert_eq!(
            sheet(&stated).native_options
                [&cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius")],
            NativeOption::Length(mm(5.0, Length::new).unwrap())
        );
    }
}

#[test]
fn a_flange_owner_with_an_untyped_parameter_reports_the_unit_assumption() {
    let untyped = |payload| {
        let document = flange_document(payload).parameter(
            "Height",
            ValueKind::Integer,
            ParameterValue::Integer(4),
        );
        place_last_parameter(document, 20, 4.0).stated()
    };
    let edge = untyped(flange_scope(flange_operation("full_edge", 1, &[])));
    assert!(noted_with(
        &edge,
        F3dLossCode::EdgeParameterUnitAssumed,
        "owner record 20 "
    ));
    assert_eq!(
        flange(&edge).height,
        Some(FlangeHeight::Distance(length_mm(40.0).unwrap()))
    );

    let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
        "operation": {"value": 3, "offset": 0},
        "travel": {"owner": {"value": 20, "offset": 0}},
    }))
    .unwrap();
    let contour = untyped(DesignScopePayload::ContourFlange(Some(stored)));
    assert!(noted_with(
        &contour,
        F3dLossCode::ContourDistanceDatabaseUnitAssumed,
        "owner record 20 "
    ));
    assert!(!contour.noted(F3dLossCode::ContourCachedOwnerDistanceAssumed));
    assert_eq!(
        sheet(&contour).native_options[&cadmpeg_ir::codec_name!("f3d:contour_flange_distance")],
        NativeOption::Length(mm(40.0, Length::new).unwrap())
    );
}

/// The document of `stored` with one curve of sketch 42 as its profile.
fn typed_document(mut stored: DesignContourFlangeOperation) -> Document {
    use crate::records::sketch_geometry::SketchCurveIdentity;
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    stored.settings = Some(Located {
        value: SETTINGS,
        offset: 0,
    });
    stored.current.as_mut().unwrap().profile_curves =
        json::from_value(cadmpeg_core::json!([{"record_index": 101, "sketch": 42, "curve": 11}]))
            .unwrap();
    let mut document = flange_document(DesignScopePayload::ContourFlange(Some(stored)));
    let placement = DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:placement#42"),
        scope_record_index: None,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        visibility: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 42,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        display_name: None,
    };
    let curve = format!("{STREAM}:sketch-curve-identity#1");
    document
        .records
        .sketch_curve_identities
        .push(SketchCurveIdentity {
            id: curve.clone(),
            record_index: 101,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: "289".to_owned().try_into().unwrap(),
            byte_offset: 1,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(11).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        });
    document.sketches.entities.push(SketchEntity {
        id: SketchEntityId::mint("f3d:model:sketch-entity#11").unwrap(),
        sketch: crate::record_ids::neutral_sketch_id(&placement),
        definition: EntityDefinition::Free(PlanarCurve::Point(
            FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        )),
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: cadmpeg_ir::native::native_record_id(curve),
    });
    document.records.design_sketch_placements.push(placement);
    document
}

#[test]
fn a_thickness_copy_that_differs_from_the_rule_is_kept_beside_it() {
    use cadmpeg_ir::design::options::Thickness;

    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_thickness");
    // The scope stores 2 mm.
    for (rule, thickness, kept) in [
        (Some(0.2), 2.0, false),
        (Some(0.3), 3.0, true),
        (None, 2.0, false),
    ] {
        for side in ["side_one", "centered"] {
            let mut document =
                typed_document(current_contour_flange("one_side", side, None, false));
            document.records.design_sheet_metal_settings = vec![settings(rule)];
            let stated = document.stated();
            let SheetMetalKind::ContourFlange {
                thickness: Some(stated_thickness),
                ..
            } = &sheet(&stated).kind
            else {
                panic!("expected a contour flange with a thickness")
            };
            let value = match stated_thickness {
                Thickness::Symmetric(value) => Some(value.clone()),
                Thickness::OneSide { value, .. } => value.clone(),
                other => panic!("another thickness: {other:?}"),
            };
            assert_eq!(value, length_mm(thickness), "{rule:?} {side}");
            assert_eq!(
                sheet(&stated).native_options.get(&name),
                kept.then(|| NativeOption::Length(mm(2.0, Length::new).unwrap()))
                    .as_ref()
            );
            assert_eq!(
                stated.noted(F3dLossCode::SheetMetalScopeScalarNotThickness),
                kept
            );
            assert_eq!(
                stated.noted(F3dLossCode::SheetThicknessUnruled),
                rule.is_none()
            );
        }
    }
}
