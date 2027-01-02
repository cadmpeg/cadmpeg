// SPDX-License-Identifier: Apache-2.0
//! What a contour flange of the version-7 frame states.

use super::*;
use cadmpeg_f3d_native::records::feature::sheet_metal::contour::DesignContourCurve;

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
                "owner record 20 "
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

fn typed_document(stored: DesignContourFlangeOperation) -> Document {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;

    let point = PlanarCurve::Point(FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap());
    typed_document_of(stored, vec![point])
}

fn typed_document_of(
    mut stored: DesignContourFlangeOperation,
    curves: Vec<cadmpeg_ir::design::ops::sketch::PlanarCurve>,
) -> Document {
    use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SketchEntity};

    stored.settings = Some(Located {
        value: SETTINGS,
        offset: 0,
    });
    let curves = (11_u32..).zip(curves).collect::<Vec<_>>();
    stored.current.as_mut().unwrap().profile_curves = curves
        .iter()
        .map(|(curve, _)| DesignContourCurve {
            record_index: 90 + curve,
            sketch: 42,
            curve: u64::from(*curve),
        })
        .collect();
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
    for (identity, shape) in curves {
        let curve = format!("{STREAM}:sketch-curve-identity#{identity}");
        document
            .records
            .sketch_curve_identities
            .push(SketchCurveIdentity {
                id: curve.clone(),
                record_index: 90 + identity,
                owner_reference: Some(42),
                geometry_group: None,
                class_tag: "289".to_owned().try_into().unwrap(),
                byte_offset: 1,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: std::num::NonZeroU64::new(u64::from(identity)).unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: Some(0),
                construction: Some(false),
                fixed: Some(false),
            });
        document.sketches.entities.push(SketchEntity {
            construction: Some(false),
            native_ref: cadmpeg_ir::native::native_record_id(curve),
            ..SketchEntity::new(
                SketchEntityId::mint(format!("f3d:model:sketch-entity#{identity}")).unwrap(),
                crate::record_ids::neutral_sketch_id(&placement),
                EntityDefinition::Free(shape),
            )
        });
    }
    document.records.design_sketch_placements.push(placement);
    document
}

#[test]
fn a_thickness_copy_that_differs_from_the_rule_is_kept_beside_it() {
    use cadmpeg_ir::design::options::Thickness;

    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_thickness");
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

#[test]
fn separate_picks_of_a_chain_leave_the_side_of_the_thickness_unstated() {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;

    let name = cadmpeg_ir::codec_name!("f3d:contour_flange_side");
    let corner = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let corners = [corner(0.0, 0.0), corner(30.0, 0.0), corner(30.0, 20.0)];
    for (separate_picks, count, side) in [
        (false, 1, Some(WallSide::Right)),
        (false, 2, Some(WallSide::Right)),
        (true, 1, Some(WallSide::Right)),
        (true, 2, None),
    ] {
        let mut stored = current_contour_flange("one_side", "side_one", None, false);
        stored.current.as_mut().unwrap().separate_picks = separate_picks;
        let curves = corners
            .windows(2)
            .take(count)
            .map(|ends| PlanarCurve::Line {
                start: ends[0],
                end: ends[1],
            });
        let mut document = typed_document_of(stored, curves.collect());
        document.records.design_sheet_metal_settings = vec![settings(Some(0.2))];
        let stated = document.stated();
        let SheetMetalKind::ContourFlange {
            thickness: Some(Thickness::OneSide { side: read, .. }),
            ..
        } = &sheet(&stated).kind
        else {
            panic!("expected a contour flange with a one-sided thickness")
        };
        assert_eq!(*read, side, "{separate_picks} {count}");
        assert_eq!(
            sheet(&stated).native_options.contains_key(&name),
            side.is_none()
        );
        assert_eq!(
            stated.lost("the side of the thickness"),
            side.is_none(),
            "{separate_picks} {count}"
        );
    }
}

/// cadir-v11.md §5.8: a pick without a context lies in the component of the
/// feature.
#[test]
fn a_contour_flange_names_the_component_of_its_profile_where_it_stands_as_at_the_pick() {
    use crate::design_v11::extrude::tests::profile_place::{component, path, place, raised};
    use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
    use cadmpeg_ir::design::selection::{DefinitionRef, PickContext};

    for (z, stands) in [(10.0, true), (30.0, false)] {
        let stored = current_contour_flange("one_side", "side_one", None, false);
        let mut document = typed_document(stored).occurrences(&["1"]);
        document.records.design_sheet_metal_settings = vec![settings(Some(0.2))];
        document.occurrences[0].prototype = component("n");
        document.occurrences[0].transform = raised(z);
        document.component = Some(component("n"));
        document.records.design_parameter_scopes[0].operand_places = vec![DesignProfilePlaces {
            group_record_index: 100,
            own: place(&["1"], 1.0),
            source: place(&[], 0.0),
        }];
        let stated = document.stated();
        let SheetMetalKind::ContourFlange { profile, .. } = &sheet(&stated).kind else {
            panic!("expected a contour flange")
        };
        let Picks::Named(picks) = &profile.picks else {
            panic!("expected named picks")
        };
        let [pick] = picks.as_slice() else {
            panic!("expected one pick")
        };
        let context = stands.then(|| PickContext::InContext {
            assembly: DefinitionRef::new(crate::tree::file_root_id()),
            own: Some(path(&["1"])),
            target: None,
        });
        assert_eq!(pick.context, context, "{z}");
        assert_eq!(
            stated.lost("the component that holds a selection of the feature"),
            !stands,
            "{z}: {:?}",
            stated.losses
        );
    }
}
