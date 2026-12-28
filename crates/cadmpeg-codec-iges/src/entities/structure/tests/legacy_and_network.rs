use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::{
    admitted_containing_subfigure_file, invalid_subfigure_depth_file,
    invalid_top_level_occurrence_structure_file, legacy_text_node_font_pointer_file,
    malformed_occurrence_definition_file, malformed_occurrence_placement_file,
    nested_subfigure_file, occurrence_depth_limit_file, occurrence_limit_file,
    recalculable_dimension_associativity_file, rejected_containing_subfigure_file,
    transformed_subfigure_definition_file, units_data_file, units_data_scope_file,
    wrong_typed_network_instance_file,
};
use crate::test_support::test_owned::{
    owned_spec, owned_test_file, owned_test_file_with_global, OwnedTestEntity,
};
use crate::test_support::{
    assert_lossless, code_count, decode, decode_container, iges_arena, record_where,
    reported_count, source_tag, GLOBAL_V4_0, GLOBAL_V5_0,
};
use crate::IgesCodec;
use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::Codec;
use std::io::Cursor;

const DEFINITION_FAMILIES: [(i64, i64, &str); 2] = [
    (308, 408, "subfigure_definitions"),
    (320, 420, "network_definitions"),
];

#[track_caller]
fn assert_placed_occurrence(result: &cadmpeg_ir::codec::DecodeResult, id: &str, root: bool) {
    let occurrence = iges_arena(result, "product_occurrences")
        .iter()
        .find(|occurrence| occurrence.id() == id)
        .unwrap_or_else(|| panic!("no occurrence {id}"));
    assert_eq!(occurrence.fields().unwrap()["root"], root);
    for (axis, offset) in [10.0, 20.0, 30.0].into_iter().enumerate() {
        assert_eq!(
            occurrence.fields().unwrap()["world_transform"][axis][3],
            offset,
            "{id}"
        );
    }
}

#[test]
fn decode_resolves_legacy_text_node_font_pointer() {
    let result = decode(legacy_text_node_font_pointer_file());
    let text = record_where(
        iges_arena(&result, "associativities"),
        "kind",
        "legacy_text_node",
    );
    assert_eq!(text.fields().unwrap()["font_characteristic"], -1);
    assert_eq!(
        text.fields().unwrap()["font_definition"],
        "iges:entity:directory#1"
    );
    assert_lossless(&result);
}

#[test]
fn decode_preserves_recalculable_dimension_geometry_points() {
    let result = decode(recalculable_dimension_associativity_file());
    let associativity = record_where(
        iges_arena(&result, "associativities"),
        "kind",
        "recalculable_dimension",
    );
    assert_eq!(
        associativity.fields().unwrap()["dimension"],
        "iges:entity:directory#11"
    );
    assert_eq!(associativity.fields().unwrap()["orientation_flag"], 4);
    assert_eq!(
        associativity.fields().unwrap()["declared_geometry_count"],
        2
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"][0]["geometry"],
        "iges:entity:directory#7"
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"][0]["location_flag"],
        0
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"][1]["geometry"],
        "iges:entity:directory#9"
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"][1]["location_flag"],
        1
    );
    assert_eq!(
        associativity.fields().unwrap()["geometry"][1]["point"][0],
        4.0
    );
    assert_eq!(
        result.report().losses.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        result.report().losses[0].code,
        IgesLossCode::EntityRetainedUnprojected.kind()
    );
    assert_eq!(
        source_tag(&result.report().losses[0]),
        Some("directory_entry:D11")
    );
}

#[test]
fn decode_types_fundamental_units_and_property_owner() {
    let result = decode(units_data_file());
    let units = &iges_arena(&result, "units_data")[0];
    assert_eq!(
        units.fields().unwrap()["units"].as_array().unwrap().len(),
        3
    );
    assert_eq!(
        u64::from(
            crate::test_support::native_bytes(&units.fields().unwrap()["units"][0]["unit_type"])[0]
        ),
        76
    );
    assert_eq!(
        crate::test_support::native_bytes(&units.fields().unwrap()["units"][0]["unit_value"]),
        [75, 78]
    );
    assert_eq!(units.fields().unwrap()["units"][0]["scale_factor"], 1852.0);
    assert_eq!(
        units.fields().unwrap()["units"][2]["scale_factor"],
        0.017_453_292_519_943_295
    );
    assert_eq!(
        units.fields().unwrap()["owners"][0],
        "iges:entity:directory#1"
    );
    let owner = &iges_arena(&result, "entities")[0];
    assert_eq!(
        owner.fields().unwrap()["property_links"][0],
        "iges:entity:directory#3"
    );
    assert_lossless(&result);
}

#[test]
fn definition_entities_require_independent_directory_entries() {
    for (entity_type, form, parameters, description) in [
        (302, 5001, "302,1,1,1,1,1;", "associativity definition"),
        (316, 0, "316,1,6HLENGTH,2HKN,1852;", "units data"),
    ] {
        let result = decode(owned_test_file(&[OwnedTestEntity::new(
            entity_type,
            form,
            "DEFIN",
            "00010200",
            parameters,
        )]));
        assert!(
            code_count(result.report(), IgesLossCode::EntityNotProjected) > 0,
            "invalid {description} Directory entry was projected: {:#?}",
            result.report().losses
        );
    }
}

#[test]
fn type316_scale_is_scoped_to_the_property_owner() {
    let result = decode(units_data_scope_file());
    let units = &iges_arena(&result, "units_data")[0];
    assert_eq!(
        units.fields().unwrap()["owners"],
        cadmpeg_core::json!(["iges:entity:directory#1"])
    );
    let unowned = record_where(iges_arena(&result, "entities"), "directory_sequence", 5);
    assert!(unowned.fields().unwrap()["property_links"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn decode_rejects_cyclic_solid_assembly_definitions() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(158, 0, "SPHERE", "00000000", "158,1,0,0,0;"),
        OwnedTestEntity::new(184, 0, "ASSEMBL1", "00000200", "184,2,1,5,0,0;"),
        OwnedTestEntity::new(184, 0, "ASSEMBL2", "00000200", "184,2,1,3,0,0;"),
    ]);
    let result = decode(bytes.clone());
    assert_eq!(
        result.ir().native.namespace_any("iges").unwrap().arenas()["solid_assemblies"].len(),
        2
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains(
                "solid-assembly use flag, form, members, transforms, or acyclicity is invalid"
            ))
            .count(),
        2
    );
    crate::test_support::assert_gives_up(result.report(), &[]);
    IgesCodec
        .decode(
            &mut Cursor::new(bytes),
            &crate::test_support::strict_options(),
        )
        .unwrap();
}

#[test]
fn v5_applies_definition_transformations_to_subfigure_occurrences() {
    for (definition_type, instance_type, definition_arena) in DEFINITION_FAMILIES {
        let result = decode(transformed_subfigure_definition_file(
            definition_type,
            instance_type,
            GLOBAL_V5_0,
            0,
            0,
            1,
        ));
        let definitions = iges_arena(&result, definition_arena);
        assert_eq!(definitions.len(), 1);
        assert_eq!(
            definitions[0].fields().unwrap()["transformation"],
            "iges:native:transformation#D1"
        );
        assert_placed_occurrence(&result, "iges:product:occurrence#7", true);
        assert_placed_occurrence(&result, "iges:product:occurrence#7/D3", false);
        assert_eq!(
            code_count(result.report(), IgesLossCode::EntityNotProjected),
            0,
            "{:#?}",
            result.report().losses
        );
    }
}

#[test]
fn v5_preserves_label_display_links_on_subfigure_definitions() {
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    for (definition_type, instance_type, definition_arena) in [
        (308, 408, "subfigure_definitions"),
        (320, 420, "network_definitions"),
    ] {
        let result = decode(transformed_subfigure_definition_file(
            definition_type,
            instance_type,
            global_v5,
            0,
            9,
            0,
        ));
        let native = result.ir().native.namespace_any("iges").unwrap();
        assert_eq!(
            native.arenas()[definition_arena][0].fields().unwrap()["label_display"],
            "iges:structure:associativity#D9"
        );
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()),
            "{:#?}",
            result.report().losses
        );
    }
}

#[test]
fn rejects_wrong_subfigure_definition_pointers_in_v4_and_v5_profiles() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    for (version, global) in [("V4", &global_v4[..]), ("V5", &global_v5[..])] {
        for (definition_type, instance_type, message) in [
            (
                308,
                408,
                "subfigure definition fields or nesting depth is invalid",
            ),
            (
                320,
                420,
                "network definition fields or nesting depth is invalid",
            ),
        ] {
            for (label_display, definition_transform, pointer_kind) in
                [(3, 0, "label display"), (0, 3, "transformation")]
            {
                let result = decode(transformed_subfigure_definition_file(
                    definition_type,
                    instance_type,
                    global,
                    i64::from(version == "V4"),
                    label_display,
                    definition_transform,
                ));
                assert!(
                    result.report().losses.iter().any(|loss| {
                        crate::test_support::reports(loss, IgesLossCode::EntityNotProjected)
                            && loss.message.contains(message)
                    }),
                    "{version} {definition_type} wrong {pointer_kind}: {:#?}",
                    result.report().losses
                );
                assert!(result.ir().native.namespace_any("iges").unwrap().arenas()
                    ["product_occurrences"]
                    .is_empty());
            }
        }
    }
}

#[test]
fn decode_omits_occurrence_with_malformed_placement_and_reports_it() {
    let result = decode(malformed_occurrence_placement_file());

    assert_eq!(iges_arena(&result, "subfigure_instances").len(), 1);
    assert!(iges_arena(&result, "product_occurrences").is_empty());
    let expansion = &iges_arena(&result, "product_occurrence_expansion")[0];
    assert_eq!(expansion.fields().unwrap()["truncated"], true);
    assert_eq!(
        expansion.fields().unwrap()["issues"][0],
        "malformed_placement"
    );
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::OccurrencePlacementMalformed.kind())
        .expect("malformed placement loss");
    assert_eq!(source_tag(loss), Some("directory_entry:D5"));
}

fn occurrence_limits(output: usize) -> crate::reader::DecodeLimits {
    crate::reader::DecodeLimits {
        occurrences: crate::native::ProductOccurrenceLimits::new(
            output,
            crate::native::MAX_PRODUCT_OCCURRENCE_DEPTH,
        ),
        projection: crate::entities::geometry::ProjectionLimits::DEFAULT,
    }
}

#[test]
fn decode_bounds_product_occurrence_expansion_with_a_named_loss() {
    for pinned in [true, false] {
        let mut options = DecodeOptions::default();
        options.strictness.pinned = pinned;
        let result = crate::reader::decode_with_test_limits(
            &occurrence_limit_file(),
            &options,
            occurrence_limits(100),
        )
        .unwrap();

        assert_eq!(iges_arena(&result, "product_occurrences").len(), 100);
        let expansion = &iges_arena(&result, "product_occurrence_expansion")[0];
        assert_eq!(expansion.fields().unwrap()["output_limit"], 100);
        assert_eq!(expansion.fields().unwrap()["depth_limit"], 64);
        assert_eq!(expansion.fields().unwrap()["emitted"], 100);
        assert_eq!(expansion.fields().unwrap()["truncated"], true);
        assert_eq!(expansion.fields().unwrap()["issues"][0], "output_limit");
        let loss = result
            .report()
            .losses
            .iter()
            .find(|loss| loss.code == IgesLossCode::OccurrenceExpansionOutputTruncated.kind())
            .unwrap();
        assert_eq!(
            loss.message,
            "IGES product occurrence expansion reached its configured output limit"
        );
        assert_eq!(source_tag(loss), Some("directory_entry:D203"));
    }
}

#[test]
fn decode_reports_product_occurrence_depth_truncation() {
    for pinned in [true, false] {
        let mut options = DecodeOptions::default();
        options.strictness.pinned = pinned;
        let result = IgesCodec
            .decode(&mut Cursor::new(occurrence_depth_limit_file()), &options)
            .unwrap();
        let native = result.ir().native.namespace_any("iges").unwrap();

        assert_eq!(native.arenas()["product_occurrences"].len(), 64);
        let expansion = &native.arenas()["product_occurrence_expansion"][0];
        assert_eq!(
            expansion.fields().unwrap()["output_limit"],
            crate::native::MAX_PRODUCT_OCCURRENCES
        );
        assert_eq!(expansion.fields().unwrap()["depth_limit"], 64);
        assert_eq!(expansion.fields().unwrap()["emitted"], 64);
        assert_eq!(expansion.fields().unwrap()["truncated"], true);
        assert_eq!(expansion.fields().unwrap()["issues"][0], "depth_limit");
        let loss = result
            .report()
            .losses
            .iter()
            .find(|loss| loss.code == IgesLossCode::OccurrenceExpansionDepthTruncated.kind())
            .unwrap();
        assert_eq!(
            loss.message,
            "IGES product occurrence expansion reached its configured nesting-depth limit"
        );
        assert_eq!(source_tag(loss), Some("directory_entry:D259"));
    }
}

#[test]
fn an_instance_that_contains_itself_is_reported_where_the_expansion_stops() {
    for (file, occurrences, cyclic) in [
        (
            "\
FIRST@00000200 308,1,5HFIRST,1,7;
SECOND@00000200 308,1,6HSECOND,1,7;
OUTER 408,1,0,0,0,1;
INNER 408,3,0,0,0,1;",
            2,
            vec!["directory_entry:D7"],
        ),
        (
            "\
FIRST@00000200 308,1,5HFIRST,1,7;
INFIRST 408,1,0,0,0,1;
SECOND@00000200 308,1,6HSECOND,1,3;
INSECOND 408,5,0,0,0,1;",
            0,
            vec!["directory_entry:D3", "directory_entry:D7"],
        ),
    ] {
        let result = decode_container(owned_spec(file));
        assert_eq!(
            iges_arena(&result, "product_occurrences").len(),
            occurrences
        );
        let expansion = &iges_arena(&result, "product_occurrence_expansion")[0];
        assert_eq!(
            expansion.fields().unwrap()["issues"],
            cadmpeg_core::json!(["cycle"])
        );
        let tags = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "occurrence.expansion-cyclic")
            .filter_map(source_tag)
            .collect::<Vec<_>>();
        assert_eq!(tags, cyclic);
    }
}

#[test]
fn decode_applies_the_session_recursion_limit_to_product_occurrences() {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_recursion_depth = 1;
    let error = IgesCodec
        .decode(&mut Cursor::new(nested_subfigure_file()), &options)
        .unwrap_err();

    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::RecursionDepth
                && limit.operation == "iges_product_occurrence"
    ));
}

#[test]
fn decode_does_not_infer_roots_from_malformed_definition_members() {
    let result = decode(malformed_occurrence_definition_file());
    let native = result.ir().native.namespace_any("iges").unwrap();

    assert_eq!(native.arenas()["subfigure_definitions"].len(), 3);
    assert_eq!(native.arenas()["subfigure_instances"].len(), 1);
    assert!(native.arenas()["product_occurrences"].is_empty());
    let expansion = &native.arenas()["product_occurrence_expansion"][0];
    assert_eq!(expansion.fields().unwrap()["truncated"], true);
    assert_eq!(
        expansion.fields().unwrap()["issues"][0],
        "malformed_definition"
    );
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::OccurrenceRootInferenceBlocked.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 2);
    let tags = losses
        .iter()
        .map(|loss| source_tag(loss).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(tags, ["directory_entry:D5", "directory_entry:D7"]);
    let dangling = native.arenas()["entities"]
        .iter()
        .find(|entity| entity.id() == "iges:entity:directory#7")
        .unwrap();
    assert_eq!(
        dangling.fields().unwrap()["references"][0]["resolution"],
        "dangling"
    );
    assert!(native.arenas()["subfigure_definitions"]
        .iter()
        .find(|definition| definition.id() == "iges:product:subfigure-definition#D7")
        .unwrap()
        .fields()
        .unwrap()["members"][0]
        .is_null());
}

#[test]
fn decode_retains_acyclic_non_decreasing_subfigure_depth_and_refuses_cycles() {
    let acyclic = decode(invalid_subfigure_depth_file());
    assert!(
        !acyclic
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()),
        "{:#?}",
        acyclic.report().losses
    );
    assert!(acyclic.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DirectoryMetadataNoncanonical.kind()
            && loss
                .message
                .contains("acyclic subfigure definition retained")
    }));
    assert_eq!(
        acyclic.ir().native.namespace_any("iges").unwrap().arenas()["subfigure_definitions"].len(),
        2
    );

    let geometry_use = decode(owned_test_file(&[
        OwnedTestEntity::new(116, 0, "PT", "00020000", "116,1.0,2.0,3.0,0;"),
        OwnedTestEntity::new(308, 0, "CHILD", "00020000", "308,0,5HCHILD,1,1;"),
        OwnedTestEntity::new(408, 0, "CINS", "00020000", "408,3,0,0,0,1;"),
        OwnedTestEntity::new(308, 0, "PARENT", "00020000", "308,0,6HPARENT,1,5;"),
        OwnedTestEntity::new(408, 0, "PINS", "00000000", "408,7,0,0,0,1;"),
    ]));
    assert!(
        !geometry_use
            .report()
            .losses
            .iter()
            .any(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code)),
        "{:#?}",
        geometry_use.report().losses
    );
    assert_eq!(
        code_count(
            geometry_use.report(),
            IgesLossCode::DirectoryMetadataNoncanonical
        ),
        3,
        "{:#?}",
        geometry_use.report().losses
    );
    assert_eq!(iges_arena(&geometry_use, "product_occurrences").len(), 3);

    let cyclic = decode(owned_test_file(&[
        OwnedTestEntity::new(308, 0, "DEFA", "00000200", "308,0,4HDEFA,1,7;"),
        OwnedTestEntity::new(408, 0, "INSA", "00000000", "408,1,0,0,0,1;"),
        OwnedTestEntity::new(308, 0, "DEFB", "00000200", "308,0,4HDEFB,1,3;"),
        OwnedTestEntity::new(408, 0, "INSB", "00000000", "408,5,0,0,0,1;"),
    ]));
    assert!(cyclic.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
            && loss
                .message
                .contains("places a definition whose depth is not below")
    }));
}

#[test]
fn a_definition_whose_member_is_undecoded_is_dropped_with_it_and_not_unreadable() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,1,4HINCH,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let result = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(308, 0, "CHILD", "00000200", "308,0,5HCHILD,0;"),
            OwnedTestEntity::new(408, 0, "INSTANCE", "00000000", "408,1,1.0D308,0.0,0.0,1.0;"),
            OwnedTestEntity::new(308, 0, "PARENT", "00000200", "308,1,6HPARENT,1,3;"),
        ],
        global,
    ));
    let losses = &result.report().losses;
    let given_up = losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1, "{losses:#?}");
    assert_eq!(
        given_up[0].code,
        cadmpeg_ir::unknown::part::Cause::Undecoded.kind(),
        "{losses:#?}"
    );
    assert!(
        given_up[0]
            .message
            .contains("subfigure-instance placement is invalid"),
        "{losses:#?}"
    );
    assert!(
        given_up[0]
            .message
            .contains("iges:entity:directory#5 (Type 308)"),
        "{losses:#?}"
    );
}

#[test]
fn decode_omits_occurrences_for_rejected_structure_entities() {
    let result = decode(invalid_top_level_occurrence_structure_file());
    let native = result.ir().native.namespace_any("iges").unwrap();

    assert_eq!(native.arenas()["subfigure_definitions"].len(), 1);
    assert_eq!(native.arenas()["subfigure_instances"].len(), 2);
    assert_eq!(native.arenas()["network_definitions"].len(), 1);
    assert_eq!(native.arenas()["network_instances"].len(), 1);
    assert!(native.arenas()["product_occurrences"].is_empty());
    let expansion = &native.arenas()["product_occurrence_expansion"][0];
    assert_eq!(expansion.fields().unwrap()["emitted"], 0);
    assert_eq!(expansion.fields().unwrap()["truncated"], true);
    assert_eq!(
        expansion.fields().unwrap()["issues"],
        cadmpeg_core::json!(["malformed_placement"])
    );
    let (given_up, noted): (Vec<_>, Vec<_>) = result
        .report()
        .losses
        .iter()
        .filter(|loss| crate::test_support::reports(loss, IgesLossCode::EntityNotProjected))
        .partition(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code));
    assert_eq!(
        (given_up.len(), noted.len()),
        (3, 0),
        "{:#?}",
        result.report().losses
    );
}

#[track_caller]
fn assert_rejected_definition_promotes_no_instance(
    rejected_file: fn() -> Vec<u8>,
    admitted_file: fn() -> Vec<u8>,
) {
    let rejected = decode(rejected_file());
    assert!(iges_arena(&rejected, "product_occurrences").is_empty());
    let expansion = &iges_arena(&rejected, "product_occurrence_expansion")[0];
    assert_eq!(expansion.fields().unwrap()["emitted"], 0);
    assert_eq!(expansion.fields().unwrap()["truncated"], true);
    assert_eq!(
        expansion.fields().unwrap()["issues"],
        cadmpeg_core::json!(["malformed_placement"])
    );

    let admitted = decode(admitted_file());
    assert_eq!(iges_arena(&admitted, "product_occurrences").len(), 2);

    let container_only = decode_container(rejected_file());
    assert_eq!(iges_arena(&container_only, "product_occurrences").len(), 2);
}

#[test]
fn decode_does_not_promote_subfigure_instance_in_rejected_definition() {
    assert_rejected_definition_promotes_no_instance(
        rejected_containing_subfigure_file,
        admitted_containing_subfigure_file,
    );
}

#[test]
fn container_only_preserves_raw_occurrence_expansion_without_structure_admission() {
    let result = decode_container(invalid_top_level_occurrence_structure_file());
    let native = result.ir().native.namespace_any("iges").unwrap();

    assert!(!result.report().geometry_transferred());
    assert_eq!(native.arenas()["product_occurrences"].len(), 3);
    let expansion = &native.arenas()["product_occurrence_expansion"][0];
    assert_eq!(expansion.fields().unwrap()["emitted"], 3);
    assert_eq!(expansion.fields().unwrap()["truncated"], false);
    assert!(expansion.fields().unwrap()["issues"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
}

fn network_null_connect_point_file(global: &[u8]) -> Vec<u8> {
    crate::test_support::test_owned::owned_spec_with_global(
        "\
DEFPIN@00000400 132,0,0,0,0,1,1,2HP1,0,3HPIN,0,1,1,0,3;
NETWORK@00000200 320,0,3HNET,0,1,2HR1,0,1,1;
NETINST 420,3,10,20,30,1,,,1,2HU1,0,1,0;",
        global,
    )
}

#[test]
fn network_null_instance_connect_point_is_v5_only() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = decode(network_null_connect_point_file(global_v4));
    assert!(v4.report().losses.iter().any(|loss| {
        loss.message
            .contains("network instance definition or count is invalid")
    }));

    let v5 = decode(network_null_connect_point_file(global_v5));
    assert!(!v5.report().losses.iter().any(|loss| {
        loss.message
            .contains("network instance definition or count is invalid")
    }));
    assert_eq!(
        v5.ir().native.namespace_any("iges").unwrap().arenas()["network_instances"].len(),
        1
    );
}

#[test]
fn decode_rejects_wrong_typed_network_instance_type_flag() {
    let result = decode(wrong_typed_network_instance_file());
    assert!(
        reported_count(result.report(), IgesLossCode::EntityNotProjected) > 0,
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn connect_point_function_code_extension_is_v5_only() {
    let entity = [OwnedTestEntity::new(
        132,
        0,
        "SIGNALPT",
        "00000400",
        "132,0,0,0,0,1,1,2HP1,0,3HPIN,0,1,6,0,0;",
    )];

    let v4 = decode(owned_test_file_with_global(&entity, GLOBAL_V4_0));
    assert!(code_count(v4.report(), IgesLossCode::EntityNotProjected) > 0);

    let v5 = decode(owned_test_file_with_global(&entity, GLOBAL_V5_0));
    assert_eq!(code_count(v5.report(), IgesLossCode::EntityNotProjected), 0);
}

#[test]
fn invalid_network_metadata_does_not_hide_a_rejected_definition() {
    let source = owned_test_file(&[
        OwnedTestEntity::new(
            320,
            0,
            "NETDEF",
            "00000100",
            "320,0,6HNETDEF,0,0,3HREF,0,0;",
        ),
        OwnedTestEntity::new(420, 0, "NETINST", "00000000", "420,1,0,0,0,1,,,,2HNI,0,-1;"),
    ]);
    let result = decode(source);
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert!(native.arenas()["product_occurrences"].is_empty());
    assert_eq!(
        native.arenas()["product_occurrence_expansion"][0]
            .fields()
            .unwrap()["issues"],
        cadmpeg_core::json!(["malformed_placement"])
    );
}

#[test]
fn bad_transform_on_one_definition_does_not_block_other_root_occurrences() {
    let source = crate::test_support::test_owned::owned_test_file_with_fields(
        &[
            // D1: good geometry
            OwnedTestEntity::new(116, 0, "PT", "00010000", "116,0,0,0,0;"),
            // D3: good definition containing D1
            OwnedTestEntity::new(308, 0, "GOODDEF", "00000200", "308,0,4HGOOD,1,1;"),
            // D5: instance of D3
            OwnedTestEntity::new(408, 0, "GOODINST", "00000000", "408,3,0,0,0,1;"),
            // D7: definition with bad transformation pointer (D99 absent)
            OwnedTestEntity::new(308, 0, "BADDEF", "00000200", "308,0,3HBAD,1,1;"),
            // D9: instance of D7
            OwnedTestEntity::new(408, 0, "BADINST", "00000000", "408,7,0,0,0,1;"),
        ],
        crate::test_support::test_owned::FIXTURE_GLOBAL,
        crate::test_support::test_owned::DirectoryFields {
            transforms: &[(7, 99)],
            ..crate::test_support::test_owned::DirectoryFields::default()
        },
    );
    let result = decode(source);
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert!(
        native.arenas()["product_occurrences"]
            .iter()
            .any(|occ| occ.fields().unwrap()["definition"] == "iges:entity:directory#3"),
        "occurrences={:#?} losses={:#?}",
        native.arenas()["product_occurrences"],
        result.report().losses
    );
    assert_eq!(
        code_count(
            result.report(),
            IgesLossCode::OccurrenceRootInferenceBlocked
        ),
        0,
        "{:#?}",
        result.report().losses
    );
    assert!(
        code_count(result.report(), IgesLossCode::OccurrencePlacementMalformed) > 0,
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn valid_subfigure_instances_report_unprojected_loss() {
    let source = owned_test_file(&[
        OwnedTestEntity::new(116, 0, "PT", "00010000", "116,1,2,3,0;"),
        OwnedTestEntity::new(308, 0, "DEF", "00000200", "308,0,3HDEF,1,1;"),
        OwnedTestEntity::new(408, 0, "INST1", "00000000", "408,3,0,0,0,1;"),
        OwnedTestEntity::new(408, 0, "INST2", "00000000", "408,3,1,0,0,1;"),
    ]);
    let result = decode(source);
    let tags = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityRetainedUnprojected.kind())
        .filter_map(|loss| source_tag(loss))
        .collect::<Vec<_>>();
    assert!(
        tags.contains(&"directory_entry:D5") && tags.contains(&"directory_entry:D7"),
        "tags={tags:?} losses={:#?}",
        result.report().losses
    );
}
