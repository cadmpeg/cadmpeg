// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{
    group, names, referring, scope, scope_at, Document, Stated, SCOPE, STREAM,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::feature::sheet_metal::DesignBaseFlangeOperation;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::test_support::real;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::Exactness;

const EDGES: DesignOperandRole = DesignOperandRole::BODIES_B;
const SETTINGS: u32 = 150;

/// The settings record 150 of the scope, with rule record 160.
fn settings(thickness: Option<f64>) -> DesignSheetMetalSettings {
    settings_in(STREAM, thickness)
}

/// The settings record 150 of the scope in `stream`, with rule record 160.
fn settings_in(stream: &str, thickness: Option<f64>) -> DesignSheetMetalSettings {
    let mut value = cadmpeg_core::json!({
        "id": format!("{stream}:design-sheet-metal-settings#300"),
        "record_index": SETTINGS,
        "byte_offset": 300,
        "paired_byte_offset": 400,
        "mask": 0,
        "inputs": {"version": "v2", "slots": [null, null, null, null, null, null, null]},
        "rule_record_index": 160,
        "presentation_record_index": 161,
        "owner_record_index": SCOPE,
        "context_record_index": 162,
    });
    if let Some(thickness) = thickness {
        value["rule_thickness"] = cadmpeg_core::json!(thickness);
        value["rule_thickness_offset"] = cadmpeg_core::json!(850);
    }
    json::from_value(value).unwrap()
}

fn ruled(mut document: Document) -> Document {
    document.records.design_sheet_metal_settings = vec![settings(Some(0.2))];
    document
}

fn rule_id() -> SheetMetalRuleId {
    crate::ids::neutral_sheet_metal_rule_id(&crate::tree::file_root_id(), STREAM, 160)
}

fn sheet(stated: &Stated) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) = &stated.operation else {
        panic!("expected a sheet-metal feature")
    };
    sheet
}

fn mm<T>(value: f64, new: fn(f64) -> Option<T>) -> Option<Dimension<T>> {
    new(value).map(Dimension::Literal)
}

fn length_mm(value: f64) -> Option<Dimension<PositiveLength>> {
    mm(value, PositiveLength::new)
}

#[test]
fn each_rule_record_of_a_definition_is_one_rule() {
    let mut records = Records::default();
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    for (thickness, stated) in [(Some(0.125), length_mm(1.25)), (None, None)] {
        records.design_sheet_metal_settings = vec![settings(thickness), settings(thickness)];
        crate::test_support::with_decode_context(|ctx| {
            let mut losses = Vec::new();
            let rules = rules(ctx, &records, &definitions, &mut losses).unwrap();
            let [rule] = rules.as_slice() else {
                panic!("expected one rule")
            };
            assert_eq!(rule.id, rule_id());
            assert_eq!(rule.scope, crate::tree::file_root_id());
            assert_eq!(rule.thickness, stated);
            assert_eq!(
                rule.native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str),
                Some(records.design_sheet_metal_settings[0].id())
            );
            assert!(matches!(losses.as_slice(), [loss]
                if loss.code == F3dLossCode::SheetMetalRuleControlsNative.kind()));
            assert!(
                super::rules(ctx, &records, &BTreeMap::new(), &mut Vec::new())
                    .unwrap()
                    .is_empty()
            );
        });
    }
}

/// The settings of [`settings`] whose rule states a bend radius of 5 mm and a
/// K factor of 0.3.
fn settings_with_rule_values() -> DesignSheetMetalSettings {
    let mut settings = settings(Some(0.2));
    settings.rule_bend_radius = Some(Located {
        value: cadmpeg_ir::scalar::NonNegativeReal::new(0.5).unwrap(),
        offset: 870,
    });
    settings.rule_k_factor = Some(Located {
        value: real(0.3),
        offset: 990,
    });
    settings
}

#[test]
fn a_rule_states_its_bend_radius_and_k_factor() {
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    for assumed in [false, true] {
        let mut settings = settings_with_rule_values();
        settings.rule_values_assumed = assumed;
        let records = Records {
            design_sheet_metal_settings: vec![settings],
            ..Default::default()
        };
        crate::test_support::with_decode_context(|ctx| {
            let mut losses = Vec::new();
            let rules = rules(ctx, &records, &definitions, &mut losses).unwrap();
            assert_eq!(rules[0].bend.radius, mm(5.0, NonNegativeLength::new));
            assert_eq!(rules[0].bend.radius_side, Some(RadiusSide::Inside));
            assert_eq!(
                rules[0].allowance,
                Some(BendAllowance::KFactor(Dimension::Literal(real(0.3))))
            );
            assert_eq!(
                losses
                    .iter()
                    .any(|loss| loss.code == F3dLossCode::SheetMetalRuleValuesAssumed.kind()),
                assumed
            );
        });
    }
}

fn wall(document: &Document) -> (Stated, Vec<i64>) {
    let stated = document.stated();
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected a wall")
    };
    let names = match profile.picks {
        Picks::Named(_) => names(profile),
        _ => Vec::new(),
    };
    (stated, names)
}

fn base_flange_document(read: bool) -> Document {
    base_flange_document_in(STREAM, read)
}

/// A base flange scope in `stream` whose stored thickness copy is 0.3 cm.
fn base_flange_document_in(stream: &str, read: bool) -> Document {
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#{SCOPE}"),
        DesignFeatureKind::BaseFlange,
        SCOPE,
    );
    if read {
        let DesignScopePayloadMut::BaseFlange(slot) = scope.payload_mut() else {
            panic!("expected a base flange")
        };
        slot.get_or_insert_with(Default::default)
            .base_flange_operation = Some(DesignBaseFlangeOperation {
            thickness: PositiveReal::new(0.3).unwrap(),
            thickness_offset: 0,
            profile_group_record_index: 100,
            profile_record_index: 101,
            thickness_record_index: 140,
            settings_record_index: SETTINGS,
        });
    }
    Document::new([scope]).groups([group(0, 100, &[101], DesignOperandRole::PROFILE)])
}

#[test]
fn a_base_flange_states_its_profile_side_and_rule() {
    let (stated, profile) = wall(&ruled(base_flange_document(true)));
    assert!(stated.noted(F3dLossCode::BaseFlangeSideAssumed));
    assert!(stated.complete());
    assert_eq!(profile, [101]);
    assert!(matches!(&sheet(&stated).kind, SheetMetalKind::Wall {
        thickness: None,
        side: Some(NormalSide::Along),
        rule: Some(rule),
        ..
    } if *rule == rule_id()));

    let (stated, profile) = wall(&base_flange_document(true));
    assert!(stated.lost("the sheet-metal rule") && stated.marked);
    assert_eq!(profile, [101]);
    assert!(
        matches!(&sheet(&stated).kind, SheetMetalKind::Wall { thickness, rule: None, .. }
        if *thickness == length_mm(3.0))
    );
}

#[test]
fn base_flange_rule_thickness_takes_precedence_over_the_scope_copy() {
    for (thickness_cm, thickness_mm) in [(0.1, 1.0), (0.3, 3.0), (0.4, 4.0)] {
        let mut document = base_flange_document(true);
        document.records.design_sheet_metal_settings = vec![settings(Some(thickness_cm))];
        let (stated, profile) = wall(&document);
        assert!(stated.complete());
        assert!(stated.inexact().is_empty());
        assert_eq!(profile, [101]);
        assert!(matches!(&sheet(&stated).kind, SheetMetalKind::Wall {
            thickness: None,
            side: Some(NormalSide::Along),
            rule: Some(rule),
            ..
        } if *rule == rule_id()));
        assert!(!stated.noted(F3dLossCode::SheetThicknessUnruled));
        let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
        crate::test_support::with_decode_context(|ctx| {
            let rules = rules(ctx, &document.records, &definitions, &mut Vec::new()).unwrap();
            assert_eq!(rules.len(), 1);
            assert_eq!(rules[0].id, rule_id());
            assert_eq!(rules[0].thickness, length_mm(thickness_mm));
        });
    }
}

#[test]
fn a_rule_thickness_that_no_length_represents_leaves_the_wall_its_own() {
    let mut document = base_flange_document(true);
    document.records.design_sheet_metal_settings = vec![settings(Some(1.0e308))];
    let (stated, _) = wall(&document);
    assert!(stated.noted(F3dLossCode::SheetThicknessUnruled));
    assert!(stated.complete());
    assert!(matches!(&sheet(&stated).kind, SheetMetalKind::Wall {
        thickness,
        rule: Some(rule),
        ..
    } if *thickness == length_mm(3.0) && *rule == rule_id()));
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    crate::test_support::with_decode_context(|ctx| {
        let mut losses = Vec::new();
        let rules = rules(ctx, &document.records, &definitions, &mut losses).unwrap();
        let [rule] = rules.as_slice() else {
            panic!("expected one rule")
        };
        assert_eq!(rule.thickness, None);
        assert!(matches!(losses.as_slice(), [loss]
            if loss.code == F3dLossCode::SheetMetalRuleControlsNative.kind()
                && loss.message.contains("its thickness")));
    });
}

#[test]
fn a_ruled_settings_record_without_a_resolved_rule_leaves_the_wall_its_own() {
    const OTHER: &str = "f3d:Part@Design/BulkStream.dat";
    let mut document = base_flange_document_in(OTHER, true);
    document.records.design_sheet_metal_settings = vec![settings_in(OTHER, Some(0.2))];
    let (stated, _) = wall(&document);
    assert!(stated.noted(F3dLossCode::SheetThicknessUnruled));
    assert!(stated.lost("the sheet-metal rule"));
    assert!(!stated.lost("the thickness"));
    assert!(
        matches!(&sheet(&stated).kind, SheetMetalKind::Wall { thickness, rule: None, .. }
        if *thickness == length_mm(3.0))
    );
}

#[test]
fn settings_without_a_thickness_leave_the_wall_its_own() {
    let mut document = base_flange_document(true);
    document.records.design_sheet_metal_settings = vec![settings(None)];
    let (stated, _) = wall(&document);
    assert!(stated.noted(F3dLossCode::SheetThicknessUnruled));
    assert!(stated.complete());
    assert!(
        matches!(&sheet(&stated).kind, SheetMetalKind::Wall { thickness, rule: Some(_), .. }
        if *thickness == length_mm(3.0))
    );
}

#[test]
fn a_base_flange_with_an_unread_frame_leaves_its_side_unstated() {
    let (stated, profile) = wall(&base_flange_document(false));
    assert!(stated.marked && !stated.complete());
    assert_eq!(profile, [101]);
    assert!(matches!(
        &sheet(&stated).kind,
        SheetMetalKind::Wall {
            thickness: None,
            side: None,
            rule: None,
            ..
        }
    ));
}

/// A Face scope whose source carrier 100 holds the source pairs of `members`.
fn face_document(members: &[u32]) -> Document {
    let mut document = Document::new([scope(DesignFeatureKind::Face)]);
    let member = |record: &u32| {
        cadmpeg_core::json!({
            "record_index": record,
            "byte_offset": 500,
            "class_tag": "300",
            "persistent_identity": {
                "local_id": 1,
                "local_id_offset": 521,
                "asset_id": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
                "asset_id_offset": 533,
                "context_id": "11111111-2222-4333-8444-555555555555",
                "context_id_offset": 609,
                "tail_slot_present": false,
                "tail_slot_offset": 685,
                "next_record_index": record + 1,
                "next_byte_offset": 690,
            },
        })
    };
    document.records.design_face_source_groups = vec![json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:face-source-group#100"),
        "scope_record_index": SCOPE,
        "carrier_reference_ordinal": 0,
        "carrier_record_index": 100,
        "carrier_byte_offset": 300,
        "carrier_class_tag": "302",
        "carrier_frame_length": 100,
        "paired_record_index": 100,
        "paired_byte_offset": 400,
        "paired_class_tag": "303",
        "source_reference_offsets": (0..members.len()).map(|ordinal| 320 + 11 * ordinal).collect::<Vec<_>>(),
        "source_members": members.iter().map(member).collect::<Vec<_>>(),
    }))
    .unwrap()];
    document
}

#[test]
fn a_face_feature_is_a_wall_over_its_source_records() {
    let (stated, profile) = wall(&face_document(&[101, 102]));
    assert!(stated.marked);
    assert_eq!(profile, [101, 102]);
}

/// A Face whose one source pair holds the sketch-profile operand 102 over
/// Sketch `0_42`, with a region selection; and that Sketch.
fn face_over_a_sketch() -> (Document, cadmpeg_ir::design::ids::SketchId) {
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use crate::records::topology::sketch_profile::{
        DesignSketchProfileOperand, DesignSketchProfileOperandDraft,
    };
    let mut document = face_document(&[101]);
    let selection = cadmpeg_core::json!({
        "record_index": 103, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    let operand = DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        scope_reference_ordinal: 1,
        record_index: 102,
        byte_offset: 300,
        class_tag: "308".to_owned().try_into().unwrap(),
        asset_id: "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 330,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        entity_reference_offset: 420,
        compact_tail_flags: None,
        region_selection: Some(json::from_value(selection).unwrap()),
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 520,
    })
    .unwrap();
    document.records.design_face_source_groups[0].source_profiles = vec![Some(operand)];
    document
        .records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#42"),
            scope_record_index: None,
            entity_id: "0_42".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 42,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    let sketch = crate::design_v11::extrude::tests::add_sketch(&mut document);
    (document, sketch)
}

#[test]
fn a_face_wall_profile_names_the_regions_that_its_source_operand_selects() {
    let (mut document, sketch) = face_over_a_sketch();
    let region = cadmpeg_core::json!({
        "outer": [{"entity": "f3d:model:sketch-entity#rim"}],
        "holes": [[{"entity": "f3d:model:sketch-entity#rim", "reversed": true}]]
    });
    document.records.design_parameter_scopes[0].profile_regions =
        json::from_value(cadmpeg_core::json!([{
            "record_index": 102, "selected": {"sketch": sketch, "regions": [region]}
        }]))
        .unwrap();
    let stated = document.stated();
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected a wall")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    let PickTarget::SketchRegion {
        sketch: held,
        region: stated,
    } = &picks.as_slice()[0].target
    else {
        panic!("expected a region, got {:?}", picks.as_slice()[0].target)
    };
    assert_eq!(*held, sketch);
    assert_eq!(*stated, json::from_value(region).unwrap());
}

#[test]
fn a_face_wall_profile_without_bound_regions_stays_within_its_sketch() {
    let (document, _) = face_over_a_sketch();
    let stated = document.stated();
    assert!(stated.lost("the regions of the profile selection"));
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected a wall")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    assert!(matches!(
        picks.as_slice()[0].target,
        PickTarget::Native {
            within: Some(NativeOwner::Sketch(_))
        }
    ));
    assert_eq!(names(profile), [102]);
}

fn flange_operation(mode: &str, edges: u32, owners: &[u32]) -> serde_json::Value {
    let mut value = cadmpeg_core::json!({
        "edge_wrapper_record_indices": (0..edges).map(|edge| 90 + edge).collect::<Vec<_>>(),
        "edge_group_record_indices": (0..edges).map(|edge| 100 + 10 * edge).collect::<Vec<_>>(),
        "edge_operand_record_indices": (0..edges).map(|edge| 103 + 10 * edge).collect::<Vec<_>>(),
        "aggregate_group_record_index": 200,
        "aggregate_operand_record_indices": (0..edges).map(|edge| 203 + edge).collect::<Vec<_>>(),
        "height_owner_record_index": 20,
        "angle_owner_record_index": 30,
        "width_mode": mode,
        "width_distance_owner_record_indices": owners,
        "settings_record_index": SETTINGS,
        "thickness_copy": 0.25,
        "thickness_copy_offset": 0,
        "reference_side_code": 4,
        "height_datum": "inner_faces",
        "bend_position": "adjacent",
    });
    if mode == "two_sides_per_edge" {
        value["width_distance_owner_record_indices_by_edge"] =
            cadmpeg_core::json!(owners.chunks(2).collect::<Vec<_>>());
    }
    value
}

fn flange_scope(value: serde_json::Value) -> DesignScopePayload {
    DesignScopePayload::EdgeFlange(DesignEdgeFlangeScope::Legacy(
        json::from_value(value).unwrap(),
    ))
}

/// Two edge groups, and owners 20 of 40 mm, 30 of 1.5 rad, and 40, 50, 60 and
/// 70 of 1, 2, 3 and 4 mm.
fn flange_document(payload: DesignScopePayload) -> Document {
    ruled(Document::new([scope(payload)]))
        .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
        .owners([
            (20, 4.0),
            (30, 1.5),
            (40, 0.1),
            (50, 0.2),
            (60, 0.3),
            (70, 0.4),
        ])
}

fn flange(stated: &Stated) -> &Flange {
    let SheetMetalKind::Flange(flange) = &sheet(stated).kind else {
        panic!("expected a flange")
    };
    flange
}

#[test]
fn an_edge_flange_states_its_operands_in_their_roles() {
    let stated = flange_document(flange_scope(flange_operation("full_edge", 1, &[]))).stated();
    assert!(stated.noted(F3dLossCode::EdgeStoredRadiusInsideAssumed));
    assert!(stated.noted(F3dLossCode::EdgeCachedParameterAssumed));
    assert!(stated.complete());
    let flange = flange(&stated);
    assert_eq!(names(&flange.edges), [101]);
    assert_eq!(
        flange.height,
        Some(FlangeHeight::Distance(length_mm(40.0).unwrap()))
    );
    assert_eq!(flange.angle, mm(1.5, Angle::new));
    assert_eq!(flange.width, Some(FlangeWidth::Full));
    assert_eq!(flange.bend.radius, mm(2.5, NonNegativeLength::new));
    assert_eq!(flange.bend.radius_side, Some(RadiusSide::Inside));
    assert_eq!(flange.rule, Some(rule_id()));
    assert_eq!(flange.height_datum, Some(HeightDatum::InnerSharp));
    assert_eq!(flange.position, Some(BendPosition::AtEdge));
    assert!(sheet(&stated).native_options.is_empty());
}

#[test]
fn the_width_of_an_edge_flange_follows_its_mode() {
    let setback = |value| mm(value, NonNegativeLength::new);
    for (mode, edges, owners, width) in [
        (
            "symmetric",
            1,
            vec![40],
            FlangeWidth::Centered {
                width: length_mm(1.0),
            },
        ),
        (
            "two_sides",
            1,
            vec![40, 50],
            FlangeWidth::FromEnds {
                first: setback(1.0),
                second: setback(2.0),
            },
        ),
        (
            "symmetric_per_edge",
            2,
            vec![40, 50],
            FlangeWidth::CenteredPerEdge(vec![length_mm(1.0), length_mm(2.0)]),
        ),
        (
            "two_sides_per_edge",
            2,
            vec![40, 50, 60, 70],
            FlangeWidth::PerEdge(vec![
                [length_mm(1.0), length_mm(2.0)],
                [length_mm(3.0), length_mm(4.0)],
            ]),
        ),
    ] {
        let stated = flange_document(flange_scope(flange_operation(mode, edges, &owners))).stated();
        assert!(stated.complete(), "{mode}");
        assert_eq!(flange(&stated).width, Some(width));
    }
    let stated = flange_document(flange_scope(flange_operation("symmetric", 1, &[80]))).stated();
    assert!(stated.lost("a value of the width") && stated.marked);
}

#[test]
fn edge_offsets_are_a_native_option_of_a_flange() {
    let mut value = flange_operation("two_sides_per_edge", 2, &[40, 50, 60, 70]);
    value["width_parameter_source"] = cadmpeg_core::json!("edge_offset");
    let stated = flange_document(flange_scope(value)).stated();
    assert!(stated.lost("the width") && stated.marked);
    let NativeOption::List(offsets) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:flange_boundary_offsets")]
    else {
        panic!("expected a list")
    };
    assert_eq!(
        *offsets,
        [1.0, 2.0, 3.0, 4.0].map(|value| NativeOption::Length(mm(value, Length::new).unwrap()))
    );
}

#[test]
fn incomplete_edge_offsets_do_not_charge_discarded_cached_values() {
    let mut value = flange_operation("two_sides_per_edge", 2, &[40, 50, 60, 70]);
    value["width_parameter_source"] = cadmpeg_core::json!("edge_offset");
    let mut document = flange_document(flange_scope(value));
    document
        .records
        .design_parameter_owners
        .retain(|owner| owner.record_index() != 50);
    let stated = document.stated();
    assert!(!sheet(&stated)
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:flange_boundary_offsets")));
    assert!(!stated.losses.iter().any(|loss| loss.code
        == F3dLossCode::EdgeCachedParameterAssumed.kind()
        && loss.message.contains("owner record 40")));
}

#[test]
fn a_flange_up_to_an_object_states_its_target_and_offset() {
    let mut value = flange_operation("full_edge", 1, &[]);
    value["height_extent"] = cadmpeg_core::json!({"kind": "to_object", "value": {
        "target_group_record_index": 120,
        "target_operand_record_index": 121,
        "offset_owner_record_index": 40,
        "reference_record_indices": [122, 123],
    }});
    let stated = flange_document(flange_scope(value)).stated();
    assert!(stated.complete());
    let Some(FlangeHeight::UpTo { target, offset }) = &flange(&stated).height else {
        panic!("expected a target")
    };
    assert_eq!(names(target), [121]);
    assert_eq!(*offset, mm(1.0, Length::new));
    assert_eq!(flange(&stated).height_datum, None);
    assert_eq!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:height_datum")],
        NativeOption::Integer(Dimension::Literal(1))
    );
}

#[test]
fn a_reference_framed_flange_up_to_an_object_states_no_distance() {
    let located = |value| Some(Located { value, offset: 0 });
    let stored = DesignReferenceEdgeFlange {
        height_owner: located(20),
        height_offset_owner: located(40),
        height_target_group: located(120),
        flipped: Some(Located {
            value: true,
            offset: 0,
        }),
        ..DesignReferenceEdgeFlange::default()
    };
    let stated = flange_document(DesignScopePayload::EdgeFlange(
        DesignEdgeFlangeScope::ReferenceFramed(stored),
    ))
    .groups([group(2, 120, &[121], DesignOperandRole::ROLE_0X21)])
    .stated();
    let Some(FlangeHeight::UpTo { target, offset }) = &flange(&stated).height else {
        panic!("expected a target")
    };
    assert_eq!(names(target), [121]);
    assert_eq!(*offset, mm(1.0, Length::new));
    assert!(stated.lost("the flipped side of the wall"));
    assert_eq!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:flange_flipped")],
        NativeOption::Bool(Dimension::Literal(true))
    );
}

#[test]
fn an_unnamed_height_datum_beside_an_object_is_charged() {
    let located = |value| Some(Located { value, offset: 0 });
    for (code, charged) in [(1, false), (2, false), (3, false), (4, true)] {
        let stored = DesignReferenceEdgeFlange {
            height_owner: located(20),
            height_offset_owner: located(40),
            height_target_group: located(120),
            height_datum: located(code),
            ..DesignReferenceEdgeFlange::default()
        };
        let stated = flange_document(DesignScopePayload::EdgeFlange(
            DesignEdgeFlangeScope::ReferenceFramed(stored),
        ))
        .groups([group(2, 120, &[121], DesignOperandRole::ROLE_0X21)])
        .stated();
        assert_eq!(stated.lost("the height datum"), charged, "{code}");
        assert_eq!(
            sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:height_datum")],
            NativeOption::Integer(Dimension::Literal(i64::from(code)))
        );
    }
}

#[test]
fn a_height_target_in_a_group_of_another_role_states_no_height() {
    let located = |value| Some(Located { value, offset: 0 });
    let stored = DesignReferenceEdgeFlange {
        height_owner: located(20),
        height_offset_owner: located(40),
        height_target_group: located(110),
        ..DesignReferenceEdgeFlange::default()
    };
    let stated = flange_document(DesignScopePayload::EdgeFlange(
        DesignEdgeFlangeScope::ReferenceFramed(stored),
    ))
    .stated();
    assert!(stated.lost("the height"));
    assert_eq!(flange(&stated).height, None);
}

#[test]
fn an_unread_flange_with_an_object_offset_states_no_height() {
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let document = |role: &str| {
        flange_document(DesignScopePayload::EdgeFlange(
            DesignEdgeFlangeScope::Unresolved,
        ))
        .parameter(
            "FlangeHeight",
            length.clone(),
            ParameterValue::Number(real(5.0)),
        )
        .parameter(role, length.clone(), ParameterValue::Number(real(3.0)))
        .stated()
    };
    let bounded = document("ToObjectOffset");
    assert!(bounded.lost("the height"));
    assert_eq!(flange(&bounded).height, None);
    assert!(matches!(
        flange(&document("BendRadius")).height,
        Some(FlangeHeight::Distance(_))
    ));
}

#[test]
fn an_unread_member_of_a_flange_is_marked() {
    for (field, value, operand) in [
        ("height_owner_record_index", 80, "the height"),
        ("angle_owner_record_index", 80, "the angle"),
        ("settings_record_index", 80, "the sheet-metal rule"),
    ] {
        let mut operation = flange_operation("full_edge", 1, &[]);
        operation[field] = cadmpeg_core::json!(value);
        let stated = flange_document(flange_scope(operation)).stated();
        assert!(stated.lost(operand) && stated.marked, "{operand}");
    }
    let mut operation = flange_operation("full_edge", 1, &[]);
    operation["height_datum"] = cadmpeg_core::json!({"unknown": 9});
    let stated = flange_document(flange_scope(operation)).stated();
    assert!(stated.lost("the height datum") && stated.marked);
}

#[test]
fn an_unnamed_bend_position_is_a_native_option() {
    let mut operation = flange_operation("full_edge", 1, &[]);
    operation["bend_position"] = cadmpeg_core::json!({"unknown": 9});
    let stated = flange_document(flange_scope(operation)).stated();
    assert!(stated.complete());
    assert_eq!(flange(&stated).position, None);
    assert_eq!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_position")],
        NativeOption::Integer(Dimension::Literal(9))
    );
}

#[test]
fn a_flange_or_hem_scalar_that_is_not_the_rule_thickness_is_charged() {
    // The scopes store 2.5 mm.
    for (thickness, differs) in [(0.25, false), (0.2, true)] {
        for mut document in [
            flange_document(flange_scope(flange_operation("full_edge", 1, &[]))),
            hem_document(
                DesignHemParameterOwners::GapLength {
                    gap_owner_record_index: 40,
                    length_owner_record_index: 50,
                },
                None,
            ),
        ] {
            document.records.design_sheet_metal_settings = vec![settings(Some(thickness))];
            assert_eq!(
                document
                    .stated()
                    .noted(F3dLossCode::SheetMetalScopeScalarNotThickness),
                differs
            );
        }
    }
}

#[test]
fn a_flange_keeps_the_scalar_that_neither_its_radius_nor_its_rule_states() {
    let name = cadmpeg_ir::codec_name!("f3d:flange_scope_scalar");
    // The scope stores 2.5 mm.
    for (thickness, bend_radius, own_radius, stated) in [
        (Some(0.2), true, false, true),
        (Some(0.25), true, false, false),
        (None, true, false, true),
        (Some(0.2), false, false, false),
        (Some(0.2), false, true, true),
    ] {
        let mut rule = settings_with_rule_values();
        rule.rule_thickness = settings(thickness).rule_thickness;
        if !bend_radius {
            rule.rule_bend_radius = None;
        }
        let mut document = flange_document(flange_scope(flange_operation("full_edge", 1, &[])));
        document.records.design_sheet_metal_settings = vec![rule];
        if own_radius {
            document = document.parameter(
                "BendRadius",
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(4.0)),
            );
        }
        let flange = document.stated();
        assert_eq!(
            sheet(&flange).native_options.get(&name),
            stated
                .then(|| NativeOption::Length(mm(2.5, Length::new).unwrap()))
                .as_ref(),
            "{thickness:?} {bend_radius} {own_radius}"
        );
    }
}

#[test]
fn a_hem_states_its_scalar_where_no_rule_thickness_equals_it() {
    for (thickness, stated) in [(None, true), (Some(0.25), false), (Some(0.2), true)] {
        let owners = DesignHemParameterOwners::GapLength {
            gap_owner_record_index: 40,
            length_owner_record_index: 50,
        };
        let mut document = hem_document(owners, Some(DesignHemGapForm::Flat));
        document.records.design_sheet_metal_settings = vec![settings(thickness)];
        let hem = document.stated();
        assert_eq!(
            sheet(&hem)
                .native_options
                .get(&cadmpeg_ir::codec_name!("f3d:hem_scope_scalar")),
            stated
                .then(|| NativeOption::Length(mm(2.5, Length::new).unwrap()))
                .as_ref()
        );
    }
}

#[test]
fn a_flange_without_its_own_bend_radius_takes_that_of_its_rule() {
    let mut document = flange_document(flange_scope(flange_operation("full_edge", 1, &[])));
    document.records.design_sheet_metal_settings = vec![settings_with_rule_values()];
    let stated = document.stated();
    assert!(stated.complete());
    assert!(!stated.noted(F3dLossCode::EdgeStoredRadiusInsideAssumed));
    assert_eq!(flange(&stated).bend.radius, None);
    assert_eq!(flange(&stated).rule, Some(rule_id()));

    let named = document
        .parameter(
            "BendRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(4.0)),
        )
        .stated();
    assert!(matches!(
        flange(&named).bend.radius,
        Some(Dimension::Parameter(_))
    ));
}

#[test]
fn a_resolved_bend_radius_replaces_the_stored_one() {
    let mut operation = flange_operation("full_edge", 2, &[]);
    operation["resolved_bend_radius"] = cadmpeg_core::json!(1.75);
    let stated = flange_document(flange_scope(operation)).stated();
    assert!(stated.complete());
    assert_eq!(
        flange(&stated).bend.radius,
        mm(1.75, NonNegativeLength::new)
    );
    let radius = json::to_value(length_mm(1.75)).unwrap();
    assert_eq!(stated.inexact(), [(radius, Exactness::Derived)]);

    let mut operation = flange_operation("full_edge", 2, &[]);
    operation["resolved_bend_radius"] = cadmpeg_core::json!(1.75);
    let named = flange_document(flange_scope(operation))
        .parameter(
            "BendRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(2.0)),
        )
        .stated();
    assert!(named.marks.is_empty());
}

#[test]
fn a_flange_whose_bend_radius_is_zero_keeps_its_operands() {
    let stated = flange_document(flange_scope(flange_operation("full_edge", 1, &[])))
        .parameter(
            "BendRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(0.0)),
        )
        .stated();
    assert!(stated.complete());
    let flange = flange(&stated);
    assert_eq!(names(&flange.edges), [101]);
    assert_eq!(flange.bend.radius, None);
    assert!(matches!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_radius")],
        NativeOption::Length(Dimension::Parameter(_))
    ));
}

#[test]
fn a_flange_with_an_unread_edge_is_marked() {
    let located = |value| Some(Located { value, offset: 0 });
    let edge = |group| DesignReferenceFlangeEdge {
        group,
        ..DesignReferenceFlangeEdge::default()
    };
    let stated = |groups: [Option<Located<u32>>; 2]| {
        flange_document(DesignScopePayload::EdgeFlange(
            DesignEdgeFlangeScope::ReferenceFramed(DesignReferenceEdgeFlange {
                edges: groups.map(edge).to_vec(),
                ..DesignReferenceEdgeFlange::default()
            }),
        ))
        .stated()
    };
    let read = stated([located(100), located(110)]);
    assert!(!read.lost("an edge of the flange"));
    assert_eq!(names(&flange(&read).edges), [101, 111]);
    let unread = stated([located(100), None]);
    assert!(unread.marked && unread.lost("an edge of the flange"));
    assert_eq!(names(&flange(&unread).edges), [101]);
}

#[test]
fn a_reference_framed_flange_keeps_its_boundaries_as_options() {
    let located = |value| Some(Located { value, offset: 0 });
    let stored = DesignReferenceEdgeFlange {
        bend_position: located(4),
        edge_count: located(1),
        height_datum: located(3),
        radius_control: Some(Located {
            value: PositiveReal::new(0.25).unwrap(),
            offset: 0,
        }),
        angle_owner: located(30),
        height_owner: located(20),
        settings: located(SETTINGS),
        edges: vec![DesignReferenceFlangeEdge {
            group: located(100),
            first_owner: located(40),
            second_owner: located(50),
            first_boundary: located(110),
            second_boundary: located(120),
            ..DesignReferenceFlangeEdge::default()
        }],
        ..DesignReferenceEdgeFlange::default()
    };
    let stated = flange_document(DesignScopePayload::EdgeFlange(
        DesignEdgeFlangeScope::ReferenceFramed(stored),
    ))
    .stated();
    assert!(stated.lost("the width") && stated.marked);
    assert!(stated.noted(F3dLossCode::EdgeSignedOffsetsAssumed));
    assert!(stated.noted(F3dLossCode::EdgeTangentDatumAssumed));
    let flange = flange(&stated);
    assert_eq!(names(&flange.edges), [101]);
    assert_eq!(
        flange.height,
        Some(FlangeHeight::Distance(length_mm(40.0).unwrap()))
    );
    assert_eq!(flange.width, None);
    assert_eq!(flange.height_datum, Some(HeightDatum::TangentToBend));
    assert_eq!(flange.position, Some(BendPosition::TangentToSide));
    let options = &sheet(&stated).native_options;
    assert_eq!(
        options[&cadmpeg_ir::codec_name!("f3d:flange_boundary_offsets")],
        NativeOption::List(
            [1.0, 2.0]
                .map(|value| NativeOption::Length(mm(value, Length::new).unwrap()))
                .to_vec()
        )
    );
    let NativeOption::List(boundaries) =
        &options[&cadmpeg_ir::codec_name!("f3d:flange_boundaries")]
    else {
        panic!("expected a list")
    };
    let boundaries = boundaries
        .iter()
        .flat_map(|boundary| match boundary {
            NativeOption::Selection(selection) => names(selection),
            _ => panic!("expected a selection"),
        })
        .collect::<Vec<_>>();
    assert_eq!(boundaries, [111, 120]);
}

fn hem_document(owners: DesignHemParameterOwners, gap_form: Option<DesignHemGapForm>) -> Document {
    let mut document = flange_document(DesignScopePayload::Hem(Some(DesignHemOperation {
        bend_position: crate::records::feature::sheet_metal::SheetMetalHemBendPosition::Adjacent,
        flipped: true,
        edge_wrapper_record_index: 90,
        edge_group_record_index: 100.try_into().unwrap(),
        aggregate_group_record_index: 200.try_into().unwrap(),
        parameter_owners: owners,
        settings_record_index: SETTINGS,
        thickness_copy: PositiveReal::new(0.25).unwrap(),
        thickness_copy_offset: 0,
        gap_form,
    })));
    document.records.design_sheet_metal_settings = vec![settings(None)];
    document
}

fn hem_of(owners: DesignHemParameterOwners, gap_form: Option<DesignHemGapForm>) -> Stated {
    hem_document(owners, gap_form).stated()
}

fn form(stated: &Stated) -> &HemForm {
    let SheetMetalKind::Hem(hem) = &sheet(stated).kind else {
        panic!("expected a hem")
    };
    assert_eq!(names(&hem.edges), [101]);
    assert_eq!(hem.side, Some(HemSide::OppositeFace));
    assert_eq!(hem.position, Some(BendPosition::AtEdge));
    assert_eq!(hem.rule, Some(rule_id()));
    &hem.form
}

#[test]
fn a_hem_states_the_form_that_its_owners_and_bends_show() {
    let owners = || DesignHemParameterOwners::GapLength {
        gap_owner_record_index: 40,
        length_owner_record_index: 50,
    };
    let (gap, length) = (length_mm(1.0), length_mm(2.0));
    for (gap_form, expected) in [
        (
            DesignHemGapForm::Flat,
            HemForm::Flat {
                length: length.clone(),
                length_basis: None,
                gap: mm(1.0, NonNegativeLength::new),
            },
        ),
        (
            DesignHemGapForm::Open,
            HemForm::Open {
                length: length.clone(),
                length_basis: None,
                gap: gap.clone(),
            },
        ),
    ] {
        let stated = hem_of(owners(), Some(gap_form));
        assert!(stated.complete());
        assert_eq!(*form(&stated), expected);
        let form = json::to_value(expected).unwrap();
        assert_eq!(stated.inexact(), [(form, Exactness::Derived)]);
    }
    let stated = hem_of(owners(), None);
    assert!(stated.marks.is_empty());
    assert!(stated.lost("a flat or an open hem") && stated.marked);
    assert!(matches!(form(&stated), HemForm::Native(_)));
    let options = &sheet(&stated).native_options;
    for (name, value) in [
        (cadmpeg_ir::codec_name!("f3d:hem_gap"), 1.0),
        (cadmpeg_ir::codec_name!("f3d:hem_length"), 2.0),
    ] {
        assert_eq!(
            options[&name],
            NativeOption::Length(mm(value, Length::new).unwrap())
        );
    }

    let stated = hem_of(
        DesignHemParameterOwners::RadiusAngle {
            radius_owner_record_index: 40,
            angle_owner_record_index: 30,
        },
        None,
    );
    assert!(stated.complete());
    assert_eq!(
        *form(&stated),
        HemForm::Rolled {
            radius: gap.clone(),
            angle: mm(1.5, Angle::new),
        }
    );

    let stated = hem_of(
        DesignHemParameterOwners::GapLengthRadius {
            gap_owner_record_index: 40,
            length_owner_record_index: 50,
            radius_owner_record_index: 80,
        },
        None,
    );
    assert!(stated.lost("the radius") && stated.marked);
    assert_eq!(
        *form(&stated),
        HemForm::Teardrop {
            radius: None,
            length,
            gap,
        }
    );
}

#[test]
fn a_contour_flange_keeps_its_values_as_options() {
    let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
        "operation": {"value": 3, "offset": 0},
        "carrier": {"value": 120, "offset": 0},
        "inline_thickness": {"value": 0.2, "offset": 0},
        "travel": {
            "owner": {"value": 20, "offset": 0},
            "direction": {"value": {"x": 0.0, "y": 0.0, "z": 1.0}, "offset": 0},
        },
    }))
    .unwrap();
    let stated = flange_document(DesignScopePayload::ContourFlange(Some(stored))).stated();
    assert!(stated.lost("the bend radius"));
    for code in [
        F3dLossCode::ContourCachedOwnerDistanceAssumed,
        F3dLossCode::ContourOwnerVectorDirectionAssumed,
        F3dLossCode::ContourInlineThicknessAssumed,
    ] {
        assert!(stated.noted(code));
    }
    let sheet = sheet(&stated);
    assert!(
        matches!(&sheet.kind, SheetMetalKind::Native(name) if name.as_str() == "f3d:ContourFlange")
    );
    let options = &sheet.native_options;
    for (name, value) in [
        (cadmpeg_ir::codec_name!("f3d:contour_flange_distance"), 40.0),
        (cadmpeg_ir::codec_name!("f3d:contour_flange_thickness"), 2.0),
    ] {
        assert_eq!(
            options[&name],
            NativeOption::Length(mm(value, Length::new).unwrap())
        );
    }
    assert!(matches!(
        options[&cadmpeg_ir::codec_name!("f3d:contour_flange_direction")],
        NativeOption::Vector(direction) if direction.z == 1.0
    ));
    let NativeOption::Selection(profile) =
        &options[&cadmpeg_ir::codec_name!("f3d:contour_flange_profile")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(profile), [120]);
}

#[test]
fn a_contour_flange_under_a_rule_assumes_that_it_takes_the_radius_of_the_rule() {
    for values_assumed in [false, true] {
        let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
            "operation": {"value": 3, "offset": 0},
            "rule": {
                "record_index": 160,
                "reference_assumed": false,
                "values_assumed": values_assumed,
                "bend_radius": {"value": 0.5, "offset": 0},
                "thickness": {"value": 0.2, "offset": 0},
                "k_factor": {"value": 0.44, "offset": 0},
            },
        }))
        .unwrap();
        let name = cadmpeg_ir::codec_name!("f3d:contour_flange_rule_radius");
        let document = || flange_document(DesignScopePayload::ContourFlange(Some(stored.clone())));
        let ruled = document().stated();
        assert_eq!(
            sheet(&ruled).native_options.get(&name),
            Some(&NativeOption::Length(mm(5.0, Length::new).unwrap()))
        );
        assert!(ruled.noted(F3dLossCode::ContourRuleRadiusAssumed));
        assert_eq!(
            ruled.noted(F3dLossCode::ContourMaterialScalarFactorAssumed),
            values_assumed
        );
        let own = document()
            .parameter(
                "BendRadius",
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(4.0)),
            )
            .stated();
        assert_eq!(sheet(&own).native_options.get(&name), None);
        assert!(!own.noted(F3dLossCode::ContourRuleRadiusAssumed));
    }
}

#[test]
fn an_unfold_leaves_its_references_unread_and_names_their_groups() {
    let stored: DesignUnfoldOperation = json::from_value(cadmpeg_core::json!({
        "control": {"value": 1, "offset": 0},
        "prefix_end": 80,
        "bend_group": {"value": 100, "offset": 0},
        "settings": {"value": SETTINGS, "offset": 0},
        "wrapper": {"value": 90, "offset": 0},
        "stationary_group": {"value": 110, "offset": 0},
    }))
    .unwrap();
    let stated = flange_document(DesignScopePayload::Unfold(Some(stored))).stated();
    assert!(stated.marked && stated.lost("the neutral-axis factor"));
    assert!(stated.noted(F3dLossCode::UnfoldAllBendsFlagAssumed));
    assert!(stated.noted(F3dLossCode::UnfoldSelectionSlotsAssumed));
    let SheetMetalKind::Unfold {
        fixed: Some(fixed),
        bends: Some(BendSet::Selected(bends)),
    } = &sheet(&stated).kind
    else {
        panic!("expected an unfold")
    };
    for (selection, record) in [(fixed, 110), (bends, 100)] {
        assert!(matches!(selection.picks, Picks::Unread));
        assert_eq!(
            selection.native.as_ref().unwrap().as_slice(),
            [format!("{STREAM}:group#{record}")]
        );
    }
    assert_eq!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:unfold_all_bends")],
        NativeOption::Bool(Dimension::Literal(true))
    );
}

#[test]
fn an_unfold_charges_the_rule_reference_only_when_it_states_the_factor() {
    let mut stored: DesignUnfoldOperation = json::from_value(cadmpeg_core::json!({
        "control": {"value": 1, "offset": 0}, "prefix_end": 80,
        "bend_group": {"value": 100, "offset": 0},
        "settings": {"value": SETTINGS, "offset": 0},
        "wrapper": {"value": 90, "offset": 0},
        "stationary_group": {"value": 110, "offset": 0},
        "rule_record_index": 160, "rule_reference_assumed": true
    }))
    .unwrap();
    let without = flange_document(DesignScopePayload::Unfold(Some(stored.clone()))).stated();
    assert!(!without.noted(F3dLossCode::UnfoldSettingsRuleReferenceAssumed));
    stored.rule_k_factor = Some(Located {
        value: real(0.4),
        offset: 0,
    });
    let with = flange_document(DesignScopePayload::Unfold(Some(stored))).stated();
    assert!(with.noted(F3dLossCode::UnfoldSettingsRuleReferenceAssumed));
}

#[test]
fn a_refold_names_the_operations_of_its_group() {
    let stored: DesignRefoldOperation = json::from_value(cadmpeg_core::json!({
        "group_record_index": 120,
        "group_byte_offset": 0,
        "group_paired_byte_offset": 0,
        "members": [{"value": 5, "offset": 0}, {"value": SCOPE, "offset": 11}],
        "preceding_unfolds": [5],
    }))
    .unwrap();
    let stated = Document::new([
        scope(DesignScopePayload::Refold(Some(stored))),
        scope_at(DesignScopePayload::Unfold(None), 5),
    ])
    .stated();
    assert!(stated.lost("the bends") && stated.marked);
    let NativeOption::OrderedSelection(group) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:refold_group")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(group), [5, i64::from(SCOPE)]);
}

/// A Bend scope with one bend-line record for each line group, angle owner and
/// line position of `links`. No link leaves the records unread.
fn bend_scope(references: &[u32], links: &[(u32, u32, u32)]) -> DesignParameterScope {
    use crate::records::feature::sheet_metal::fold::{DesignBendLine, DesignBendOperation};
    let mut bend = scope(DesignFeatureKind::Bend);
    if !references.is_empty() {
        bend = referring(bend, references);
    }
    let DesignScopePayloadMut::Bend(slot) = bend.payload_mut() else {
        panic!("a bend scope")
    };
    let at = |value| Located { value, offset: 0 };
    let lines = links
        .iter()
        .map(|(line_group, angle_owner, position)| DesignBendLine {
            record: at(line_group + 8),
            control_bytes: Located {
                value: [1, 0].into(),
                offset: 0,
            },
            line_position: at(*position),
            angle_owner: at(*angle_owner),
            line_group: at(*line_group),
        })
        .collect::<Vec<_>>();
    *slot = (!lines.is_empty()).then_some(DesignBendOperation { lines });
    bend
}

#[test]
fn a_bend_states_its_line_and_one_positive_angle() {
    let angle = ValueKind::Quantity(Quantity::ANGLE);
    let document = |angles: &[f64]| {
        let document = Document::new([bend_scope(&[], &[(100, 105, 1)])])
            .groups([
                group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
                group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
            ])
            .parameter(
                "BendRadius",
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(2.0)),
            );
        angles.iter().fold(document, |document, value| {
            document.parameter(
                "BendAngle",
                angle.clone(),
                ParameterValue::Number(real(*value)),
            )
        })
    };
    let bend = |stated: &Stated| {
        let SheetMetalKind::Bend {
            line,
            angle,
            radius,
            radius_side,
            ..
        } = &sheet(stated).kind
        else {
            panic!("expected a bend")
        };
        assert_eq!(names(line), [101]);
        assert!(radius.is_some());
        assert_eq!(*radius_side, Some(RadiusSide::Inside));
        angle.clone()
    };
    let stated = document(&[1.5]).stated();
    assert!(stated.complete());
    assert!(matches!(bend(&stated), Some(Dimension::Parameter(_))));
    let NativeOption::Selection(stationary) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_stationary")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(stationary), [111]);

    for angles in [&[-1.5][..], &[1.5, 0.5]] {
        let stated = document(angles).stated();
        assert!(stated.complete());
        assert_eq!(bend(&stated), None);
        let NativeOption::List(values) =
            &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_angle")]
        else {
            panic!("expected a list")
        };
        assert_eq!(values.len(), angles.len());
    }
    assert!(document(&[]).stated().lost("the angle"));
}

/// A two-line bend whose first line group picks the record that sorts last. Its
/// angle owners, one parameter each, stand at `owners` of the reference table.
/// Each link names a line group and an angle owner.
fn two_line_bend(
    references: &[u32],
    owners: [(u32, f64); 2],
    links: Option<[(u32, u32); 2]>,
) -> Stated {
    use crate::design_v11::parameters::OwnerPlace;
    let links = links.map(|links| links.map(|(group, owner)| (group, owner, 1)));
    let links = links.as_ref().map_or(&[][..], |links| &links[..]);
    let mut document = Document::new([bend_scope(references, links)]).groups([
        group(0, 110, &[111], DesignOperandRole::ROLE_0X10),
        group(2, 200, &[203], DesignOperandRole::ROLE_0X21),
        group(5, 300, &[103], DesignOperandRole::ROLE_0X21),
    ]);
    for (ordinal, (owner, value)) in (0..).zip(owners) {
        document = document.parameter(
            "BendAngle",
            ValueKind::Quantity(Quantity::ANGLE),
            ParameterValue::Number(real(value)),
        );
        let native = format!("{STREAM}:design-parameter#{owner}");
        document.parameters.last_mut().unwrap().native_ref = native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: (STREAM.to_owned(), SCOPE),
                ordinal,
                owner_index: owner,
                evaluated: real(value),
            },
        );
    }
    document
        .parameter(
            "BendRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(2.0)),
        )
        .stated()
}

/// The operand that a bend without one known position of its lines leaves out.
const POSITION: &str = "the position of the lines in the bend";

#[test]
fn a_bend_states_its_zone_where_its_lines_store_one_known_position() {
    let bend = |positions: &[u32]| {
        let groups = [(200, 203), (300, 303)].into_iter().zip(0..);
        let groups = groups
            .take(positions.len().max(1))
            .map(|((record, pick), ordinal)| {
                group(ordinal, record, &[pick], DesignOperandRole::ROLE_0X21)
            })
            .chain([group(5, 110, &[111], DesignOperandRole::ROLE_0X10)]);
        let links = [(200, 205), (300, 305)].into_iter().zip(positions);
        let links = links
            .map(|((group, owner), position)| (group, owner, *position))
            .collect::<Vec<_>>();
        let stated = Document::new([bend_scope(&[], &links)])
            .groups(groups)
            .stated();
        let SheetMetalKind::Bend { zone, .. } = &sheet(&stated).kind else {
            panic!("expected a bend")
        };
        (*zone, stated.lost(POSITION))
    };
    for (position, zone) in [
        (0, BendZone::MovingSide),
        (1, BendZone::Centered),
        (2, BendZone::FixedSide),
    ] {
        assert_eq!(bend(&[position]), (Some(zone), false));
        assert_eq!(bend(&[position; 2]), (Some(zone), false));
    }
    for unstated in [&[][..], &[3], &[0, 2], &[1, 3], &[3, 3]] {
        assert_eq!(bend(unstated), (None, true), "{unstated:?}");
    }
}

/// The parameter ids that `f3d:bend_angle` lists.
fn listed_angles(stated: &Stated) -> Vec<String> {
    let NativeOption::List(values) =
        &sheet(stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_angle")]
    else {
        panic!("expected a list")
    };
    values
        .iter()
        .map(|value| match value {
            NativeOption::Angle(Dimension::Parameter(id)) => id.to_string(),
            other => panic!("expected an angle parameter, got {other:?}"),
        })
        .collect()
}

#[test]
fn each_angle_of_a_two_line_bend_stands_with_its_line() {
    let lines = cadmpeg_ir::codec_name!("f3d:bend_lines");
    let references = [110, 111, 200, 203, 205, 300, 103, 305];
    let owners = [(305, 1.0), (205, 0.5)];
    let agreeing = Some([(300, 305), (200, 205)]);
    let stated = two_line_bend(&references, owners, agreeing);
    assert!(stated.complete());
    assert!(!stated.noted(F3dLossCode::BendLineOwnerOrderAssumed));
    let SheetMetalKind::Bend { line, angle, .. } = &sheet(&stated).kind else {
        panic!("expected a bend")
    };
    assert_eq!((names(line), angle), (vec![103, 203], &None));
    let NativeOption::OrderedSelection(ordered) = &sheet(&stated).native_options[&lines] else {
        panic!("expected an ordered selection")
    };
    assert_eq!(names(ordered), [203, 103]);
    assert_eq!(
        listed_angles(&stated),
        ["f3d:model:parameter#1", "f3d:model:parameter#0"]
    );

    for links in [
        None,
        Some([(200, 305), (300, 205)]),
        Some([(200, 205), (300, 306)]),
    ] {
        let assumed = two_line_bend(&references, owners, links);
        assert_eq!(assumed.complete(), links.is_some());
        assert_eq!(assumed.lost(POSITION), links.is_none());
        assert!(assumed.noted(F3dLossCode::BendLineOwnerOrderAssumed));
        assert_eq!(listed_angles(&assumed), listed_angles(&stated));
    }

    // The table gives no angle to the first line.
    let references = [110, 111, 200, 203, 300, 103, 205, 305];
    let linked = two_line_bend(&references, owners, agreeing);
    assert!(linked.complete());
    assert!(!linked.noted(F3dLossCode::BendLineOwnerOrderAssumed));
    assert_eq!(listed_angles(&linked), listed_angles(&stated));

    let unpaired = two_line_bend(&references, owners, None);
    assert!(unpaired.lost("the line of each angle"));
    assert!(!sheet(&unpaired).native_options.contains_key(&lines));
    assert_eq!(listed_angles(&unpaired).len(), 2);
}

#[test]
fn each_stored_side_selects_its_normal_side() {
    use crate::records::feature::sheet_metal::DesignFlangeSide;
    use crate::records::identity::Located;
    for (stored, expected) in [
        (DesignFlangeSide::SideOne, NormalSide::Along),
        (DesignFlangeSide::SideTwo, NormalSide::Against),
        (DesignFlangeSide::Centered, NormalSide::Symmetric),
    ] {
        for read in [true, false] {
            let mut document = base_flange_document(read);
            document.records.design_parameter_scopes[0].flange_side = Some(Located {
                value: stored,
                offset: 45,
            });
            let (stated, _) = wall(&document);
            assert!(!stated.noted(F3dLossCode::BaseFlangeSideAssumed));
            assert!(
                matches!(&sheet(&stated).kind, SheetMetalKind::Wall { side: Some(side), .. } if *side == expected),
                "{stored:?} read={read}"
            );
        }
    }
}

#[test]
fn stored_side_selects_the_thickness_direction() {
    each_stored_side_selects_its_normal_side();
}

#[test]
fn base_face_projects_each_stored_side() {
    for (stored, expected) in [
        (DesignFlangeSide::SideOne, NormalSide::Along),
        (DesignFlangeSide::SideTwo, NormalSide::Against),
        (DesignFlangeSide::Centered, NormalSide::Symmetric),
    ] {
        let mut face_scope = scope(DesignFeatureKind::Face);
        crate::design::test_support::name_scope_references(&mut face_scope, [SETTINGS]);
        let mut document = Document::new([face_scope]);
        document.records.design_parameter_scopes[0].flange_side = Some(Located {
            value: stored,
            offset: 45,
        });
        document.records.design_sheet_metal_settings = vec![settings(Some(0.125))];
        let (stated, _) = wall(&document);
        assert!(matches!(&sheet(&stated).kind,
            SheetMetalKind::Wall { side: Some(side), rule: Some(rule), .. }
            if *side == expected && *rule == rule_id()));
        crate::test_support::with_decode_context(|ctx| {
            let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
            let rules = rules(ctx, &document.records, &definitions, &mut Vec::new()).unwrap();
            assert_eq!(rules[0].thickness, length_mm(1.25));
        });
    }
}

#[test]
fn unread_operation_keeps_the_profile_and_owned_rule_thickness() {
    let mut document = base_flange_document(false);
    crate::design::test_support::name_scope_references(
        &mut document.records.design_parameter_scopes[0],
        [100, 101, SETTINGS],
    );
    document.records.design_sheet_metal_settings = vec![settings(Some(0.125))];
    let (stated, profile) = wall(&document);
    assert_eq!(profile, [101]);
    assert!(matches!(&sheet(&stated).kind,
        SheetMetalKind::Wall { thickness: None, side: None, rule: Some(rule), .. }
        if *rule == rule_id()));
    assert!(!stated.noted(F3dLossCode::SheetThicknessUnruled));
    crate::test_support::with_decode_context(|ctx| {
        let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
        let rules = rules(ctx, &document.records, &definitions, &mut Vec::new()).unwrap();
        assert_eq!(rules[0].thickness, length_mm(1.25));
    });
}

#[test]
fn unread_thickness_and_side_keep_the_readable_profile() {
    let (stated, profile) = wall(&base_flange_document(false));
    assert_eq!(profile, [101]);
    assert!(matches!(
        &sheet(&stated).kind,
        SheetMetalKind::Wall {
            thickness: None,
            side: None,
            ..
        }
    ));
    assert!(!stated.noted(F3dLossCode::SheetThicknessUnruled));
}

#[test]
fn unread_profile_keeps_fixed_form_thickness_and_side() {
    let mut document = base_flange_document(true);
    let DesignScopePayloadMut::BaseFlange(slot) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("base flange")
    };
    slot.as_mut()
        .unwrap()
        .base_flange_operation
        .as_mut()
        .unwrap()
        .thickness = PositiveReal::new(0.2).unwrap();
    document.records.design_construction_operand_groups.clear();
    let (stated, _) = wall(&document);
    let SheetMetalKind::Wall {
        profile,
        thickness,
        side,
        ..
    } = &sheet(&stated).kind
    else {
        panic!("base flange")
    };
    assert!(matches!(profile.picks, Picks::Unread));
    assert_eq!(*thickness, length_mm(2.0));
    assert_eq!(*side, Some(NormalSide::Along));
    assert!(stated.noted(F3dLossCode::SheetThicknessUnruled));
}

fn sketch_region_selection(
    entity_ids: &[cadmpeg_ir::design::ids::SketchEntityId],
) -> cadmpeg_ir::design::selection::SketchRegion {
    cadmpeg_ir::design::selection::SketchRegion {
        outer: entity_ids
            .iter()
            .map(|entity| cadmpeg_ir::design::selection::BoundaryUse {
                entity: entity.clone(),
                reversed: Some(false),
                fragment: None,
            })
            .collect(),
        holes: Vec::new(),
    }
}

fn sketch_profile_operand_for_region(
    record_index: u32,
) -> crate::records::topology::sketch_profile::DesignSketchProfileOperand {
    json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal": 0,
        "record_index": record_index,
        "byte_offset": 400,
        "class_tag": "266",
        "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
        "asset_id_offset": 430,
        "entity_id": "0_42",
        "entity_suffix": 42,
        "entity_reference_offset": 480,
        "region_selection": {
            "record_index": record_index + 3,
            "byte_offset": 560,
            "class_tag": "327",
            "region_count_offset": 596,
            "regions": [{
                "member_count_offset": 600,
                "members": [{
                    "kind": 2,
                    "kind_offset": 604,
                    "curve_primary_id": 100,
                    "curve_primary_id_offset": 608,
                    "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                    "incidence_words_offset": 612,
                }],
            }],
            "companion_class_tag": "260",
            "companion_byte_offset": 640,
        },
        "paired_class_tag": "259",
        "paired_byte_offset": 520,
    }))
    .unwrap()
}

fn with_sketch_and_curves(
    mut document: Document,
    curve_ids: &[u64],
) -> (
    Document,
    cadmpeg_ir::design::ids::SketchId,
    Vec<cadmpeg_ir::design::ids::SketchEntityId>,
) {
    use crate::records::sketch_geometry::SketchCurveIdentity;
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;

    let placement = DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:placement#42"),
        scope_record_index: None,
        entity_id: "0_42".to_owned().try_into().unwrap(),
        visibility: None,
        display_name: None,
        class_tag: "277".to_owned().try_into().unwrap(),
        record_index: 20,
        paired_class_tag: "277".to_owned().try_into().unwrap(),
    };
    let sketch_id = crate::record_ids::neutral_sketch_id(&placement);
    document.records.design_sketch_placements.push(placement);
    let mut entities = Vec::new();
    let mut entity_ids = Vec::new();
    for (ordinal, &curve_id) in curve_ids.iter().enumerate() {
        let entity_id = crate::ids::neutral_sketch_curve_id(&sketch_id, curve_id, 0);
        entity_ids.push(entity_id.clone());
        let x0 = f64::from(u32::try_from(ordinal).unwrap());
        let x1 = x0 + 1.0;
        let curve = PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(x0, 0.0)).unwrap(),
            end: FinitePoint2::new(Point2::new(x1, 0.0)).unwrap(),
        };
        let native_id = format!("{STREAM}:sketch-curve-identity#{curve_id}");
        entities.push(SketchEntity {
            id: entity_id,
            sketch: sketch_id.clone(),
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: Some(cadmpeg_ir::ids::Identity::new(native_id.clone()).unwrap()),
        });
        document
            .records
            .sketch_curve_identities
            .push(SketchCurveIdentity {
                id: native_id,
                record_index: u32::try_from(30 + ordinal).unwrap(),
                owner_reference: Some(42),
                geometry_group: None,
                class_tag: "450".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: std::num::NonZeroU64::new(curve_id).unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            });
    }
    document.sketches.records.push(Sketch {
        loops: Vec::new(),
        id: sketch_id.clone(),
        owner: document.id(),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    });
    document.sketches.entities = entities;
    (document, sketch_id, entity_ids)
}

#[test]
fn a_base_flange_with_sketch_region_profile_projects_neutral_sketch_region() {
    use crate::records::feature::swept_selection::{DesignProfileRegions, DesignSelectedRegions};
    let (mut document, sketch_id, entity_ids) =
        with_sketch_and_curves(ruled(base_flange_document(true)), &[100]);
    let operand = sketch_profile_operand_for_region(101);
    let region = sketch_region_selection(&entity_ids);
    let DesignScopePayloadMut::BaseFlange(base_flange) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("expected base flange")
    };
    base_flange.as_mut().unwrap().base_flange_profile = Some(operand);
    document.records.design_parameter_scopes[0].profile_regions = vec![DesignProfileRegions {
        record_index: 101,
        selected: DesignSelectedRegions {
            sketch: sketch_id.clone(),
            regions: vec![region.clone()],
        },
    }];
    let stated = document.stated();
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected wall")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick")
    };
    assert_eq!(
        pick.target,
        PickTarget::SketchRegion {
            sketch: sketch_id,
            region,
        }
    );
}

#[test]
fn an_unresolved_base_flange_profile_stays_within_sketch_and_loses_regions() {
    let (mut document, sketch_id, _) =
        with_sketch_and_curves(ruled(base_flange_document(true)), &[100]);
    let operand = sketch_profile_operand_for_region(101);
    let DesignScopePayloadMut::BaseFlange(base_flange) =
        document.records.design_parameter_scopes[0].payload_mut()
    else {
        panic!("expected base flange")
    };
    base_flange.as_mut().unwrap().base_flange_profile = Some(operand);
    let stated = document.stated();
    assert!(stated.lost("the regions of the profile selection"));
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected wall")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick")
    };
    assert_eq!(
        pick.target,
        PickTarget::Native {
            within: Some(NativeOwner::Sketch(sketch_id)),
        }
    );
}

#[test]
fn a_face_deduplicates_repeated_resolved_sketch_regions() {
    use crate::records::feature::swept_selection::{DesignProfileRegions, DesignSelectedRegions};
    let (mut document, sketch_id, entity_ids) = with_sketch_and_curves(
        ruled(Document::new([scope_at(DesignScopePayload::Face, SCOPE)])),
        &[100, 101],
    );
    let member_json = |record_index: u32, local_id: u64| {
        let base = 400 + u64::from(record_index) * 200;
        cadmpeg_core::json!({
            "record_index": record_index,
            "byte_offset": base,
            "class_tag": "384",
            "persistent_identity": {
                "local_id": local_id,
                "local_id_offset": base + 21,
                "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "asset_id_offset": base + 33,
                "context_id": "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d",
                "context_id_offset": base + 109,
                "next_record_index": record_index + 1,
                "next_byte_offset": base + 190,
            }
        })
    };
    document.records.design_face_source_groups = vec![json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:face-source-group#100"),
        "scope_record_index": SCOPE,
        "carrier_reference_ordinal": 0,
        "carrier_record_index": 100,
        "carrier_byte_offset": 300,
        "carrier_class_tag": "517",
        "carrier_frame_length": 40,
        "paired_record_index": 100,
        "paired_byte_offset": 340,
        "paired_class_tag": "265",
        "source_reference_offsets": [310, 325],
        "source_members": [member_json(102, 1), member_json(106, 2)],
    }))
    .unwrap()];
    document.records.design_face_source_groups[0].source_profiles = vec![
        Some(sketch_profile_operand_for_region(102)),
        Some(sketch_profile_operand_for_region(106)),
    ];
    let first = sketch_region_selection(&entity_ids[..1]);
    let second = sketch_region_selection(&entity_ids[1..]);
    document.records.design_parameter_scopes[0].profile_regions = vec![
        DesignProfileRegions {
            record_index: 102,
            selected: DesignSelectedRegions {
                sketch: sketch_id.clone(),
                regions: vec![first.clone()],
            },
        },
        DesignProfileRegions {
            record_index: 106,
            selected: DesignSelectedRegions {
                sketch: sketch_id.clone(),
                regions: vec![first.clone(), second.clone()],
            },
        },
    ];
    let stated = document.stated();
    let SheetMetalKind::Wall { profile, .. } = &sheet(&stated).kind else {
        panic!("expected wall")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::SketchRegion {
            sketch: sketch_id.clone(),
            region: first,
        }
    );
    assert_eq!(
        picks.as_slice()[1].target,
        PickTarget::SketchRegion {
            sketch: sketch_id,
            region: second,
        }
    );
}

/// The selection at `record` of the curve `curve_id` of sketch 42.
fn curve_selection(
    ordinal: u32,
    record: u32,
    curve_id: u64,
) -> crate::records::topology::entity_selection::DesignEntitySelectionOperand {
    use crate::records::topology::entity_selection::{
        DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
    };
    DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
        id: format!("{STREAM}:entity#{record}"),
        scope_record_index: SCOPE,
        group_record_index: 100,
        group_member_ordinal: ordinal,
        record_index: record,
        byte_offset: u64::from(record) * 100,
        class_tag: "494".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: u64::from(record) * 100 + 20,
        context_id: "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: u64::from(record) * 100 + 60,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: record + 3,
        identity_record_offset: u64::from(record) * 100 + 100,
        primary_identity: 42,
        primary_identity_offset: u64::from(record) * 100 + 129,
        secondary: Some(crate::records::identity::DesignSecondaryIdentity {
            identity: Located {
                value: curve_id,
                offset: u64::from(record) * 100 + 137,
            },
            curve_identity: None,
        }),
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: record + 4,
        next_byte_offset: u64::from(record) * 100 + 145,
    })
    .unwrap()
}

#[test]
fn a_contour_flange_with_profile_entity_group_resolves_sketch_entities() {
    let stored: DesignContourFlangeOperation = json::from_value(cadmpeg_core::json!({
        "operation": {"value": 3, "offset": 0},
        "carrier": {"value": 120, "offset": 0},
        "inline_thickness": {"value": 0.2, "offset": 0},
    }))
    .unwrap();
    let base = Document::new([scope_at(
        DesignScopePayload::ContourFlange(Some(stored)),
        SCOPE,
    )])
    .groups([group(0, 100, &[101, 105], DesignOperandRole::PROFILE)]);
    let (mut document, _, entity_ids) = with_sketch_and_curves(base, &[100, 101]);
    document.records.design_entity_selection_operands =
        vec![curve_selection(0, 101, 100), curve_selection(1, 105, 101)];
    let stated = document.stated();
    let NativeOption::Selection(profile) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:contour_flange_profile")]
    else {
        panic!("expected a selection")
    };
    let Picks::Named(picks) = &profile.picks else {
        panic!("expected named picks")
    };
    assert_eq!(
        picks
            .as_slice()
            .iter()
            .map(|pick| &pick.target)
            .collect::<Vec<_>>(),
        [
            &PickTarget::SketchEntity(entity_ids[0].clone()),
            &PickTarget::SketchEntity(entity_ids[1].clone()),
        ]
    );
}

/// Put a point of a spatial sketch in the place of the one planar line of
/// `sketches`, with the same native record.
fn move_to_spatial_sketch(sketches: &mut crate::design_v11::sketch::Sketches) -> PickTarget {
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SketchEntity, SpatialCurve};
    let id = SpatialSketchEntityId::mint("synthetic:test:spatial-entity#line").unwrap();
    let entity = sketches.entities.remove(0);
    let point = cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0);
    let point = cadmpeg_ir::units::FinitePoint3::new(point).unwrap();
    sketches.spatial_entities.push(SketchEntity {
        id: id.clone(),
        sketch: SpatialSketchId::mint("synthetic:test:spatial-sketch#one").unwrap(),
        definition: EntityDefinition::Free(SpatialCurve::Point(point)),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: entity.native_ref,
    });
    PickTarget::SpatialSketchEntity(id)
}

#[test]
fn a_bend_line_carries_no_witness_of_an_edge_with_an_equal_identity() {
    use crate::design_v11::body::tests::{edge_at, entity, state};
    let interior =
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(60.0, 20.0, 2.0))
            .unwrap();
    // The line is on a planar sketch, on a spatial sketch, or not read.
    for (curve, spatial) in [(100, false), (100, true), (999, false)] {
        let mut bend = scope(DesignFeatureKind::Bend);
        bend.try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
        bend.input_states = vec![state(4, vec![edge_at(31, interior)])];
        let base = Document::new([bend]).groups([group(
            0,
            100,
            &[101, 105],
            DesignOperandRole::ROLE_0X21,
        )]);
        let (mut document, sketch, entity_ids) = with_sketch_and_curves(base, &[100]);
        let target = if curve != 100 {
            PickTarget::Native {
                within: Some(cadmpeg_ir::design::selection::NativeOwner::Sketch(sketch)),
            }
        } else if spatial {
            move_to_spatial_sketch(&mut document.sketches)
        } else {
            PickTarget::SketchEntity(entity_ids[0].clone())
        };
        let mut line = curve_selection(0, 101, curve);
        line.resolved_edge_slot = Some(31);
        let edge = entity(105, 42, Some(31));
        document.records.design_entity_selection_operands = vec![line, edge];
        let stated = document.stated();
        assert!(!stated.noted(F3dLossCode::FeatureSelectionSketchOrBodyAssumed));
        let SheetMetalKind::Bend { line, .. } = &sheet(&stated).kind else {
            panic!("expected a bend")
        };
        let Picks::Named(picks) = &line.picks else {
            panic!("expected named picks")
        };
        let (lines, edges): (Vec<_>, Vec<_>) = picks
            .as_slice()
            .iter()
            .partition(|pick| pick.target == target);
        let ([line], [edge]) = (lines.as_slice(), edges.as_slice()) else {
            panic!("expected one line and one edge")
        };
        assert_eq!(line.witness, None);
        assert_eq!(
            edge.witness.as_ref().and_then(|witness| witness.point),
            Some(interior)
        );
    }
}
