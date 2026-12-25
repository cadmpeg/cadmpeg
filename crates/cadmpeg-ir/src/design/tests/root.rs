// SPDX-License-Identifier: Apache-2.0
//! The design root: every type written, read back strictly, and written
//! again; the wire forms §2.5 states for them; and the `design` home of a
//! document.

use cadmpeg_core::decode::ContentScope;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::fixtures::{feature, name_tables};
use super::root_fixtures as root;
use crate::design::feature::{FeatureDefinition, FeatureOperation};
use crate::document::{ArenaName, CadIr, Design, ScopeViolation};
use crate::test_support::round_trip::{read_desktop, refuses, to_value, Report};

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
