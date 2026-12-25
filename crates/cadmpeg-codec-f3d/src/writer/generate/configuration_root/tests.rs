// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;

use super::super::configuration_table::columns::Columns;
use super::{plan, ID_WIDTH};
use crate::design::configurations::{Configuration, TableRows};
use crate::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow, DesignConfigurationKind,
};
use crate::test_support::configuration_table::table_document;

const TABLE: &str = "FusionAssetName[Active]/DesignConfigurationTable.BlobParts/DesignConfigurationTable.synthetic.dsgcfg";

fn table(entry: &str, table_id: &str, rows: &[&str]) -> DesignConfiguration {
    let names = rows
        .iter()
        .map(|row| format!("Row {row}"))
        .collect::<Vec<_>>();
    let payload = table_document(
        table_id,
        &[],
        &rows
            .iter()
            .zip(&names)
            .map(|(row, name)| (*row, name.as_str(), Vec::new()))
            .collect::<Vec<_>>(),
        rows,
    );
    DesignConfiguration::try_new(
        entry.into(),
        DesignConfigurationKind::Table,
        payload.as_object().unwrap().clone(),
    )
    .unwrap()
}

fn documents() -> Vec<DesignConfiguration> {
    vec![table(TABLE, "1", &["small", "large"])]
}

fn id(row: &str) -> cadmpeg_ir::design::ids::ConfigurationId {
    crate::ids::neutral_configuration_id(TABLE, row)
}

/// Configured objects that name no record.
fn columns() -> Columns<'static> {
    Columns::linked(
        crate::design::configurations::ConfigurationTargets {
            parameters: &[],
            owners: &[],
            scopes: &[],
            document: None,
        },
        Vec::new(),
        Vec::new(),
    )
}

/// The configurations the decoder states for `documents`, and their table.
fn projection(documents: &[DesignConfiguration]) -> TableRows {
    columns().decoded(documents).unwrap()
}

/// The configurations the decoder states for `documents`.
fn decoded(documents: &[DesignConfiguration]) -> Vec<Configuration> {
    projection(documents).configurations
}

/// A document to write and the configurations to write into its tables.
struct Target {
    ir: CadIr,
    rows: Vec<Configuration>,
}

/// The plan of the root record of `target` over `documents`, with the losses
/// of the written configuration documents before its own, and the documents
/// it writes.
fn planning(
    target: &Target,
    documents: &[DesignConfiguration],
) -> (super::Plan, Vec<DesignConfiguration>) {
    let decoded = projection(documents);
    let (written, mut losses) = super::super::configuration_table::regenerate(
        documents,
        &decoded,
        &target.rows,
        &columns(),
        None,
    )
    .unwrap();
    let mut plan = plan(&target.ir, documents, decoded.table, &written, &target.rows);
    losses.append(&mut plan.losses);
    plan.losses = losses;
    (plan, written.documents.into_owned())
}

/// A document over `documents` whose stored table names `flagged` active
/// and whose design scopes state each of `scopes` active.
fn document(
    documents: &[DesignConfiguration],
    flagged: &[cadmpeg_ir::design::ids::ConfigurationId],
    scopes: &[cadmpeg_ir::design::ids::ConfigurationId],
) -> Target {
    let mut ir = CadIr::empty();
    let mut rows = decoded(documents);
    for configuration in &mut rows {
        configuration.active = flagged.contains(&configuration.id);
    }
    for (ordinal, scope) in scopes.iter().enumerate() {
        ir.design.scopes.push(DesignScope {
            definition: ProductDefinitionId::mint(format!("test:design:product#{ordinal}"))
                .unwrap(),
            roots: Vec::new(),
            active_configuration: Some(scope.clone()),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
    }
    Target { ir, rows }
}

/// Two texts: a table id and a row id, or a loss code and its message.
type Pair = (String, String);

/// The table id and row id the root record of `target` names, and the code and
/// message of each loss.
fn planned(target: &Target, documents: &[DesignConfiguration]) -> (Option<Pair>, Vec<Pair>) {
    let (plan, _) = planning(target, documents);
    let losses = plan
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.clone()))
        .collect();
    let root = plan.root.map(|root| (root.table_id, root.row_id));
    (root, losses)
}

fn row(table: &str, row: &str) -> Pair {
    (table.to_owned(), row.to_owned())
}

#[test]
fn a_scope_row_wins_over_the_flagged_row_of_its_table_with_a_charge() {
    let (root, losses) = planned(
        &document(&documents(), &[id("large")], &[id("small")]),
        &documents(),
    );
    assert_eq!(root, Some(row("1", "small")));
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].0, "export/value.unwritable");
    assert!(losses[0].1.contains(id("large").as_str()));
    assert!(!losses[0].1.contains(id("small").as_str()));
}

#[test]
fn an_active_configuration_of_an_empty_table_document_is_named_in_its_new_table() {
    let empty = vec![DesignConfiguration::try_new(
        TABLE.into(),
        DesignConfigurationKind::Table,
        serde_json::Map::new(),
    )
    .unwrap()];
    let (plan, written) = planning(&document(&documents(), &[id("large")], &[]), &empty);
    let table = &written[0].tables()[0];
    let root = plan.root.expect("a root record");
    assert_eq!(
        (root.table_id.as_str(), root.row_id.as_str()),
        (table.id.as_str(), "large")
    );
    assert_eq!(plan.losses.len(), 1, "{:#?}", plan.losses);
    assert_eq!(
        plan.losses[0].code.to_string(),
        "export/record.residual-unavailable"
    );
    assert!(plan.losses[0].message.contains("DR-1069"));
}

#[test]
fn a_row_id_cut_that_names_another_row_is_written_unique_with_a_charge() {
    let long = "r".repeat(ID_WIDTH + 1);
    let cut = "r".repeat(ID_WIDTH);
    let documents = vec![table(TABLE, "1", &[&long, &cut])];
    let target = document(&documents, &[id(&long)], &[]);
    let (root, losses) = planned(&target, &documents);
    let unique = format!("{}-1", "r".repeat(ID_WIDTH - 2));
    assert_eq!(root, Some(row("1", &unique)));
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].0, "export/value.unwritable");
    assert!(losses[0].1.contains("names another row"));
    assert!(losses[0].1.contains(id(&long).as_str()));

    let (plan, documents) = planning(&target, &documents);
    let written = DesignConfiguration::try_new(
        TABLE.into(),
        DesignConfigurationKind::Table,
        plan.payload(0, &documents[0]).into_owned(),
    )
    .unwrap();
    let rows = written.tables()[0]
        .rows
        .iter()
        .map(|row| row.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(rows, [unique.as_str(), cut.as_str()]);
}

#[test]
fn every_capacity_field_is_cut_at_a_character_boundary() {
    for field in crate::writer::CAPACITY_FIELDS {
        let widest = "\u{1F600}".repeat(field.width / 2);
        assert!(!field.fit(&widest).was_cut(), "{field:?}");
        let wider = format!("{}\u{1F600}", "a".repeat(field.width - 1));
        let fitted = field.fit(&wider);
        assert!(fitted.was_cut(), "{field:?}");
        assert_eq!(fitted.text, "a".repeat(field.width - 1));
    }
}

/// The document `configuration` at `index` as `plan` writes it.
fn written_by(
    plan: &super::Plan,
    index: usize,
    configuration: &DesignConfiguration,
) -> DesignConfiguration {
    DesignConfiguration::try_new(
        configuration.entry_name().clone(),
        DesignConfigurationKind::Table,
        plan.payload(index, configuration).into_owned(),
    )
    .unwrap()
}

/// `document` with the stated active row `row_id` of table `table_id`.
fn stating(mut document: DesignConfiguration, table_id: &str, row_id: &str) -> DesignConfiguration {
    document
        .set_active_row(DesignConfigurationActiveRow {
            record_index: 7,
            table_id: table_id.into(),
            row_id: row_id.into(),
        })
        .unwrap();
    document
}

#[test]
fn a_stated_row_with_an_empty_or_over_wide_id_is_charged() {
    let wide = "r".repeat(ID_WIDTH + 1);
    for (table_id, row_id) in [
        ("", "x"),
        ("1", ""),
        (wide.as_str(), "x"),
        ("1", wide.as_str()),
    ] {
        let documents = vec![stating(table(TABLE, "1", &[]), table_id, row_id)];
        let (root, losses) = planned(&document(&documents, &[], &[]), &documents);
        assert!(root.is_none(), "{table_id:?} {row_id:?}");
        assert_eq!(losses.len(), 1, "{losses:#?}");
        assert!(losses[0].1.contains(&format!(
            "{} table id {table_id} row id {row_id}",
            documents[0].id()
        )));
        assert!(losses[0]
            .1
            .contains("does not read back as the row of the document"));
    }
}

#[test]
fn an_edited_configuration_is_written_from_the_neutral_record() {
    let documents = documents();
    let mut target = document(&documents, &[id("large")], &[]);
    let configurations = &mut target.rows;
    let large = configurations
        .iter_mut()
        .find(|configuration| configuration.id == id("large"))
        .unwrap();
    large.name = Some("Huge".into());
    large.properties.insert(
        cadmpeg_core::nonblank_literal!("note"),
        "unstored".to_owned(),
    );
    large.ordinal = 0;
    let mut added = large.clone();
    added.id = id("added");
    added.name = Some("Added".into());
    added.ordinal = 1;
    added.active = false;
    configurations.retain(|configuration| configuration.id != id("small"));
    configurations.push(added);

    let (plan, written) = planning(&target, &documents);
    let root = plan
        .root
        .as_ref()
        .map(|root| row(&root.table_id, &root.row_id));
    assert_eq!(root, Some(row("1", "large")));
    let losses = plan
        .losses
        .iter()
        .map(|loss| (loss.code.to_string(), loss.message.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{losses:#?}");
    assert_eq!(losses[0].0, "export/edit.dropped");
    for charged in [id("large"), id("added")] {
        assert!(
            losses[0].1.contains(&format!("{charged}: properties.note")),
            "{losses:#?}"
        );
    }

    let written = written_by(&plan, 0, &written[0]);
    let names = written.tables()[0]
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row.name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(names, [("large", "Huge"), ("added", "Added")]);
}
