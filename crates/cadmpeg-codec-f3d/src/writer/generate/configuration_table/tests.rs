// SPDX-License-Identifier: Apache-2.0

use std::borrow::Cow;
use std::collections::BTreeSet;

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::scalar::Length;

use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;

use super::columns::Columns;
use super::{evaluated, regenerate, Written};
use crate::design::configurations::{read, CellValue, Configuration, ParameterCell, TableRows};
use crate::ids::neutral_configuration_id;
use crate::records::configuration::table::ConfiguredValue;
use crate::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow, DesignConfigurationKind,
};
use crate::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use crate::test_support::configuration_table::{
    bool_cell, expression_cell, object_target, property_target, string_cell, table_document,
    Natives, NeutralFeature,
};

/// The columns of `natives`.
fn columns(natives: &Natives) -> Columns<'_> {
    Columns::linked(
        natives.records(),
        natives.own_parameters(),
        natives.own_features(),
    )
}

/// The rows that `documents` read as.
fn decoded(natives: &Natives, documents: &[DesignConfiguration]) -> TableRows {
    read(&documents.iter().collect::<Vec<_>>(), &natives.targets()).unwrap()
}

/// The write of `configurations` over `documents`, which read as
/// `decoded`, in a document whose design scope states `scoped` active: the
/// written documents, and the losses of the table and of its read-back with
/// the row that the root record names active.
fn write_scoped<'a>(
    documents: &'a [DesignConfiguration],
    decoded: &TableRows,
    configurations: &'a [Configuration],
    natives: &Natives,
    scoped: Option<&ConfigurationId>,
) -> (Written<'a, 'a>, Vec<LossNote>) {
    let columns = columns(natives);
    let (written, mut losses) =
        regenerate(documents, decoded, configurations, &columns, None).unwrap();
    let mut ir = CadIr::empty();
    ir.design.scopes.extend(scoped.map(|scoped| DesignScope {
        definition: ProductDefinitionId::mint("test:design:product#0").unwrap(),
        roots: Vec::new(),
        active_configuration: Some(scoped.clone()),
        active_arrangements: std::collections::BTreeSet::new(),
        occurrences: std::collections::BTreeMap::new(),
        current: Vec::new(),
        unproduced: std::collections::BTreeSet::new(),
        unstated: None,
    }));
    let plan = super::super::configuration_root::plan(
        &ir,
        documents,
        decoded.table,
        &written,
        configurations,
    );
    losses.extend(written.feature_losses(plan.active(), &columns));
    (written, losses)
}

/// [`write_scoped`] in a document with no design scope.
fn write<'a>(
    documents: &'a [DesignConfiguration],
    decoded: &TableRows,
    configurations: &'a [Configuration],
    natives: &Natives,
) -> (Written<'a, 'a>, Vec<LossNote>) {
    write_scoped(documents, decoded, configurations, natives, None)
}

const ENTRY: &str =
    "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.w.dsgcfg";
const RULE: &str =
    "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationRule.w.dsgcfgrule";

/// [`Natives::complete`] with a length value for each neutral parameter.
fn natives() -> Natives {
    let mut natives = Natives::complete();
    for parameter in &mut natives.neutral_parameters {
        parameter.value = Some(CellValue::Length(Length::new(10.0).unwrap()));
    }
    natives
}

/// A table document whose columns name a property, parameter 202, the
/// parameter of owner 330 and the feature of scope 314, with rows `tall` and
/// `c1` in the order `c1`, `tall`; and a rule that activates `Tall`.
fn documents() -> Vec<DesignConfiguration> {
    let row = |id, name, height, computed| {
        (
            id,
            name,
            vec![
                ("P", string_cell(name)),
                ("H", expression_cell(height, 3.5)),
                ("D", expression_cell("10.00 mm", 1.0)),
                ("F", bool_cell(computed)),
            ],
        )
    };
    let table = table_document(
        "1",
        &[
            ("P", property_target("Part Number")),
            ("H", object_target("202", "UserParameterValue")),
            ("D", object_target("330", "ParameterDoubleValue")),
            ("F", object_target("314", "DcFeature")),
        ],
        &[
            row("tall", "Tall", "35 mm", false),
            row("c1", "Configuration 1", "25 mm", true),
        ],
        &["c1", "tall"],
    );
    vec![
        DesignConfiguration::try_new(
            ENTRY.into(),
            DesignConfigurationKind::Table,
            table.as_object().unwrap().clone(),
        )
        .unwrap(),
        DesignConfiguration::try_new(
            RULE.into(),
            DesignConfigurationKind::Rule,
            json!({"when": "Width > 1", "activate": "Tall"})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap(),
    ]
}

fn id(row: &str) -> ConfigurationId {
    neutral_configuration_id(ENTRY, row)
}

fn rule_key() -> String {
    format!("activation_rule:{RULE}")
}

/// The write of `documents` with the configurations they project, edited
/// by `edit`.
struct Outcome {
    /// Whether the write holds `documents` as stated.
    unchanged: bool,
    documents: Vec<DesignConfiguration>,
    /// The code and message of each loss.
    losses: Vec<(String, String)>,
    /// The configurations the written documents read back as.
    read: Vec<Configuration>,
    /// The edited configurations.
    configurations: Vec<Configuration>,
}

fn regenerated(
    natives: &Natives,
    documents: &[DesignConfiguration],
    edit: impl FnOnce(&mut Vec<Configuration>),
) -> Outcome {
    let decoded = decoded(natives, documents);
    let mut configurations = decoded.configurations.clone();
    edit(&mut configurations);
    let (written, losses) = write(documents, &decoded, &configurations, natives);
    Outcome {
        unchanged: matches!(written.documents, Cow::Borrowed(_)),
        documents: written.documents.into_owned(),
        losses: losses
            .iter()
            .map(|loss| (loss.code.to_string(), loss.message.clone()))
            .collect(),
        read: written.projection.configurations,
        configurations,
    }
}

fn configuration<'c>(configurations: &'c mut [Configuration], row: &str) -> &'c mut Configuration {
    configurations
        .iter_mut()
        .find(|configuration| configuration.id == id(row))
        .unwrap()
}

/// The ids of the rows of the written table, in `rowOrder` order.
fn rows(outcome: &Outcome) -> Vec<&str> {
    outcome.documents[0].tables()[0]
        .rows
        .iter()
        .map(|row| row.id.as_str())
        .collect()
}

/// Feature 0 of [`natives`] as [`State`] states it, and the losses of a
/// write of [`documents`], with row `c1` active in the source, whose active
/// row suppresses that feature: `tall` made active by the configurations
/// (`Moved`) or by the design scope (`Scoped`), or `c1` edited to suppress
/// it (`Edited`).
fn active_row_suppression(state: State, change: Change) -> (NeutralFeature, Vec<(String, String)>) {
    let mut natives = natives();
    match state {
        State::Undecided => natives.neutral_features[0].suppressed = None,
        State::Decided => natives.neutral_features[0].suppressed = Some(false),
    }
    if !matches!(state, State::Undecided) {
        store_active_feature_state(&mut natives.scopes[0]);
    }
    let feature = natives.neutral_features[0].clone();
    let mut documents = documents();
    documents[0]
        .set_active_row(DesignConfigurationActiveRow {
            record_index: 349,
            table_id: "1".into(),
            row_id: "c1".into(),
        })
        .unwrap();
    let decoded = decoded(&natives, &documents);
    let mut configurations = decoded.configurations.clone();
    let mut scoped = None;
    match change {
        Change::Moved => {
            configuration(&mut configurations, "c1").active = false;
            configuration(&mut configurations, "tall").active = true;
        }
        Change::Scoped => scoped = Some(id("tall")),
        Change::Edited => {
            configuration(&mut configurations, "c1")
                .features
                .insert(feature.id.clone(), false);
        }
    }
    let (_, losses) = write_scoped(
        &documents,
        &decoded,
        &configurations,
        &natives,
        scoped.as_ref(),
    );
    (
        feature,
        losses
            .iter()
            .map(|loss| (loss.code.to_string(), loss.message.clone()))
            .collect(),
    )
}

/// How [`active_row_suppression`] makes the active row suppress the feature.
#[derive(Debug, Clone, Copy)]
enum Change {
    Moved,
    Scoped,
    Edited,
}

/// The current state of the feature of [`active_row_suppression`]: a
/// suppression of `None`, or a feature that is not suppressed.
#[derive(Debug, Clone, Copy)]
enum State {
    Undecided,
    Decided,
}

#[test]
fn a_feature_the_written_active_row_suppresses_is_charged() {
    for state in [State::Undecided, State::Decided] {
        for change in [Change::Moved, Change::Scoped, Change::Edited] {
            let (feature, losses) = active_row_suppression(state, change);
            assert_eq!(losses.len(), 1, "{state:?} {change:?}: {losses:#?}");
            let (code, message) = &losses[0];
            assert_eq!(code, "export/value.unwritable");
            assert!(
                message.contains(&format!(
                    "{} stated {{\"kind\":\"active\",\"outputs\":[]}}, the active row states {{\"kind\":\"suppressed\"}}",
                    feature.id
                )),
                "{state:?} {change:?}: {losses:#?}"
            );
        }
    }
}

fn store_active_feature_state(scope: &mut DesignParameterScope) {
    let offset = scope.feature_ordinal_offset();
    scope.tail_flags = Some(DesignScopeTailFlags {
        suppression: [false, false],
        unevaluated: false,
        wide_state: None,
        state_offset: offset + 1,
        no_result: false,
        rolled_back: false,
        no_result_offset: offset + 4,
        envelope_offset: None,
    });
}

/// The table documents of [`documents`] with `row` active.
fn active_in_source(row: &str) -> Vec<DesignConfiguration> {
    let mut documents = documents();
    documents[0]
        .set_active_row(DesignConfigurationActiveRow {
            record_index: 349,
            table_id: "1".into(),
            row_id: row.into(),
        })
        .unwrap();
    documents
}

#[test]
fn a_changed_cell_is_written_from_the_configuration() {
    let natives = natives();
    let hh = natives.neutral_parameters[0].id.clone();
    let feature = natives.neutral_features[0].id.clone();
    let outcome = regenerated(&natives, &documents(), |configurations| {
        let tall = configuration(configurations, "tall");
        tall.properties.insert(
            NonBlankString::new("property:Part Number").unwrap(),
            "T-2".to_owned(),
        );
        tall.parameters.insert(
            hh.clone(),
            ParameterCell {
                expression: "40 mm".into(),
                value: Some(CellValue::Length(Length::new(40.0).unwrap())),
            },
        );
        tall.features.insert(feature.clone(), true);
    });
    assert!(!outcome.unchanged);
    assert_eq!(outcome.losses, Vec::new());
    assert_eq!(outcome.read, outcome.configurations);
    let tall = &outcome.documents[0].tables()[0].rows[1];
    let height = tall
        .cells
        .iter()
        .find(|cell| cell.column_id == "H")
        .unwrap();
    assert!(matches!(
        &height.value,
        ConfiguredValue::Parameter { expression, value, .. }
            if expression == "40 mm" && value.get() == 4.0
    ));
}

#[test]
fn an_added_row_and_a_removed_row_are_written_from_the_configurations() {
    let outcome = regenerated(&natives(), &documents(), |configurations| {
        configurations.retain(|configuration| configuration.id != id("c1"));
        let tall = configuration(configurations, "tall");
        tall.ordinal = 0;
        let mut wide = tall.clone();
        wide.id = id("wide");
        wide.name = Some("Wide".into());
        wide.ordinal = 1;
        wide.properties.remove(rule_key().as_str());
        configurations.push(wide);
    });
    assert_eq!(outcome.losses, Vec::new());
    assert_eq!(rows(&outcome), ["tall", "wide"]);
    let mut expected = outcome.configurations.clone();
    expected.sort_by(|left, right| left.id.cmp(&right.id));
    assert_eq!(outcome.read, expected);
    let stored = outcome.documents[0].payload()["tables"][0]["rows"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(stored, 2);
}

#[test]
fn a_renamed_configuration_keeps_its_rule() {
    let outcome = regenerated(&natives(), &documents(), |configurations| {
        configuration(configurations, "tall").name = Some("Towering".into());
    });
    assert_eq!(outcome.losses, Vec::new());
    assert_eq!(outcome.read, outcome.configurations);
    assert_eq!(outcome.documents[1].rule().unwrap()["activate"], "Towering");
    assert_eq!(outcome.documents[1].rule().unwrap()["when"], "Width > 1");
}

#[test]
fn an_added_configuration_whose_id_names_no_row_is_written_under_a_generated_row_id() {
    let natives = natives();
    let documents = documents();
    let decoded = decoded(&natives, &documents);
    let mut configurations = decoded.configurations.clone();
    let mut added = configurations[0].clone();
    added.id = ConfigurationId::mint("test:configuration:variant#added").unwrap();
    added.name = Some("Added".into());
    added.ordinal = 2;
    added.properties.clear();
    configurations.push(added);
    let (written, losses) = write(&documents, &decoded, &configurations, &natives);
    let (row, configuration) = written.generated.iter().next().unwrap();
    assert_eq!(configuration, "test:configuration:variant#added");
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].code.to_string(), "export/value.unwritable");
    assert!(losses[0]
        .message
        .contains(&format!("test:configuration:variant#added as {row}")));
    let read = written
        .projection
        .configurations
        .iter()
        .find(|configuration| configuration.id.as_str() == row)
        .unwrap();
    assert_eq!(read.name.as_deref(), Some("Added"));
    assert_eq!(read.ordinal, 2);
}

#[test]
fn a_length_is_written_in_the_centimetres_nearest_the_length() {
    let natives = natives();
    let columns = columns(&natives);
    let parameter = natives.neutral_parameters[0].id.clone();
    let read_back = |millimetres: f64| {
        let value = CellValue::Length(Length::new(millimetres).unwrap());
        let written = evaluated(&parameter, &value, &columns).unwrap();
        match columns.parameter_value(&parameter, written) {
            Some(CellValue::Length(length)) => length.get(),
            other => panic!("{millimetres} reads back as {other:?}"),
        }
    };
    for millimetres in [10.0, 1000.0, 0.0] {
        assert_eq!(read_back(millimetres), millimetres);
    }
    for millimetres in [0.3, 1.0 / 3.0, 25.4, 123.456_789, 1e-9] {
        let read = read_back(millimetres);
        assert!(
            (read - millimetres).abs() <= millimetres * f64::EPSILON,
            "{millimetres} reads back as {read}"
        );
    }
    assert_eq!(
        evaluated(&parameter, &CellValue::Integer(3), &columns),
        None
    );
}

/// A move of the active row from `c1` to `tall` writes the stored
/// `testRowData` entry with the value of row `tall`, and charges the rewrite.
#[test]
fn a_moved_active_row_writes_the_test_rows_of_its_row() {
    let natives = natives();
    let columns = columns(&natives);
    let mut documents = active_in_source("c1");
    let mut payload = documents[0].payload().clone();
    payload.insert(
        "testRowData".into(),
        json!([json!({
            "DataType": "StringOptionValue",
            "ColumnUniqueID": "P",
            "Value": "Configuration 1",
            "Option": 1
        })
        .to_string()]),
    );
    documents[0] = documents[0].with_payload(payload).unwrap();
    let decoded = columns.decoded(&documents).unwrap();
    let mut configurations = decoded.configurations.clone();
    configuration(&mut configurations, "c1").active = false;
    configuration(&mut configurations, "tall").active = true;
    let (written, _) = regenerate(&documents, &decoded, &configurations, &columns, None).unwrap();
    let tall = id("tall");
    let stored = id("c1");
    let mut losses = Vec::new();
    let test_rows = written
        .test_rows(
            Some(tall.as_str()),
            &columns,
            None,
            &BTreeSet::new(),
            &mut losses,
        )
        .expect("rewritten testRowData");
    assert_eq!(test_rows.index, 0);
    let payload = test_rows.payload.unwrap();
    let entries = payload["testRowData"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| serde_json::from_str::<serde_json::Value>(entry.as_str().unwrap()).unwrap())
        .map(|entry| (entry["ColumnUniqueID"].as_str().unwrap().to_owned(), entry))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        entries["P"],
        json!({
            "ColumnUniqueID": "P",
            "DataType": "StringOptionValue",
            "Option": 1,
            "Value": "Tall"
        })
    );
    assert_eq!(entries["H"]["Expression"], "35 mm");
    assert_eq!(entries["D"]["Expression"], "10.00 mm");
    assert_eq!(entries["F"]["Value"], false);
    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("writes testRowData entries")),
        "{losses:#?}"
    );
    assert!(written
        .test_rows(
            Some(stored.as_str()),
            &columns,
            None,
            &BTreeSet::new(),
            &mut Vec::new()
        )
        .is_none());
}

mod target;
