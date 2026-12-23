// SPDX-License-Identifier: Apache-2.0
//! The design root: every type written, read back strictly, and written
//! again; the wire forms §2.5 states for them; and the `design` home of a
//! document.

use cadmpeg_core::decode::{ArenaClass, ContentScope};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::fixtures::{feature, id, name_tables};
use super::root_fixtures as root;
use crate::design::configuration::{OccurrenceOverride, Overrides};
use crate::design::container::Container;
use crate::design::evaluation::StateDelta;
use crate::design::feature::{
    FeatureDefinition, FeatureOperation, FuzzyTolerance, OperationFamily, StoredOrigin,
};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::spreadsheet::Spreadsheet;
use crate::document::{ArenaName, CadIr, Design, ScopeViolation};
use crate::test_support::round_trip::{read_desktop, refuses, round_trip_bytes, to_value, Report};

#[test]
fn a_feature_marks_unstated_operands_and_refuses_null() {
    let mut feature = root::features().remove(1);
    assert!(to_value(&feature).get("unstated").is_none());
    feature.unstated = Some(crate::topology::Unstated::Members);
    let wire = to_value(&feature);
    assert_eq!(wire["unstated"], json!("members"));
    round_trip_bytes(&feature).unwrap();
    let mut null = wire;
    null["unstated"] = json!(null);
    refuses::<crate::design::feature::Feature>(&null.to_string());
}

#[test]
fn every_design_root_type_round_trips() {
    let mut report = Report::default();
    report.check_bytes("Driver", root::drivers());
    report.check_bytes("Folder", root::folders());
    report.check_bytes("Rollback", root::rollbacks());
    report.check_bytes("Container", root::containers());
    report.check_bytes("EvaluationStatus", root::statuses());
    report.check_bytes("StateBase", root::state_bases());
    report.check_bytes("StateDelta", root::state_deltas());
    report.check_bytes("Evaluation", root::evaluations());
    report.check_bytes("CurrentState", root::current_states());
    report.check_bytes("OccurrenceDesign", root::occurrence_designs());
    report.check_bytes("DesignScope", root::design_scopes());
    report.check_bytes("FuzzyTolerance", root::fuzzy_tolerances());
    report.check_bytes("LinkState", root::link_states());
    report.check_bytes("Link", root::links());
    report.check_bytes("StoredOrigin", root::stored_origins());
    report.check_bytes("OperationFamily", root::operation_families());
    report.check_bytes("FeatureOperation", root::feature_operations());
    report.check_bytes("FeatureDefinition", root::feature_definitions());
    report.check_bytes("Feature", root::features());
    report.check_bytes("PartNumber", root::part_numbers());
    report.check_bytes("ParameterOverride", root::parameter_overrides());
    report.check_bytes("FeatureStateOverride", root::feature_state_overrides());
    report.check_bytes("NestedOverride", root::nested_overrides());
    report.check_bytes("OccurrenceOverride", root::occurrence_overrides());
    report.check_bytes("DefinitionOverride", root::definition_overrides());
    report.check_bytes("Overrides", root::overrides());
    report.check_bytes("MaterialRef", root::material_refs());
    report.check_bytes("MaterialOverride", root::material_overrides());
    report.check_bytes("DesignConfiguration", root::design_configurations());
    report.check_bytes("ArrangementKind", root::arrangement_kinds());
    report.check_bytes("ArrangementAppearance", root::arrangement_appearances());
    report.check_bytes("ArrangementMove", root::arrangement_moves());
    report.check_bytes("ArrangementRef", root::arrangement_refs());
    report.check_bytes("NestedArrangement", root::nested_arrangements());
    report.check_bytes("Arrangement", root::arrangements());
    report.check_bytes("ParameterOwner", root::parameter_owners());
    report.check_bytes("ParameterDefinition", root::parameter_definitions());
    report.check_bytes("ParameterValue", root::parameter_values());
    report.check_bytes("DimensionDisplay", root::dimension_displays());
    report.check_bytes("Deviations", vec![root::deviations()]);
    report.check_bytes("FitDeviations", root::fit_deviations());
    report.check_bytes("LimitSide", root::limit_sides());
    report.check_bytes("Tolerance", root::tolerances());
    report.check_bytes("DesignParameter", root::design_parameters());
    report.check_bytes("Spreadsheet", root::spreadsheets());
    report.check_bytes("SheetMetalRule", root::sheet_metal_rules());
    report.check_bytes("Design", root::designs());
    report.finish();
}

/// §5.10: a definition has no wrapper level; `refine` and `fuzzy_tolerance`
/// sit beside `operation`, and a stored `false` is written.
#[test]
fn a_feature_definition_has_no_wrapper_level() {
    let definition = FeatureDefinition {
        operation: FeatureOperation::Sketch(id("sketch", 1)),
        assembly: None,
        refine: None,
        fuzzy_tolerance: None,
    };
    assert_eq!(
        to_value(&definition),
        json!({"operation": {"kind": "sketch", "value": "test:design:sketch#1"}})
    );
    let unrefined = FeatureDefinition {
        refine: Some(false),
        ..definition.clone()
    };
    assert_eq!(to_value(&unrefined)["refine"], json!(false));
    assert!(to_value(&unrefined).get("fuzzy_tolerance").is_none());
    let fuzzy = FeatureDefinition {
        fuzzy_tolerance: Some(FuzzyTolerance::Automatic),
        ..definition
    };
    assert_eq!(
        to_value(&fuzzy)["fuzzy_tolerance"],
        json!({"kind": "automatic"})
    );
    assert!(to_value(&fuzzy).get("refine").is_none());
}

/// §5.10 and §6.7: `assembly` sits beside `operation`, and its participants
/// are `[effect, selection]` pairs in key order, `None` first and written
/// `null`.
#[test]
fn an_assembly_context_is_pairs_beside_the_operation() {
    let definition = root::feature_definitions().remove(2);
    let wire = to_value(&definition);
    let participants = &definition.assembly.as_ref().unwrap().participants;
    let selections: Vec<_> = participants.values().map(to_value).collect();
    assert_eq!(
        wire,
        json!({
            "operation": {"kind": "unresolved", "value": {"family": "hole", "native_options": {}, "source_settings": {}}},
            "assembly": {"participants": [
                [null, selections[0]],
                [{"kind": "definitions"}, selections[1]],
            ]},
        })
    );
    let mut reversed = wire.clone();
    reversed["assembly"]["participants"] = json!([
        [{"kind": "definitions"}, selections[1]],
        [null, selections[0]],
    ]);
    assert!(refuses::<FeatureDefinition>(&reversed.to_string()).contains("out of key order"));
    let mut repeated = wire.clone();
    repeated["assembly"]["participants"] = json!([
        [{"kind": "definitions"}, selections[1]],
        [{"kind": "definitions"}, selections[0]],
    ]);
    assert!(refuses::<FeatureDefinition>(&repeated.to_string()).contains("stated twice"));
    let mut null = wire;
    null["assembly"] = json!(null);
    assert!(refuses::<FeatureDefinition>(&null.to_string()).contains("assembly"));
}

#[test]
fn the_operation_arms_take_the_adjacent_tag() {
    assert_eq!(
        to_value(&FeatureOperation::MaterialRemoval),
        json!({"kind": "material_removal"})
    );
    assert_eq!(
        to_value(&FeatureOperation::unresolved(OperationFamily::HelicalSweep)),
        json!({"kind": "unresolved", "value": {
            "family": "helical_sweep", "native_options": {}, "source_settings": {},
        }})
    );
    assert_eq!(
        to_value(&FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: crate::design::options::NativeOptions::new(),
            source_settings: crate::design::options::NativeOptions::new(),
        }),
        json!({"kind": "stored", "value": {
            "tessellations": [], "origin": {"kind": "base"},
            "native_options": {}, "source_settings": {},
        }})
    );
    refuses::<FeatureOperation>(
        r#"{"kind": "stored", "value": {"bodies": null, "tessellations": [], "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}}"#,
    );
    refuses::<FeatureOperation>(
        r#"{"kind": "stored", "value": {"origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}}"#,
    );
    refuses::<StoredOrigin>(r#"{"kind": "base", "extra": 1}"#);
    refuses::<StoredOrigin>(r#"{"kind": "linked", "colour": 3}"#);
}

/// A stored feature states both maps an operation's options take (§6), and
/// each refuses a key stated twice.
#[test]
fn a_stored_feature_states_both_option_maps_with_distinct_keys() {
    let entry = r#""fcstd:Fuse":{"kind":"bool","value":{"kind":"literal","value":true}}"#;
    let wire = |maps: &str| {
        format!(
            r#"{{"kind":"stored","value":{{"tessellations":[],"origin":{{"kind":"base"}}{maps}}}}}"#
        )
    };
    for (first, second) in [
        ("native_options", "source_settings"),
        ("source_settings", "native_options"),
    ] {
        let stated = |entries: &str| wire(&format!(r#","{first}":{{{entries}}},"{second}":{{}}"#));
        assert!(read_desktop::<FeatureOperation>(&stated(entry)).is_ok());
        assert!(
            refuses::<FeatureOperation>(&stated(&format!("{entry},{entry}")))
                .contains("duplicate key")
        );
        assert!(
            refuses::<FeatureOperation>(&wire(&format!(r#","{first}":{{}}"#))).contains(second)
        );
    }
}

/// §2.5: a map with string keys writes an object, any other map sorted
/// `[key, value]` pairs, and each refuses a repeated key.
#[test]
fn maps_are_objects_or_sorted_pairs_and_refuse_a_repeated_key() {
    let mut scope = root::design_scopes().remove(0);
    scope.occurrences.clear();
    let text = json::to_string(&scope).unwrap();
    assert!(text.contains("\"occurrences\":{}"), "{text}");
    let text = json::to_string(&root::design_scopes().remove(0)).unwrap();
    let entry = r#""test:design:occurrence#9":{"arrangements":[],"parameters":{}}"#;
    let repeated = text.replace(
        "\"occurrences\":{",
        &format!("\"occurrences\":{{{entry},{entry},"),
    );
    assert!(
        refuses::<DesignScope>(&repeated).contains("duplicate key"),
        "{repeated}"
    );

    let delta = to_value(&root::state_deltas().remove(1));
    assert!(delta["names"].is_array() && delta["instance_bodies"].is_array());
    assert!(delta["poses"].is_array() && delta["names"][0].as_array().unwrap().len() == 2);
    assert!(delta["owners"].is_object() && delta["members"].is_object());
    let mut repeated = delta.clone();
    let pose = repeated["poses"][0].clone();
    repeated["poses"].as_array_mut().unwrap().push(pose);
    assert!(refuses::<StateDelta>(&repeated.to_string()).contains("twice"));
}

/// §2.5: an omitted optional field refuses `null`, a list is always written,
/// and an unknown key is refused.
#[test]
fn optional_fields_lists_and_unknown_keys() {
    refuses::<OccurrenceDesign>(r#"{"grounded": null, "arrangements": [], "parameters": {}}"#);
    refuses::<OccurrenceDesign>(r#"{"arrangements": [], "parameters": {}, "colour": 3}"#);
    refuses::<OccurrenceDesign>(r#"{"parameters": {}}"#);
    refuses::<crate::design::container::Rollback>(r#"{"kind": "end", "value": null, "extra": 1}"#);
    assert_eq!(
        json::to_string(&OccurrenceOverride::default()).unwrap(),
        r#"{"nested":[]}"#
    );
    assert_eq!(
        to_value(&Overrides::default()),
        json!({"parameters": {}, "features": {}, "occurrences": {}, "definitions": {}})
    );
    let sheet = to_value(&root::spreadsheets().remove(1));
    assert_eq!(
        sheet,
        json!({"id": "test:design:spreadsheet#2", "cells": [], "column_widths": [], "row_heights": [], "merged_ranges": []})
    );
    let mut missing = sheet.clone();
    missing.as_object_mut().unwrap().remove("row_heights");
    refuses::<Spreadsheet>(&missing.to_string());
    let mut feature = sheet;
    feature["feature"] = json!("test:design:feature#1");
    refuses::<Spreadsheet>(&feature.to_string());
    let laid_out = to_value(&root::spreadsheets().remove(0));
    assert_eq!(
        laid_out["column_widths"],
        json!([{"name": "AB", "pixels": 120}])
    );
    assert_eq!(
        laid_out["row_heights"],
        json!([{"name": "2", "pixels": 30}])
    );
}

/// §5.2: an unstated rollback is omitted and refuses `null`; an ordered
/// geometrical set has its own kind.
#[test]
fn an_unstated_rollback_is_omitted() {
    let unstated = root::containers().remove(4);
    let value = to_value(&unstated);
    assert_eq!(
        value,
        json!({"kind": "ordered", "value": {
            "id": "test:design:container#5",
            "kind": "geometrical_set",
            "members": [{"kind": "feature", "value": "test:design:feature#7"}],
            "folders": []
        }})
    );
    let mut null = value;
    null["value"]["rollback"] = serde_json::Value::Null;
    refuses::<Container>(&null.to_string());
    let stated = to_value(&root::containers().remove(1));
    assert_eq!(stated["value"]["rollback"], json!({"kind": "end"}));
}

#[test]
fn a_set_refuses_a_repeated_member_and_an_unsorted_array() {
    let member = json!({"kind": "feature", "value": "test:design:feature#1"});
    let container = json!({"kind": "unordered", "value": {"id": "test:design:container#1", "kind": "group", "members": [member, member]}});
    assert!(refuses::<Container>(&container.to_string()).contains("twice"));
    let later = json!({"kind": "feature", "value": "test:design:feature#2"});
    let container = json!({"kind": "unordered", "value": {"id": "test:design:container#1", "kind": "group", "members": [later, member]}});
    assert!(refuses::<Container>(&container.to_string()).contains("out of order"));
}

/// §5: the design root's keys, in the order the document states them.
#[test]
fn the_design_root_writes_every_arena_in_order() {
    let text = json::to_string(&Design::default()).unwrap();
    assert_eq!(
        text,
        r#"{"scopes":[],"containers":[],"features":[],"sketches":[],"sketch_entities":[],"sketch_constraints":[],"spatial_sketches":[],"spatial_sketch_entities":[],"spatial_sketch_constraints":[],"parameters":[],"spreadsheets":[],"sheet_metal_rules":[],"programs":[],"configurations":[],"arrangements":[],"publications":[],"evaluations":[],"names":[]}"#
    );
    refuses::<Design>(r#"{"scopes": []}"#);
    let mut extra = to_value(&Design::default());
    extra["unknown"] = json!([]);
    refuses::<Design>(&extra.to_string());
}

#[test]
fn a_document_with_an_empty_design_writes_and_reads() {
    let ir = CadIr::empty();
    let text = json::to_string(&ir).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["design"], to_value(&Design::default()));
    let back = CadIr::from_json(&text).unwrap();
    assert_eq!(back, ir);
    assert_eq!(json::to_string(&back).unwrap(), text);
    let full = {
        let mut ir = CadIr::empty();
        ir.design = root::designs().remove(1);
        ir
    };
    let text = json::to_string(&full).unwrap();
    assert_eq!(CadIr::from_json(&text).unwrap(), full);
}

/// A design record under a scope that excludes the design class is kept,
/// written, and read back, and the breach names the arena by its home.
#[test]
fn a_design_record_outside_the_scope_is_kept_and_named() {
    let mut ir = CadIr::empty();
    ir.design.features = root::features();
    ir.set_scope(ContentScope::geometry());
    assert_eq!(ir.scope(), ContentScope::geometry());
    let breach = [ScopeViolation::Populated {
        arena: ArenaName::parse("design.features").unwrap(),
    }];
    assert_eq!(ir.scope_violations(), breach);
    let back = CadIr::from_json(&json::to_string(&ir).unwrap()).unwrap();
    assert_eq!(back.scope(), ContentScope::geometry());
    assert_eq!(back.scope_violations(), breach);
}

#[test]
fn design_arenas_are_named_by_their_home() {
    let features = ArenaName::parse("design.features").unwrap();
    assert_eq!(features.key(), "features");
    assert_eq!(features.home(), crate::document::ArenaHome::Design);
    assert_eq!(features.class(), ArenaClass::Design);
    assert!(ArenaName::parse("features").is_none());
    let census = CadIr::empty().census();
    for arena in ["scopes", "containers", "features", "evaluations"] {
        assert_eq!(census[format!("design.{arena}").as_str()], 0);
    }
}

/// A design record keeps the id of the record it restates: the identity
/// checks of the other homes do not read the design home.
#[test]
fn a_design_record_shares_an_id_with_a_record_of_another_home() {
    let mut ir = crate::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let mut restated = root::features().remove(1);
    restated.id = crate::design::ids::FeatureId::try_from(body).unwrap();
    ir.design.features.push(restated);
    let report = crate::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report.findings.iter().any(|finding| {
            finding.check == crate::report::check::Check::Identity
                || finding.message.contains("not unique")
        }),
        "{:#?}",
        report.findings
    );
}

#[test]
fn diff_reports_design_arenas_and_names() {
    let left = CadIr::empty();
    let mut right = left.clone();
    right.design.features.push(root::features().remove(1));
    right.design.names = name_tables().remove(1);
    let result = crate::diff::diff(&left, &right);
    let features = result
        .per_arena
        .iter()
        .find(|arena| arena.kind == "design.features")
        .unwrap();
    assert_eq!(features.added, [feature(2).as_str()]);
    let names = result
        .per_arena
        .iter()
        .find(|arena| arena.kind == "design.names")
        .unwrap();
    assert_eq!(names.added.len(), right.design.names.entries().len());
    assert!(crate::diff::diff(&right, &right).is_empty());
}
