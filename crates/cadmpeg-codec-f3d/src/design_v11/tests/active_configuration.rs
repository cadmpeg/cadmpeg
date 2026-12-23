// SPDX-License-Identifier: Apache-2.0
//! Property cells of the active configuration row.

use super::*;
use crate::loss::F3dLossCode;

/// The configuration properties that the projection of one active row with
/// `cells` names, where the scope's definition states `part_number` and
/// `description`.
fn unprojected_active_cells(
    cells: &[(&str, &str)],
    part_number: Option<&str>,
    description: Option<&str>,
) -> Vec<String> {
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let mut definition =
        ProductDefinition::root(root, cadmpeg_ir::products::ExternalDocument::default());
    definition.part_number = part_number.map(str::to_owned);
    definition.description = description.map(str::to_owned);
    let row = configuration("", "wide", true, cells);
    let id = row.id.clone();
    let mut losses = Vec::new();
    let projected = super::super::configurations::project(
        &[row],
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[
            ProductDefinition::new(
                crate::ids::archive_product_definition_id(),
                cadmpeg_ir::products::Storage::Embedded,
            ),
            definition,
        ],
        &mut losses,
    );
    assert_eq!(
        projected.records[0].overrides,
        cadmpeg_ir::design::configuration::Overrides::default()
    );
    losses
        .iter()
        .flat_map(|loss| {
            assert_eq!(
                loss.code,
                F3dLossCode::ConfigurationPropertyUnprojected.kind()
            );
            let (_, named) = loss.message.split_once(": ").unwrap();
            named
                .split("; ")
                .map(|cell| cell.strip_suffix(&format!(" in {id}")).unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn an_active_part_number_cell_is_stated_by_a_definition_that_agrees() {
    let cells = |text| [("property:Part Number", text)];
    let unprojected = |text, stored| unprojected_active_cells(&cells(text), stored, None);
    assert!(unprojected("W-1", Some("W-1")).is_empty());
    assert!(unprojected("", Some("wide")).is_empty());
    for (text, stored) in [
        ("W-1", Some("W-2")),
        ("W-1", Some("wide")),
        ("W-1", None),
        ("", Some("W-1")),
        ("", None),
    ] {
        assert_eq!(
            unprojected(text, stored),
            ["property:Part Number"],
            "{text:?} against {stored:?}"
        );
    }
}

#[test]
fn an_active_description_cell_is_stated_by_a_definition_that_agrees() {
    let cells = |text| [("property:Description", text)];
    let unprojected = |text, stored| unprojected_active_cells(&cells(text), Some("W-1"), stored);
    assert!(unprojected("Base", Some("Base")).is_empty());
    assert!(unprojected("", None).is_empty());
    assert_eq!(
        unprojected_active_cells(&cells(""), None, None),
        ["property:Description"],
        "an empty cell against a definition with no stored property"
    );
    for (text, stored) in [("Base", Some("Other")), ("Base", None), ("", Some("Other"))] {
        assert_eq!(
            unprojected(text, stored),
            ["property:Description"],
            "{text:?} against {stored:?}"
        );
    }
}

#[test]
fn an_empty_part_number_cell_of_another_row_is_named_as_an_assumption() {
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let mut definition =
        ProductDefinition::root(root, cadmpeg_ir::products::ExternalDocument::default());
    definition.part_number = Some("wide".to_owned());
    let rows = [
        configuration("", "wide", true, &[("property:Part Number", "")]),
        configuration("", "typed", false, &[("property:Part Number", "N-1")]),
        configuration("", "blank", false, &[("property:Part Number", "")]),
    ];
    let mut losses = Vec::new();
    super::super::configurations::project(
        &rows,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[definition],
        &mut losses,
    );
    let [assumed] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        assumed.code,
        F3dLossCode::ConfigurationPartNumberNameAssumed.kind()
    );
    assert!(
        assumed.message.starts_with("1 ")
            && assumed.message.ends_with(&format!(": {}", rows[2].id)),
        "{}",
        assumed.message
    );
}

#[test]
fn another_property_of_the_active_row_is_named_by_the_loss() {
    assert_eq!(
        unprojected_active_cells(
            &[("property:Finish", "W-1"), ("property:Part Number", "W-1")],
            Some("W-1"),
            Some("W-1"),
        ),
        ["property:Finish"]
    );
}
