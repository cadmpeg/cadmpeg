// SPDX-License-Identifier: Apache-2.0

use super::{attach_roots, root_document, unresolved_configuration_member_count};
use crate::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow, DesignConfigurationKind,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use crate::test_support::configuration_table::{
    bool_cell, expression_cell, neutral_feature, object_target, property_target, scope,
    string_cell, table_document, Natives, Row, STREAM,
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::BodyId;
use serde_json::Value;

const ENTRY: &str =
    "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.t.dsgcfg";

fn table(document: &Value) -> DesignConfiguration {
    DesignConfiguration::try_new(
        ENTRY.into(),
        DesignConfigurationKind::Table,
        document.as_object().unwrap().clone(),
    )
    .unwrap()
}

fn rule(name: &str, payload: &Value) -> DesignConfiguration {
    DesignConfiguration::try_new(
        name.into(),
        DesignConfigurationKind::Rule,
        payload.as_object().unwrap().clone(),
    )
    .unwrap()
}

fn active(table_id: &str, row_id: &str) -> DesignConfigurationActiveRow {
    DesignConfigurationActiveRow {
        record_index: 349,
        table_id: table_id.into(),
        row_id: row_id.into(),
    }
}

fn columns() -> Vec<(&'static str, Value)> {
    vec![
        ("P", property_target("Part Number")),
        ("H", object_target("202", "UserParameterValue")),
        ("D", object_target("330", "ParameterDoubleValue")),
        ("F", object_target("314", "DcFeature")),
    ]
}

fn row<'a>(id: &'a str, name: &'a str, height: &'a str, computed: bool) -> Row<'a> {
    (
        id,
        name,
        vec![
            ("P", string_cell(name)),
            ("H", expression_cell(height, 1.0)),
            ("D", expression_cell("10.00 mm", 1.0)),
            ("F", bool_cell(computed)),
        ],
    )
}

fn document() -> Value {
    table_document(
        "1",
        &columns(),
        &[
            row("tall", "Tall", "35 mm", false),
            row("c1", "Configuration 1", "25 mm", true),
        ],
        &["c1", "tall"],
    )
}

#[test]
fn configuration_rules_bind_only_one_named_row() {
    let duplicate = table_document(
        "1",
        &columns(),
        &[
            row("a", "Tall", "35 mm", false),
            row("b", "Tall", "25 mm", true),
        ],
        &["a", "b"],
    );
    let native = [
        table(&duplicate),
        rule(
            "rule.dsgcfgrule",
            &json!({"when": "width > 20 mm", "activate": "Tall"}),
        ),
        rule("partial.dsgcfgrule", &json!({"when": "w > 1", "x": 7})),
    ];
    assert_eq!(unresolved_configuration_member_count(&native), 1);
}

#[test]
fn configuration_root_attaches_to_the_table_document_that_holds_its_table() {
    let empty = |name: &str| {
        DesignConfiguration::try_new(
            name.into(),
            DesignConfigurationKind::Table,
            serde_json::Map::new(),
        )
        .unwrap()
    };
    let holding = table(&document());
    let empty_rule = rule("rule.dsgcfgrule", &json!({}));
    assert_eq!(
        root_document(&[empty_rule.clone(), empty("a.dsgcfg")], "1"),
        Some(1)
    );
    assert_eq!(
        root_document(
            &[empty("a.dsgcfg"), holding.clone(), empty_rule.clone()],
            "1"
        ),
        Some(1)
    );
    assert_eq!(
        root_document(&[empty("a.dsgcfg"), empty("b.dsgcfg")], "1"),
        None
    );
    assert_eq!(root_document(&[holding.clone(), holding], "1"), None);
    assert_eq!(root_document(&[empty_rule], "1"), None);
}

#[test]
fn configuration_roots_attach_only_when_one_root_names_a_table_document() {
    let mut documents = [table(&document())];
    assert_eq!(
        attach_roots(&mut documents, vec![active("1", "tall")]).unwrap(),
        0
    );
    assert_eq!(documents[0].active_row(), Some(&active("1", "tall")));

    let mut documents = [table(&document())];
    assert_eq!(
        attach_roots(&mut documents, vec![active("1", "tall"), active("1", "c1")]).unwrap(),
        2
    );
    assert_eq!(documents[0].active_row(), None);

    let mut documents = [rule("rule.dsgcfgrule", &json!({}))];
    assert_eq!(
        attach_roots(&mut documents, vec![active("1", "tall")]).unwrap(),
        1
    );
    assert_eq!(attach_roots(&mut documents, Vec::new()).unwrap(), 0);
}

/// Features whose cell in active row `off` suppresses scope 314, computes
/// scope 315 and suppresses scopes 316, 318 and 319: the Base Feature of 314
/// and the Extrude of 315 store no suppression and carry the states feature
/// projection infers for them, 316 stores its state in its tail, the Thread
/// of 318 in its companion suppression flag, and the Sketch of 319 stores an
/// active state in its tail. The suppressed feature of scope 317 has no
/// column.
#[test]
fn the_active_row_decides_a_feature_whose_scope_stores_no_suppression() {
    let mut natives = Natives::complete();
    natives.scopes[0] =
        DesignParameterScope::empty(&natives.scopes[0].id, DesignFeatureKind::BaseFeature, 314);
    natives.neutral_features[0] = neutral_feature(&natives.scopes[0]);
    let mut inferred_suppressed = neutral_feature(&scope(315));
    inferred_suppressed.suppressed = Some(true);
    let mut stored_scope = scope(316);
    stored_scope.tail_flags = Some(DesignScopeTailFlags {
        suppression: [false, false],
        unevaluated: false,
        wide_state: None,
        state_offset: stored_scope.feature_ordinal_offset() + 1,
        no_result: false,
        rolled_back: false,
        no_result_offset: stored_scope.feature_ordinal_offset() + 4,
        envelope_offset: None,
    });
    let stored = neutral_feature(&stored_scope);
    let mut unlisted = neutral_feature(&scope(317));
    unlisted.suppressed = Some(true);
    let mut thread_scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#318"),
        DesignFeatureKind::Thread,
        318,
    );
    thread_scope.companion_suppressed = Some(crate::records::identity::Located {
        value: false,
        offset: thread_scope.feature_ordinal_offset() + 62,
    });
    let thread = neutral_feature(&thread_scope);
    let mut sketch_scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#319"),
        DesignFeatureKind::Sketch,
        319,
    );
    sketch_scope.tail_flags = stored_scope.tail_flags;
    let sketch = neutral_feature(&sketch_scope);
    natives.scopes.extend(vec![
        scope(315),
        stored_scope,
        scope(317),
        thread_scope,
        sketch_scope,
    ]);
    natives.neutral_features.extend([
        inferred_suppressed.clone(),
        stored.clone(),
        unlisted.clone(),
        thread.clone(),
        sketch.clone(),
    ]);
    let mut document = table(&table_document(
        "1",
        &[
            ("F", object_target("314", "DcFeature")),
            ("G", object_target("315", "DcFeature")),
            ("H", object_target("316", "DcFeature")),
            ("I", object_target("318", "DcFeature")),
            ("J", object_target("319", "DcFeature")),
        ],
        &[(
            "off",
            "Off",
            vec![
                ("F", bool_cell(false)),
                ("G", bool_cell(true)),
                ("H", bool_cell(false)),
                ("I", bool_cell(false)),
                ("J", bool_cell(false)),
            ],
        )],
        &["off"],
    ));
    document.set_active_row(active("1", "off")).unwrap();

    natives.attach(&[document]);
    let configured = natives
        .scopes
        .iter()
        .filter_map(|scope| Some((scope.record_index, scope.configured_suppression?)))
        .collect::<Vec<_>>();
    assert_eq!(configured, [(314, true), (315, false)]);
    assert_eq!(
        natives
            .scopes
            .iter()
            .find(|scope| scope.record_index == 317)
            .unwrap()
            .configured_suppression,
        None
    );
    assert!(natives
        .scopes
        .iter()
        .find(|scope| scope.record_index == 316)
        .unwrap()
        .stored_suppression()
        .is_some());
}

/// Active row `off` suppresses the `Assemble` scope 314, whose state bytes are
/// clear, and activates the `Assemble` scope 315, whose state bytes mark it
/// suppressed. The row supplies the state of 314 only.
#[test]
fn the_active_row_decides_an_assemble_feature_whose_state_bytes_are_clear() {
    let mut natives = Natives::complete();
    let assemble = |id: &str, record_index, suppression| {
        let mut scope = DesignParameterScope::empty(id, DesignFeatureKind::Assemble, record_index);
        scope.tail_flags = Some(DesignScopeTailFlags {
            suppression,
            unevaluated: false,
            wide_state: None,
            state_offset: scope.feature_ordinal_offset() + 1,
            no_result: false,
            rolled_back: false,
            no_result_offset: scope.feature_ordinal_offset() + 4,
            envelope_offset: None,
        });
        scope
    };
    natives.scopes[0] = assemble(&natives.scopes[0].id, 314, [false, false]);
    natives.neutral_features[0] = neutral_feature(&natives.scopes[0]);
    let suppressed = assemble(&scope(315).id, 315, [true, false]);
    natives.neutral_features.push(neutral_feature(&suppressed));
    natives.scopes.push(suppressed);
    let mut document = table(&table_document(
        "1",
        &[
            ("F", object_target("314", "DcFeature")),
            ("G", object_target("315", "DcFeature")),
        ],
        &[(
            "off",
            "Off",
            vec![("F", bool_cell(false)), ("G", bool_cell(true))],
        )],
        &["off"],
    ));
    document.set_active_row(active("1", "off")).unwrap();

    natives.attach(&[document]);
    let configured = natives
        .scopes
        .iter()
        .filter_map(|scope| Some((scope.record_index, scope.configured_suppression?)))
        .collect::<Vec<_>>();
    assert_eq!(configured, [(314, true)]);
}

/// Active row `off` suppresses scopes 314 and 315, whose tails store no
/// suppression. The Base Feature of 314 carries the active state feature
/// projection infers, and the feature of 315 states none. Each produces a
/// body, so each keeps its state and the row contradicts the features.
#[test]
fn a_feature_that_produces_a_body_keeps_its_state_under_a_suppressing_row() {
    let mut natives = Natives::complete();
    natives.scopes[0] =
        DesignParameterScope::empty(&natives.scopes[0].id, DesignFeatureKind::BaseFeature, 314);
    let mut unstated = neutral_feature(&scope(315));
    unstated.suppressed = None;
    natives.neutral_features[0] = neutral_feature(&natives.scopes[0]);
    natives.scopes.push(scope(315));
    for (scope, body) in natives
        .scopes
        .iter_mut()
        .zip(["f3d:test:body#1", "f3d:test:body#2"])
    {
        scope.output_bodies = vec![BodyId::mint(body).unwrap()];
    }
    natives.neutral_features.push(unstated);
    let mut document = table(&table_document(
        "1",
        &[
            ("F", object_target("314", "DcFeature")),
            ("G", object_target("315", "DcFeature")),
        ],
        &[(
            "off",
            "Off",
            vec![("F", bool_cell(false)), ("G", bool_cell(false))],
        )],
        &["off"],
    ));
    document.set_active_row(active("1", "off")).unwrap();

    natives.attach(&[document]);
    assert!(natives
        .scopes
        .iter()
        .all(|scope| scope.configured_suppression.is_none()));
}

#[test]
fn configuration_row_losses_do_not_need_arena_configurations() {
    use crate::loss::F3dLossCode;
    let mut table = table(&document());
    table.set_active_row(active("1", "tall")).unwrap();
    let scope = scope(600);
    let feature = crate::design::features::Feature {
        id: crate::record_ids::neutral_feature_id(&scope),
        scope: &scope,
        ordinal: 0,
        name: "feature".to_owned(),
        suppressed: true,
        sketch: None,
    };
    let native = crate::native::F3dNative {
        design_configurations: vec![
            table,
            rule("partial.dsgcfgrule", &json!({"when": "w > 1", "x": 7})),
        ],
        design_parameter_scopes: vec![scope.clone()],
        ..Default::default()
    };
    let mut losses = Vec::new();
    let rows =
        crate::design_v11::configurations::rows(&native.into(), &[], &[feature], &mut losses)
            .unwrap();
    assert_eq!(rows.len(), 2);
    let [note] = losses.as_slice() else {
        panic!("one free-rule loss: {losses:?}")
    };
    assert_eq!(note.code, F3dLossCode::ConfigurationRuleUnbound.kind());
    assert!(note.message.starts_with("1 "));
}

#[test]
fn unreadable_configuration_rows_report_projection_loss() {
    use crate::loss::F3dLossCode;
    let other = DesignConfiguration::try_new(
        "Other.dsgcfg".into(),
        DesignConfigurationKind::Table,
        document().as_object().unwrap().clone(),
    )
    .unwrap();
    let native = crate::native::F3dNative {
        design_configurations: vec![table(&document()), other],
        ..Default::default()
    };
    let mut losses = Vec::new();
    let rows =
        crate::design_v11::configurations::rows(&native.into(), &[], &[], &mut losses).unwrap();
    assert!(rows.is_empty());
    assert!(losses
        .iter()
        .any(|note| note.code == F3dLossCode::ConfigurationProjectionNative.kind()));
}

#[test]
fn unreadable_configuration_document_keeps_its_sibling_document() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    let bad = "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.bad.dsgcfg";
    zip.start_file(bad, stored).unwrap();
    zip.write_all(b"[").unwrap();
    zip.start_file(ENTRY, stored).unwrap();
    zip.write_all(&json::to_vec(&document()).unwrap()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    let mut given_up = Vec::new();
    let decoded = super::decode_configurations(&ctx, &scan, &mut given_up).unwrap();
    assert_eq!(decoded.documents.len(), 1);
    assert_eq!(decoded.documents[0].entry_name().as_str(), ENTRY);
    assert_eq!(given_up.len(), 1);
    assert_eq!(given_up[0].kind(), crate::container::ENTRY_PART);
    assert_eq!(given_up[0].name(), Some(bad));
    let unreadable = given_up[0].loss();
    assert_eq!(
        unreadable.code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(
        unreadable
            .message
            .starts_with(&format!("part archive-entry {bad:?} stream=\"\" offset=")),
        "{}",
        unreadable.message
    );
    assert!(
        unreadable
            .message
            .contains(&format!("record={}: ", given_up[0].id())),
        "{}",
        unreadable.message
    );
}

#[test]
fn each_document_of_an_archive_states_the_rows_of_its_own_table() {
    let mut documents = Vec::new();
    for key in [None, Some("part-7")] {
        let mut native = table(&document());
        native.set_active_row(active("1", "tall")).unwrap();
        let mut wire = cadmpeg_core::serde_erase::json::to_value(&native).unwrap();
        if let Some(key) = key {
            wire["id"] = crate::ids::qualify(wire["id"].as_str().unwrap(), key)
                .unwrap()
                .into();
        }
        documents.push(cadmpeg_core::serde_erase::json::from_value(wire).unwrap());
    }
    let native = crate::native::F3dNative {
        design_configurations: documents,
        ..Default::default()
    };
    let rows =
        crate::design_v11::configurations::rows(&native.into(), &[], &[], &mut Vec::new()).unwrap();
    let tall = crate::ids::neutral_configuration_id(ENTRY, "tall");
    let member = crate::ids::qualify(tall.as_str(), "part-7").unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .filter(|row| row.active)
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        [tall.as_str(), member.as_str()]
    );
}

#[test]
fn configurations_without_history_are_reported_as_unscoped() {
    let native = table(&document());
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_configurations", &[native])
            .unwrap();
        crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    assert!(ir.design.configurations.is_empty());
    let notes = losses
        .iter()
        .filter(|note| {
            note.code == crate::loss::F3dLossCode::ConfigurationReferencedDesignUnscoped.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].message.contains("2 configuration row(s)"));
}
