// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{
    assert_only_code, code_count, decode, iges_arena, record_where, source_tag, strict_rejection,
    GLOBAL_V5_0,
};

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::unknown::part::Cause;

use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::bounded_associativity_forms_file;
use crate::test_support::test_drawing_and_trimming::legacy_mixed_single_parent_file;
use crate::test_support::test_drawing_and_trimming::legacy_perforated_plane_file;
use crate::test_support::test_drawing_and_trimming::test_legacy_plane_children::{
    legacy_dangling_only_child_single_parent_file, legacy_unlinked_child_single_parent_file,
    positive_plane_single_parent_file_with_children,
};
use crate::test_support::test_owned::owned_test_file;
use crate::test_support::test_owned::owned_test_file_with_global;
use crate::test_support::test_owned::OwnedTestEntity;
use crate::test_support::test_solids_and_structure::attribute_instance_ignored_structures_file;
use crate::test_support::test_solids_and_structure::closure_property_file;
use crate::test_support::test_solids_and_structure::dimension_property_forms_file;
use crate::test_support::test_solids_and_structure::drawing_metadata_property_forms_file;
use crate::test_support::test_solids_and_structure::grid_property_file;
use crate::test_support::test_solids_and_structure::group_type_property_file;
use crate::test_support::test_solids_and_structure::invalid_drilled_hole_layer_order_file;
use crate::test_support::test_solids_and_structure::lep_property_forms_file;
use crate::test_support::test_solids_and_structure::structure_target_rules_file;
use crate::test_support::test_solids_and_structure::text_score_property_forms_file;
use cadmpeg_ir::topology::LoopBoundaryRole;
mod bounded_planes;
mod dialect;
mod network;

#[test]
fn decode_reports_an_unresolvable_required_trailing_back_pointer() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(402, 1, "GROUP", "00000200", "402,1,3;"),
        OwnedTestEntity::new(116, 0, "MEMBER", "00000000", "116,0,0,0,0,1,99,0;"),
    ]);
    let pointer_offset = bytes
        .windows(6)
        .position(|window| window == b",1,99,")
        .unwrap()
        + 3;
    let result = decode(bytes);
    let native = result.ir().native.namespace_any("iges").unwrap();
    let member = native.arenas()["entities"]
        .iter()
        .find(|entity| entity.id() == "iges:entity:directory#3")
        .unwrap();

    assert!(member.fields().unwrap()["association_links"]
        .as_array()
        .unwrap()
        .is_empty());
    let reference = &member.fields().unwrap()["references"][0];
    assert_eq!(reference["kind"], "parameter");
    assert_eq!(reference["parameter_index"], 6);
    assert_eq!(reference["raw_pointer"], 99);
    assert_eq!(reference["resolution"], "dangling");
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.message.contains("D3 Parameter pointer 99"))
        .unwrap();
    assert_eq!(loss.code, IgesLossCode::PointerUnresolved.kind());
    assert_eq!(
        loss.provenance.as_ref().unwrap().offset,
        cadmpeg_core::decode::u64_from_index(pointer_offset)
    );
}

#[test]
fn strict_decode_refuses_an_unresolved_pointer_loss() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(402, 1, "GROUP", "00000200", "402,1,3;"),
        OwnedTestEntity::new(116, 0, "MEMBER", "00000000", "116,0,0,0,0,1,99,0;"),
    ]);
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;

    let rejection = strict_rejection(bytes, &options);
    assert_eq!(
        rejection.loss().code.to_string(),
        IgesLossCode::PointerUnresolved.kind().to_string()
    );
}

#[test]
fn decode_reports_an_ambiguous_required_trailing_back_pointer_boundary() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(402, 1, "GROUP", "00000200", "402,1,3;"),
        OwnedTestEntity::new(999, 0, "MEMBER", "00000000", "999,0,0,0,0,1,0,2,7,9;"),
    ]);
    let result = decode(bytes);

    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::ParameterBoundaryAmbiguous.kind())
        .expect("ambiguous required group boundary loss");
    assert!(loss.message.contains("2 structural"));
    assert_eq!(source_tag(loss), Some("directory_entry:D3"));
    let member = result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|entity| entity.id() == "iges:entity:directory#3")
        .unwrap();
    assert_eq!(
        crate::test_support::native_parameters(&result, member)
            .as_array()
            .unwrap()
            .len(),
        10
    );
}

#[test]
fn type322_attribute_list_value_follows_the_declared_dialect() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    for (global, expected_version) in [(&global_v4[..], "4.0"), (&global_v5[..], "5.0")] {
        let result = decode(owned_test_file_with_global(
            &[OwnedTestEntity::new(
                322,
                0,
                "ATTRDEF",
                "00000000",
                "322,4HMETA,5,1,10,1,1;",
            )],
            global,
        ));
        assert_eq!(
            result.report().dialects().unwrap().primary().declared()["effective_version"],
            expected_version
        );
        let definition = &result.ir().native.namespace_any("iges").unwrap().arenas()
            ["attribute_table_definitions"][0];
        assert_eq!(definition.fields().unwrap()["attribute_list_type"], 5);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::EntityOutsideEnvelope.kind()),
            expected_version == "4.0"
        );
    }
}

#[test]
fn type322_requires_unique_bounded_attribute_types_in_v5() {
    for parameters in [
        "322,4HATTR,1,1,-1,1,1;",
        "322,4HATTR,1,1,10000,1,1;",
        "322,4HATTR,1,2,10,1,1,10,1,1;",
    ] {
        let result = decode(owned_test_file_with_global(
            &[OwnedTestEntity::new(
                322, 0, "ATTRDEF", "00000200", parameters,
            )],
            GLOBAL_V5_0,
        ));
        assert!(
            code_count(result.report(), IgesLossCode::EntityNotProjected) > 0,
            "invalid Type 322 Attribute Type was admitted: {parameters}"
        );
    }
}

#[test]
fn decode_ignores_nonnegative_attribute_instance_structure_values() {
    let result = decode(attribute_instance_ignored_structures_file());
    let instances = iges_arena(&result, "attribute_table_instances");

    assert_eq!(instances.len(), 2);
    for instance in instances {
        assert!(instance.fields().unwrap()["definition"].is_null());
        assert!(instance.fields().unwrap()["rows"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    for sequence in [3, 5] {
        let entity = iges_arena(&result, "entities")
            .iter()
            .find(|entity| entity.id() == format!("iges:entity:directory#{sequence}"))
            .unwrap();
        assert!(entity.fields().unwrap()["references"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}

#[test]
fn decode_validates_structure_targets_by_source_entity() {
    let result = decode(structure_target_rules_file());
    let entities = &result.ir().native.namespace_any("iges").unwrap().arenas()["entities"];
    let reference = |sequence: u32| {
        let entity = entities
            .iter()
            .find(|entity| entity.id() == format!("iges:entity:directory#{sequence}"))
            .unwrap();
        entity.fields().unwrap()["references"][0].clone()
    };

    let attribute = reference(3);
    assert_eq!(attribute["resolution"], "wrong_type");
    assert_eq!(attribute["expected"], "type-322-form-0");
    let associativity = reference(7);
    assert_eq!(associativity["resolution"], "resolved");
    assert_eq!(associativity["expected"], "type-302-matching-form");
    let wrong_associativity = reference(11);
    assert_eq!(wrong_associativity["resolution"], "wrong_type");
    let macro_instance = reference(15);
    assert_eq!(macro_instance["resolution"], "resolved");
    assert_eq!(macro_instance["expected"], "type-306-or-type-416");
    let wrong_owner = reference(17);
    assert_eq!(wrong_owner["resolution"], "wrong_type");
    assert_eq!(wrong_owner["expected"], "structure-not-permitted");

    let reference_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::PointerUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(reference_losses.len(), 3);
    assert!(reference_losses.iter().all(|loss| {
        loss.provenance.as_ref().is_some_and(|provenance| {
            provenance
                .tag
                .as_deref()
                .is_some_and(|tag| tag.starts_with('D'))
        })
    }));

    let attribute_instance = result.ir().native.namespace_any("iges").unwrap().arenas()
        ["attribute_table_instances"]
        .first()
        .unwrap();
    assert!(attribute_instance.fields().unwrap()["definition"].is_null());
}

#[test]
fn decode_admits_v4_region_fill_property() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = decode(owned_test_file_with_global(
        &[OwnedTestEntity::new(
            406,
            4,
            "REGFILL",
            "00000000",
            "406,2,1,0;",
        )],
        GLOBAL_V4,
    ));
    let property = &result.ir().native.namespace_any("iges").unwrap().arenas()["properties"][0];
    assert_eq!(property.fields().unwrap()["form"], 4);
    assert_eq!(property.fields().unwrap()["property_kind"], "region_fill");
    assert_eq!(property.fields().unwrap()["fill_code"], 1);
    assert_eq!(property.fields().unwrap()["obsolete_pointer"], 0);
    assert!(result.report().losses.is_empty(), "{:#?}", result.report());
}

#[test]
fn decode_rejects_descending_drilled_hole_layer_range() {
    let result = decode(invalid_drilled_hole_layer_order_file());
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .unwrap();
    assert_eq!(source_tag(loss), Some("directory_entry:D1"));
}

#[test]
fn decode_rejects_nonstandard_type406_form19_pattern_code() {
    let result = decode(owned_test_file(&[OwnedTestEntity::new(
        406,
        19,
        "LFPC",
        "00000000",
        "406,1,13;",
    )]));

    assert!(code_count(result.report(), IgesLossCode::EntityNotProjected) > 0);
}

#[test]
fn decode_rejects_unknown_type406_form24_functional_level_identifier() {
    let result = decode(owned_test_file(&[OwnedTestEntity::new(
        406,
        24,
        "LAYERMAP",
        "00000000",
        "406,5,1,1,3HTOP,0,8HSIGNAL_C;",
    )]));

    assert!(code_count(result.report(), IgesLossCode::EntityNotProjected) > 0);
}

#[test]
fn decode_types_grid_group_and_lep_property_forms() {
    let decode = |bytes| decode(bytes);
    let grid = decode(grid_property_file());
    let property = &grid.ir().native.namespace_any("iges").unwrap().arenas()["properties"][0];
    assert_eq!(
        property.fields().unwrap()["property_kind"],
        "uniform_rectangular_grid"
    );
    assert_eq!(
        property.fields().unwrap()["owners"][0],
        "iges:entity:directory#5"
    );
    assert!(
        grid.report().losses.is_empty(),
        "{:#?}",
        grid.report().losses
    );

    let group = decode(group_type_property_file());
    let property = &group.ir().native.namespace_any("iges").unwrap().arenas()["properties"][0];
    assert_eq!(property.fields().unwrap()["associativity_type"], 5);
    assert_eq!(
        property.fields().unwrap()["owners"][0],
        "iges:entity:directory#3"
    );
    assert!(
        group.report().losses.is_empty(),
        "{:#?}",
        group.report().losses
    );

    let lep = decode(lep_property_forms_file());
    let properties = &lep.ir().native.namespace_any("iges").unwrap().arenas()["properties"];
    let property = |form| {
        properties
            .iter()
            .find(|value| value.fields().unwrap()["form"] == form)
            .unwrap()
    };
    assert_eq!(
        property(24).fields().unwrap()["definitions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        property(25).fields().unwrap()["levels"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(property(26).fields().unwrap()["function_code"], 5);
    assert_eq!(
        property(26).fields().unwrap()["owners"][0],
        "iges:entity:directory#5"
    );
    assert!(lep.report().losses.is_empty(), "{:#?}", lep.report().losses);
}

#[test]
fn decode_types_dimension_drawing_text_and_closure_properties() {
    let decode = |bytes| decode(bytes);
    let dimensions = decode(dimension_property_forms_file());
    let properties = &dimensions
        .ir()
        .native
        .namespace_any("iges")
        .unwrap()
        .arenas()["properties"];
    let property = |form| {
        properties
            .iter()
            .find(|property| property.fields().unwrap()["form"] == form)
            .expect("dimension property form exists")
            .fields()
            .unwrap()
    };
    let units = property(28);
    assert_eq!(units["property_kind"], "dimension_units");
    assert_eq!(units["secondary_position"], 0);
    assert_eq!(units["units_indicator"], 2);
    assert_eq!(units["character_set"], 1);
    assert_eq!(
        crate::test_support::native_bytes(&units["suffix"]),
        [77, 77]
    );
    assert_eq!(units["fraction_flag"], 0);
    assert_eq!(units["precision"], 3);
    let tolerance = property(29);
    assert_eq!(tolerance["property_kind"], "dimension_tolerance");
    assert_eq!(tolerance["secondary_flag"], 0);
    assert_eq!(tolerance["tolerance_type"], 2);
    assert_eq!(tolerance["placement"], 2);
    assert_eq!(tolerance["upper"], 0.1);
    assert_eq!(tolerance["lower"], -0.1);
    assert_eq!(tolerance["suppress_plus"], false);
    assert_eq!(tolerance["fraction_flag"], 0);
    assert_eq!(tolerance["precision"], 3);
    let display = property(30);
    assert_eq!(display["property_kind"], "dimension_display_data");
    assert_eq!(display["dimension_type"], 2);
    assert_eq!(display["label_position"], 1);
    assert_eq!(display["declared_character_set"], 1);
    assert_eq!(display["character_set"], 1);
    assert_eq!(
        crate::test_support::native_bytes(&display["label"]),
        [68, 73, 65]
    );
    assert_eq!(display["decimal_symbol"], 0);
    assert_eq!(
        display["declared_witness_line_angle"],
        std::f64::consts::FRAC_PI_2
    );
    assert_eq!(display["witness_line_angle"], std::f64::consts::FRAC_PI_2);
    assert_eq!(display["text_alignment"], 1);
    assert_eq!(display["text_level"], 0);
    assert_eq!(display["text_placement"], 0);
    assert_eq!(display["arrow_orientation"], 0);
    assert_eq!(display["initial_value"], 12.5);
    assert_eq!(display["supplemental_notes"][0]["position"], 1);
    assert_eq!(display["supplemental_notes"][0]["first_text"], 1);
    assert_eq!(display["supplemental_notes"][0]["last_text"], 1);
    let basic = property(31);
    assert_eq!(basic["property_kind"], "basic_dimension");
    assert_eq!(
        basic["corners"],
        cadmpeg_core::json!([[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]])
    );
    assert_only_code(&dimensions, IgesLossCode::EntityRetainedUnprojected);

    let drawing = decode(drawing_metadata_property_forms_file());
    let properties = &drawing.ir().native.namespace_any("iges").unwrap().arenas()["properties"];
    let approval = properties
        .iter()
        .find(|property| property.fields().unwrap()["form"] == 32)
        .expect("approval property")
        .fields()
        .unwrap();
    assert_eq!(approval["property_kind"], "drawing_sheet_approval");
    assert_eq!(
        crate::test_support::native_bytes(&approval["name"]),
        [74, 65, 78, 69]
    );
    assert_eq!(
        crate::test_support::native_bytes(&approval["organization"]),
        [69, 78, 71]
    );
    assert_eq!(
        crate::test_support::native_bytes(&approval["date"]),
        b"20260714.123456"
    );
    let sheet = properties
        .iter()
        .find(|property| property.fields().unwrap()["form"] == 33)
        .expect("sheet-id property")
        .fields()
        .unwrap();
    assert_eq!(sheet["property_kind"], "drawing_sheet_id");
    assert_eq!(sheet["sheet_number"], 2);
    assert_eq!(crate::test_support::native_bytes(&sheet["revision"]), [67]);
    assert!(
        drawing.report().losses.is_empty(),
        "{:#?}",
        drawing.report().losses
    );

    let scores = decode(text_score_property_forms_file());
    let properties = &scores.ir().native.namespace_any("iges").unwrap().arenas()["properties"];
    for (form, kind, first, last) in [(34, "underscore", 2, 4), (35, "overscore", 3, 5)] {
        let property = properties
            .iter()
            .find(|property| property.fields().unwrap()["form"] == form)
            .expect("text-score property")
            .fields()
            .unwrap();
        assert_eq!(property["property_kind"], kind);
        assert_eq!(property["ranges"][0]["text_index"], 1);
        assert_eq!(property["ranges"][0]["first_character"], first);
        assert_eq!(property["ranges"][0]["last_character"], last);
    }
    assert!(
        scores.report().losses.is_empty(),
        "{:#?}",
        scores.report().losses
    );

    let closure = decode(closure_property_file());
    let property = closure.ir().native.namespace_any("iges").unwrap().arenas()["properties"][0]
        .fields()
        .unwrap();
    assert_eq!(property["property_kind"], "closure");
    assert_eq!(property["u"], 0);
    assert_eq!(property["v"], 1);
    assert!(
        closure.report().losses.is_empty(),
        "{:#?}",
        closure.report().losses
    );
}

#[test]
fn decode_preserves_property_defaults_without_coercing_non_boolean_flags() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(406, 20, "HILITE", "00000000", "406,1,2;"),
        OwnedTestEntity::new(406, 21, "PICK", "00000000", "406,1,-1;"),
        OwnedTestEntity::new(406, 22, "GRID", "00000000", "406,9,2,2,2,0,0,1,1,1,1;"),
        OwnedTestEntity::new(406, 29, "TOL", "00000000", "406,8,0,2,2,0.1,-0.1,2,0,3;"),
        OwnedTestEntity::new(
            406,
            30,
            "DISPLAY",
            "00000000",
            "406,14,2,1,,3HDIA,0,,1,0,0,0,12.5,1,1,1,1;",
        ),
    ]);
    let result = decode(bytes);
    let properties = &result.ir().native.namespace_any("iges").unwrap().arenas()["properties"];
    let property = |form| {
        properties
            .iter()
            .find(|property| property.fields().unwrap()["form"] == form)
            .unwrap()
    };

    assert!(property(20).fields().unwrap()["highlighted"].is_null());
    assert!(property(21).fields().unwrap()["pickable"].is_null());
    assert!(property(22).fields().unwrap()["finite"].is_null());
    assert!(property(22).fields().unwrap()["lines"].is_null());
    assert!(property(22).fields().unwrap()["weighted"].is_null());
    assert!(property(29).fields().unwrap()["suppress_plus"].is_null());
    let display = property(30).fields().unwrap();
    assert!(display["declared_character_set"].is_null());
    assert_eq!(display["character_set"], 1);
    assert!(display["declared_witness_line_angle"].is_null());
    assert_eq!(display["witness_line_angle"], std::f64::consts::FRAC_PI_2);
}

#[test]
fn decode_types_bounded_predefined_associativity_roles() {
    let result = decode(bounded_associativity_forms_file());
    let associativities = iges_arena(&result, "associativities");
    assert_eq!(associativities.len(), 6);
    let parent = record_where(associativities, "kind", "single_parent");
    assert_eq!(
        parent.fields().unwrap()["parent"],
        "iges:entity:directory#9"
    );
    assert_eq!(parent.fields().unwrap()["declared_child_count"], 1);
    assert_eq!(
        parent.fields().unwrap()["children"][0],
        "iges:entity:directory#11"
    );
    let labels = record_where(associativities, "kind", "label_display");
    assert_eq!(
        labels.fields().unwrap()["placements"][0]["view"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        labels.fields().unwrap()["placements"][0]["text_location"][2],
        3.0
    );
    assert_eq!(
        labels.fields().unwrap()["placements"][0]["leader"],
        "iges:entity:directory#3"
    );
    let dimension = record_where(associativities, "kind", "dimensioned_geometry");
    assert_eq!(
        dimension.fields().unwrap()["dimension"],
        "iges:entity:directory#21"
    );
    assert_eq!(dimension.fields().unwrap()["declared_geometry_count"], 1);
    assert_eq!(
        dimension.fields().unwrap()["geometry"][0],
        "iges:entity:directory#9"
    );
    let planar = record_where(associativities, "kind", "planar");
    assert!(planar.fields().unwrap()["plane_transform"].is_null());
    assert_eq!(planar.fields().unwrap()["declared_entity_count"], 2);
    assert_eq!(
        planar.fields().unwrap()["entities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let external_index = record_where(associativities, "kind", "external_reference_index");
    assert_eq!(external_index.fields().unwrap()["declared_count"], 1);
    assert_eq!(
        crate::test_support::native_bytes(
            &external_index.fields().unwrap()["entries"][0]["symbolic_name"]
        ),
        [78, 65, 77, 69]
    );
    assert_eq!(
        external_index.fields().unwrap()["entries"][0]["entity"],
        "iges:entity:directory#9"
    );
    let mut codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    codes.sort();
    let mut expected = vec![
        IgesLossCode::EntityRetainedUnprojected.kind(),
        IgesLossCode::ViewScaleUnitAssumed.kind(),
    ];
    expected.sort();
    assert_eq!(codes, expected, "{:#?}", result.report().losses);
}

#[test]
fn positive_plane_child_does_not_make_the_parent_partial() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    for children in ["402,1,1,1,3;", "402,1,2,1,3,99;", "402,1,2,1,3,XX;"] {
        let result = decode(positive_plane_single_parent_file_with_children(
            global, children,
        ));
        let parent = result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.surface.as_str() == "iges:model:surface#D1")
            .expect("parent face");
        assert!(!parent.loops.is_partial());
        assert_eq!(parent.loops.stated().count(), 1);
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| !loss.message.contains("legacy single-parent plane hole")));
    }
}

#[test]
fn decode_projects_legacy_single_parent_plane_holes_in_v4_and_v5_profiles() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    for (version, global) in [("4.0", &global_v4[..]), ("5.0", &global_v5[..])] {
        let result = decode(legacy_perforated_plane_file(global));
        assert_eq!(
            result.ir().geometry.faces.len(),
            1,
            "IGES {version}: {:#?}",
            result.report().losses
        );
        let face = &result.ir().geometry.faces[0];
        assert_eq!(
            face.surface,
            "iges:model:surface#D1".try_into().expect("valid identity")
        );
        assert_eq!(face.loops.stated().count(), 2, "IGES {version}");
        let loop_roles = face
            .loops
            .stated()
            .map(|loop_id| face.loop_role(loop_id))
            .collect::<Vec<_>>();
        assert_eq!(
            loop_roles,
            vec![
                cadmpeg_ir::topology::LoopBoundaryRole::Outer,
                cadmpeg_ir::topology::LoopBoundaryRole::Inner,
            ],
            "IGES {version}"
        );
        assert!(result.report().losses.iter().all(|loss| {
            loss.code != IgesLossCode::EntityNotProjected.kind()
                || !loss.message.contains("IGES entity type 402 form 9")
        }));
        assert!(
            cadmpeg_check::validate::validate_neutral(result.ir())
                .expect("validate the neutral model")
                .is_ok(),
            "IGES {version} legacy hole topology is invalid"
        );
    }
}

/// A legacy hole whose plane is not coplanar with its parent: the parent
/// face keeps its outer loop and the hole's slot is given up, marking the
/// face partial (CADIR §3.3, §5.6).
#[test]
fn a_legacy_hole_that_fails_marks_its_parent_face_partial() {
    let file = String::from_utf8(legacy_perforated_plane_file(GLOBAL_V5_0))
        .unwrap()
        .replacen("108,0,0,1,0,7,", "108,0,1,0,0,7,", 1);
    let (roles, message) = legacy_face_with_a_lost_hole(file.into_bytes(), 1, Cause::Undecoded);
    assert_eq!(roles, [LoopBoundaryRole::Outer]);
    assert!(message.contains("not coplanar"), "{message}");
}

/// A legacy single-parent relation whose only child pointer names no entry
/// keeps its outer loop and gives up the dangling slot, marking the
/// relation face partial (CADIR §3.3, §5.6).
#[test]
fn a_legacy_relation_whose_only_child_pointer_dangles_marks_its_parent_face_partial() {
    let (roles, message) = legacy_face_with_a_lost_hole(
        legacy_dangling_only_child_single_parent_file(GLOBAL_V5_0),
        1,
        Cause::Unreadable,
    );
    assert_eq!(roles, [LoopBoundaryRole::Outer]);
    assert!(
        message.contains("child pointer 99 names no Directory entry"),
        "{message}"
    );
}

fn legacy_face_with_a_lost_hole(
    file: Vec<u8>,
    lost_slot: usize,
    cause: Cause,
) -> (Vec<LoopBoundaryRole>, String) {
    let result = decode(file);
    let stem = crate::ids::Stem::word_directory(crate::ids::Word::LegacySingleParent, 9_u32);
    let relation = crate::ids::face(&stem);
    let lost = crate::ids::r#loop(&stem.slot(lost_slot));
    let [face] = result.ir().geometry.faces.as_slice() else {
        panic!("one face: {:#?}", result.report().losses);
    };
    assert_eq!(face.id, relation);
    assert!(face.loops.is_partial(), "{:?}", face.loops);
    let roles = face
        .loops
        .stated()
        .map(|loop_id| face.loop_role(loop_id))
        .collect::<Vec<_>>();
    let charges = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cause.kind())
        .filter(|loss| {
            loss.message
                .ends_with(&format!("; marked=[{}]", relation.as_str()))
        })
        .collect::<Vec<_>>();
    let [charge] = charges.as_slice() else {
        panic!(
            "one charge names the lost hole: {:#?}",
            result.report().losses
        );
    };
    assert!(
        charge
            .message
            .starts_with(&format!("record {} ", lost.as_str())),
        "{}",
        charge.message
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
    (roles, charge.message.clone())
}

/// A legacy single-parent relation whose children are a Type 108 hole and a
/// point states the hole: the point bounds no hole of it, so the face states
/// its holes in partial form and the point's slot is given up naming the
/// face it marks (CADIR §3.3, §5.6).
#[test]
fn a_legacy_hole_beside_a_child_that_is_no_plane_keeps_the_hole() {
    let (roles, message) = legacy_face_with_a_lost_hole(
        legacy_mixed_single_parent_file(GLOBAL_V5_0),
        2,
        Cause::Undecoded,
    );
    assert_eq!(roles, [LoopBoundaryRole::Outer, LoopBoundaryRole::Inner]);
    assert!(message.contains("not a Type 108 plane"), "{message}");
}

/// A legacy single-parent relation one of whose Type 108 children carries
/// no association back pointer to it keeps the hole of its other child, and
/// gives up the slot of that child only (CADIR §3.3, §5.6).
#[test]
fn a_legacy_child_without_its_back_pointer_gives_up_only_its_slot() {
    let (roles, message) = legacy_face_with_a_lost_hole(
        legacy_unlinked_child_single_parent_file(GLOBAL_V5_0),
        2,
        Cause::Undecoded,
    );
    assert_eq!(roles, [LoopBoundaryRole::Outer, LoopBoundaryRole::Inner]);
    assert!(message.contains("Directory sequence 11"), "{message}");
    assert!(
        message.contains("carries no association back pointer"),
        "{message}"
    );
}

mod flow;
mod legacy_and_network;

#[test]
fn type406_form27_and_form12_with_noncanonical_subordinate_are_retained_and_unowned_form27_refused()
{
    // Owned Form 27 with Independent (00) subordinate switch -> retained with DirectoryMetadataNoncanonical
    let owned_f27 = decode(owned_test_file(&[
        OwnedTestEntity::new(116, 0, "PT", "00000000", "116,0,0,0,0,0,1,3;"),
        OwnedTestEntity::new(406, 27, "PROP", "01000000", "406,4,4HNAME,1,3,3HVAL;"),
    ]));
    assert_eq!(
        code_count(owned_f27.report(), IgesLossCode::EntityNotProjected),
        0,
        "{:#?}",
        owned_f27.report().losses
    );
    assert_eq!(
        code_count(
            owned_f27.report(),
            IgesLossCode::DirectoryMetadataNoncanonical
        ),
        1
    );

    // Unowned Form 27 remains refused
    let unowned_f27 = decode(owned_test_file(&[OwnedTestEntity::new(
        406,
        27,
        "PROP",
        "01000000",
        "406,4,4HNAME,1,3,3HVAL;",
    )]));
    assert_eq!(
        code_count(unowned_f27.report(), IgesLossCode::EntityNotProjected),
        1
    );

    // Unattached Form 12 with LogicallyDependent (02) subordinate switch -> retained with DirectoryMetadataNoncanonical
    let f12 = decode(owned_test_file(&[OwnedTestEntity::new(
        406,
        12,
        "FILES",
        "00020000",
        "406,1,8HBASE.IGS;",
    )]));
    assert_eq!(
        code_count(f12.report(), IgesLossCode::EntityNotProjected),
        0,
        "{:#?}",
        f12.report().losses
    );
    assert_eq!(
        code_count(f12.report(), IgesLossCode::DirectoryMetadataNoncanonical),
        1
    );
}

#[test]
fn type402_form1_and_form14_without_member_back_pointers_are_retained_with_noncanonical_warning() {
    for form in [1, 14] {
        let retained = decode(owned_test_file(&[
            OwnedTestEntity::new(402, form, "GROUP", "00000200", "402,1,3;"),
            OwnedTestEntity::new(116, 0, "MEMBER", "00020000", "116,1.0,2.0,3.0,0;"),
        ]));
        assert_eq!(
            code_count(retained.report(), IgesLossCode::EntityNotProjected),
            0,
            "form={form}: {:#?}",
            retained.report().losses
        );
        assert_eq!(
            code_count(
                retained.report(),
                IgesLossCode::DirectoryMetadataNoncanonical
            ),
            1,
            "form={form}: {:#?}",
            retained.report().losses
        );
        assert_eq!(iges_arena(&retained, "groups").len(), 1);
    }

    // Member with a dangling back-pointer still refuses the Form 1 group.
    let dangling = decode(owned_test_file(&[
        OwnedTestEntity::new(402, 1, "GROUP", "00000200", "402,1,3;"),
        OwnedTestEntity::new(116, 0, "MEMBER", "00000000", "116,0,0,0,0,1,99,0;"),
    ]));
    assert!(
        code_count(dangling.report(), IgesLossCode::EntityNotProjected) > 0,
        "{:#?}",
        dangling.report().losses
    );
}

#[test]
fn valid_arrays_report_unprojected_loss_for_each_entity() {
    let result = decode(crate::test_support::test_solids_and_structure::patterned_instance_file());
    let array_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == IgesLossCode::EntityRetainedUnprojected.kind()
                && matches!(
                    loss.provenance
                        .as_ref()
                        .and_then(|provenance| provenance.tag.as_deref()),
                    Some("directory_entry:D3" | "directory_entry:D5")
                )
        })
        .count();
    assert_eq!(array_losses, 2, "losses={:#?}", result.report().losses);
}

#[test]
fn valid_solid_instances_and_assemblies_report_unprojected_loss() {
    let source = crate::test_support::test_owned::owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(150, 0, "BLOCK", "00000000", "150,1,2,3,0,0,0,1,0,0,0,1,0;"),
            OwnedTestEntity::new(124, 0, "XFORM", "00000000", "124,1,0,0,5,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(430, 0, "SINST", "00000000", "430,1;"),
            OwnedTestEntity::new(184, 0, "SASM", "00000200", "184,1,1,3;"),
        ],
        crate::test_support::test_owned::FIXTURE_GLOBAL,
        crate::test_support::test_owned::DirectoryFields {
            transforms: &[(5, 3)],
            ..crate::test_support::test_owned::DirectoryFields::default()
        },
    );
    let result = decode(source);
    let tags = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityRetainedUnprojected.kind())
        .filter_map(|loss| loss.provenance.as_ref().and_then(|p| p.tag.as_deref()))
        .collect::<Vec<_>>();
    assert!(
        tags.contains(&"directory_entry:D5") && tags.contains(&"directory_entry:D7"),
        "tags={tags:?} losses={:#?}",
        result.report().losses
    );
}
