// SPDX-License-Identifier: Apache-2.0
//! A configuration table saved as CADIR JSON, read back and written as F3D
//! with its decode sidecar: the written table states the configurations of
//! the `design` records (cadir-v11.md §5.11).

mod parameter_patch;
pub(crate) mod read_back;

use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::num::NonZeroI8;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::configuration::{
    DefinitionOverride, DesignConfiguration, ParameterOverride, PartNumber,
};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::{CadIr, SourceFidelity};
use serde_json::Value;

use crate::design::configurations::{CellValue, ConfigurationTargets, OwnParameter};
use crate::records::configuration::table::{AdmittedTables, ColumnTarget, ConfiguredValue};
use crate::records::configuration::{
    DesignConfiguration as TableDocument, DesignConfigurationKind,
};
use crate::test_support::configuration_table::{
    bool_cell, expression_cell, object_target, property_target, root_record, string_cell,
    table_document, with_root_segment_in, written_on, ROOT_RECORD,
};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

const SOURCE: &[u8] = include_bytes!("../../../../corpus/f3d/region_A.f3d");

/// What [`fixture`] configures.
pub(crate) struct Fixture {
    /// The entry of the table document.
    pub(crate) entry: String,
    /// The length parameter of column `W`.
    pub(crate) width: ParameterId,
    /// The feature of column `S`.
    pub(crate) feature: FeatureId,
}

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes.to_vec()), &DecodeOptions::default())
        .expect("decode")
}

/// `archive` with the member `entry` holding `payload`.
pub(crate) fn replaced(archive: &[u8], entry: &str, payload: &[u8]) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let member = source.by_index_raw(index).unwrap();
        if member.name().unwrap() == entry {
            drop(member);
            zip.start_file(entry, stored).unwrap();
            zip.write_all(payload).unwrap();
        } else {
            zip.raw_copy_file(member).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

/// The entry of the one empty table document of `ir`.
fn empty_table(ir: &CadIr) -> String {
    let documents = f3d_native(ir).design_configurations;
    let mut empty = documents.iter().filter(|document| {
        document.kind() == DesignConfigurationKind::Table && document.payload().is_empty()
    });
    let entry = empty
        .next()
        .expect("an empty table document")
        .entry_name()
        .clone();
    assert!(empty.next().is_none());
    entry
}

/// The stored records that configuration columns name.
fn records(native: &crate::native::F3dNative) -> ConfigurationTargets<'_> {
    ConfigurationTargets {
        parameters: &native.design_parameters,
        owners: &native.design_parameter_owners,
        scopes: &native.design_parameter_scopes,
        document: None,
    }
}

/// The target of a column that names the parameter `id`.
fn parameter_target(native: &crate::native::F3dNative, id: &ParameterId) -> Option<ColumnTarget> {
    let record = native
        .design_parameters
        .iter()
        .find(|record| crate::record_ids::neutral_parameter_id(record) == *id)?;
    let target = native
        .design_parameter_owners
        .iter()
        .find(|owner| {
            owner.parameter_record_index() == record.record_index
                && crate::ids::native_stream(owner.id()) == crate::ids::native_stream(&record.id)
        })
        .map_or(ColumnTarget::Parameter(record.record_index), |owner| {
            ColumnTarget::OwnedParameter(owner.record_index())
        });
    (records(native).parameter(&target)?.id == record.id).then_some(target)
}

/// The target of a column that names the feature `id`.
fn feature_target(native: &crate::native::F3dNative, id: &FeatureId) -> Option<ColumnTarget> {
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| crate::record_ids::neutral_feature_id(scope) == *id)?;
    (records(native).scope(scope.record_index)?.id == scope.id)
        .then_some(ColumnTarget::Feature(scope.record_index))
}

/// The `object` value of a column of `target`.
fn object(target: &ColumnTarget) -> Value {
    match target {
        ColumnTarget::Parameter(record) => object_target(&record.to_string(), "UserParameterValue"),
        ColumnTarget::OwnedParameter(record) => {
            object_target(&record.to_string(), "ParameterDoubleValue")
        }
        ColumnTarget::Feature(record) => object_target(&record.to_string(), "DcFeature"),
        ColumnTarget::Property(_) => unreachable!("a record column"),
    }
}

/// The source with its empty table document holding a table `1` whose
/// columns are a part number `P`, a feature `S` and, where `width` holds, a
/// length parameter `W`, and whose rows are `a` (`20 mm`, computed), `b`
/// (`7 mm`, suppressed) and `c` (`12 mm`, computed), with a root record
/// that names row `a` active and a `testRowData` entry of each column with
/// the value of row `a`, decoded.
pub(crate) fn fixture(width: bool) -> (DecodeResult, Fixture) {
    fixture_with_description(width, false)
}

fn fixture_with_description(width: bool, description: bool) -> (DecodeResult, Fixture) {
    let plain = decode(SOURCE);
    let ir = plain.ir();
    let entry = empty_table(ir);
    let (length, length_target) = length(ir);
    let (feature, feature_target) = feature(ir);
    let mut columns = vec![
        ("P", property_target("Part Number")),
        ("S", object(&feature_target)),
    ];
    let mut a = vec![("P", string_cell("A-1")), ("S", bool_cell(true))];
    let mut b = vec![("P", string_cell("B-1")), ("S", bool_cell(false))];
    let mut c = vec![("P", string_cell("C-1")), ("S", bool_cell(true))];
    if description {
        columns.push(("D", property_target("Description")));
    }
    if width {
        columns.push(("W", object(&length_target)));
        a.push(("W", expression_cell("20 mm", 2.0)));
        b.push(("W", expression_cell("7 mm", 0.7)));
        c.push(("W", expression_cell("12 mm", 1.2)));
    }
    let mut document = table_document(
        "1",
        &columns,
        &[("a", "A", a), ("b", "B", b), ("c", "C", c)],
        &["a", "b", "c"],
    );
    let mut entries = vec![
        cadmpeg_core::json!({"DataType": "StringOptionValue", "ColumnUniqueID": "P", "Value": "A-1", "Option": 1}),
        cadmpeg_core::json!({"DataType": "BoolValue", "ColumnUniqueID": "S", "Value": true}),
    ];
    if width {
        let name = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == length)
            .and_then(|parameter| parameter.name.as_ref())
            .expect("the name of the length parameter")
            .as_str();
        entries.push(cadmpeg_core::json!({
            "DataType": "ParameterDoubleValue",
            "ColumnUniqueID": "W",
            "UserName": name,
            "Expression": "20 mm",
            "Value": 2.0
        }));
    }
    document["testRowData"] = entries
        .iter()
        .map(|entry| Value::from(entry.to_string()))
        .collect();
    let bytes = with_root_segment_in(
        replaced(SOURCE, &entry, &json::to_vec(&document).unwrap()),
        "FusionDesignSegmentType2",
        root_record(*b"256", ROOT_RECORD, "1", "a"),
    );
    let decoded = decode(&bytes);
    let stated = &decoded.ir().design;
    assert_eq!(
        stated.configurations.len(),
        3,
        "the fixture states its rows as design configurations: scopes {:?}",
        stated
            .scopes
            .iter()
            .map(|scope| (
                scope.definition.to_string(),
                scope.active_configuration.clone()
            ))
            .collect::<Vec<_>>(),
    );
    assert!(stated
        .scopes
        .iter()
        .any(|scope| scope.active_configuration.is_some()));
    let fixture = Fixture {
        entry,
        width: length,
        feature,
    };
    (decoded, fixture)
}

/// The first length parameter of `ir`'s design that a column can name, and
/// the column's target.
fn length(ir: &CadIr) -> (ParameterId, ColumnTarget) {
    let native = f3d_native(ir);
    ir.design
        .parameters
        .iter()
        .filter(|parameter| parameter.kind == Some(ValueKind::Quantity(Quantity::LENGTH)))
        .find_map(|parameter| {
            Some((
                parameter.id.clone(),
                parameter_target(&native, &parameter.id)?,
            ))
        })
        .unwrap_or_else(|| {
            panic!(
                "a design length parameter with a column target: {} design parameters",
                ir.design.parameters.len()
            )
        })
}

/// The first computed feature of `ir`'s design that a column can name, and
/// the column's target.
fn feature(ir: &CadIr) -> (FeatureId, ColumnTarget) {
    let native = f3d_native(ir);
    ir.design
        .features
        .iter()
        .filter(|feature| feature.suppressed != Some(Dimension::Literal(true)))
        .find_map(|feature| {
            let id = FeatureId::mint(feature.id.as_str()).unwrap();
            let target = feature_target(&native, &id)?;
            Some((id, target))
        })
        .unwrap_or_else(|| {
            panic!(
                "a computed design feature with a column target: {} design features, {} scopes",
                ir.design.features.len(),
                native.design_parameter_scopes.len()
            )
        })
}

/// The position of the table document at `entry`.
fn table(documents: &[TableDocument], entry: &str) -> usize {
    documents
        .iter()
        .position(|document| document.entry_name() == entry)
        .expect("the table document")
}

/// The one table of the table document at `entry` of `ir`.
fn stored_table(
    ir: &CadIr,
    entry: &str,
) -> crate::records::configuration::table::ConfigurationTable {
    let documents = f3d_native(ir).design_configurations;
    let mut tables = AdmittedTables::admit(documents[table(&documents, entry)].payload()).tables;
    assert_eq!(tables.len(), 1);
    tables.remove(0)
}

/// `ir` saved as CADIR JSON and read back.
fn saved(ir: &CadIr) -> CadIr {
    CadIr::from_json(&ir.to_canonical_json().expect("CADIR JSON")).expect("read back")
}

/// `ir` written with `sidecar` from the retained archive and decoded again,
/// with the losses of the write.
fn written_with_losses(ir: &CadIr, sidecar: &SourceFidelity) -> (DecodeResult, Vec<LossNote>) {
    let (report, bytes) = written_on(ir, Some(sidecar), &["verbatim_replay", "patched"]);
    (decode(&bytes), report.losses)
}

/// The `testRowData` entry of the column `column` of the table document at
/// `entry` of `ir`.
pub(crate) fn test_row(ir: &CadIr, entry: &str, column: &str) -> Value {
    let documents = f3d_native(ir).design_configurations;
    let mut entries = documents[table(&documents, entry)].payload()["testRowData"]
        .as_array()
        .expect("testRowData")
        .iter()
        .map(|entry| serde_json::from_str::<Value>(entry.as_str().unwrap()).unwrap())
        .filter(|entry| entry["ColumnUniqueID"] == column)
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 1, "{entries:?}");
    entries.remove(0)
}

/// The losses of `losses` that name `path`.
fn naming<'a>(losses: &'a [LossNote], path: &str) -> Vec<&'a LossNote> {
    losses
        .iter()
        .filter(|loss| loss.message.contains(path))
        .collect()
}

/// The id of the active configuration of the scope of `ir` that has one.
fn active(ir: &CadIr) -> Option<&cadmpeg_ir::design::ids::ConfigurationId> {
    ir.design
        .scopes
        .iter()
        .find_map(|scope| scope.active_configuration.as_ref())
}

/// `ir` written with `sidecar` from the retained archive and decoded again.
fn written(ir: &CadIr, sidecar: &SourceFidelity) -> DecodeResult {
    written_with_losses(ir, sidecar).0
}

/// The id of the column of `parameter` in the table document at `entry` of
/// `ir`.
fn parameter_column(ir: &CadIr, entry: &str, parameter: &ParameterId) -> String {
    let native = f3d_native(ir);
    let target = parameter_target(&native, parameter).expect("a column target");
    stored_table(ir, entry)
        .columns
        .into_iter()
        .find(|stored| stored.target == target)
        .expect("the column of the parameter")
        .id
}

/// The expression and the database-unit value of the cell of row `row` in
/// the column of `parameter` of the table document at `entry` of `ir`.
pub(crate) fn parameter_cell(
    ir: &CadIr,
    entry: &str,
    row: &str,
    parameter: &ParameterId,
) -> (String, f64) {
    let column = parameter_column(ir, entry, parameter);
    let table = stored_table(ir, entry);
    let row = table
        .rows
        .iter()
        .find(|stored| stored.id == row)
        .unwrap_or_else(|| panic!("row {row}"));
    let cell = row
        .cells
        .iter()
        .find(|cell| cell.column_id == column)
        .unwrap_or_else(|| panic!("row {} has no cell of column {column}", row.id));
    match &cell.value {
        ConfiguredValue::Parameter {
            expression, value, ..
        }
        | ConfiguredValue::OwnedParameter {
            expression, value, ..
        } => (expression.clone(), value.get()),
        other => panic!("a parameter cell: {other:?}"),
    }
}

/// The expression of the stored record of `parameter` of `ir`, and the value
/// in millimetres that the design parameter states.
pub(crate) fn own(ir: &CadIr, parameter: &ParameterId) -> (String, f64) {
    let stated = ir
        .design
        .parameters
        .iter()
        .find(|stated| stated.id == *parameter)
        .expect("the parameter");
    let Some(ParameterValue::Number(millimetres)) = &stated.value else {
        panic!("a length: {:?}", stated.value);
    };
    let record = f3d_native(ir)
        .design_parameters
        .into_iter()
        .find(|record| crate::record_ids::neutral_parameter_id(record) == *parameter)
        .expect("the stored record");
    (record.expression().to_owned(), millimetres.get())
}

/// The text of the cell of row `row` in the column of the document property
/// `key` of the table document at `entry` of `ir`.
pub(super) fn property_cell(ir: &CadIr, entry: &str, row: &str, key: &str) -> Option<String> {
    let table = stored_table(ir, entry);
    let column = table
        .columns
        .iter()
        .find(|column| column.target == ColumnTarget::Property(key.into()))
        .unwrap_or_else(|| panic!("a column of {key}"));
    let row = table
        .rows
        .iter()
        .find(|stored| stored.id == row)
        .unwrap_or_else(|| panic!("row {row}"));
    let cell = row.cells.iter().find(|cell| cell.column_id == column.id)?;
    match &cell.value {
        ConfiguredValue::Property { text, .. } => Some(text.clone()),
        other => panic!("a property cell: {other:?}"),
    }
}

/// The design configuration of `ir` named `name`.
pub(crate) fn named<'a>(ir: &'a CadIr, name: &str) -> &'a DesignConfiguration {
    ir.design
        .configurations
        .iter()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|stored| stored == name)
        })
        .unwrap_or_else(|| panic!("configuration {name}"))
}

/// The design configuration of `ir` named `name`, to edit.
pub(crate) fn named_mut<'a>(ir: &'a mut CadIr, name: &str) -> &'a mut DesignConfiguration {
    ir.design
        .configurations
        .iter_mut()
        .find(|configuration| {
            configuration
                .name
                .as_ref()
                .is_some_and(|stored| stored == name)
        })
        .unwrap_or_else(|| panic!("configuration {name}"))
}

/// A parameter override of `millimetres`.
pub(crate) fn length_override(millimetres: f64) -> ParameterOverride {
    let unit = Unit(vec![UnitFactor {
        symbol: UnitSymbol::Mm,
        power: NonZeroI8::new(1).unwrap(),
    }]);
    ParameterOverride {
        expression: Some(Expression::Neutral(Neutral(Node::Number {
            value: NonNegativeReal::new(millimetres).unwrap(),
            unit,
        }))),
        value: Some(ParameterValue::Number(
            FiniteReal::new(millimetres).unwrap(),
        )),
    }
}

#[test]
fn a_configuration_table_survives_a_cadir_write_and_read_whole() {
    let (decoded, fixture) = fixture(true);
    let read = saved(decoded.ir());
    assert_eq!(
        read.design.configurations,
        decoded.ir().design.configurations
    );
    assert_eq!(read.design.scopes, decoded.ir().design.scopes);
    let round_trip = written(&read, decoded.source_fidelity());
    assert_eq!(
        round_trip.ir().design.configurations,
        decoded.ir().design.configurations
    );
    assert_eq!(round_trip.ir().design.scopes, decoded.ir().design.scopes);
    assert_eq!(
        stored_table(round_trip.ir(), &fixture.entry),
        stored_table(decoded.ir(), &fixture.entry)
    );
}

#[test]
fn configuration_positions_edited_through_cadir_order_the_written_rows() {
    let (decoded, _) = fixture(true);
    let mut read = saved(decoded.ir());
    let first = named(&read, "A").position.unwrap();
    let second = named(&read, "B").position.unwrap();
    assert_ne!(first, second);
    named_mut(&mut read, "A").position = Some(second);
    named_mut(&mut read, "B").position = Some(first);

    let round_trip = written(&read, decoded.source_fidelity());
    for (name, position) in [("A", second), ("B", first)] {
        let configuration = named(round_trip.ir(), name);
        assert_eq!(configuration.id, named(&read, name).id);
        assert_eq!(configuration.position, Some(position));
    }
    assert_eq!(active(round_trip.ir()), active(&read));
}

#[test]
fn a_cell_edited_through_cadir_reaches_the_written_table() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let b = named_mut(&mut read, "B");
    let edited = length_override(9.0);
    b.overrides
        .parameters
        .insert(fixture.width.clone(), edited.clone());
    b.overrides
        .features
        .get_mut(&fixture.feature)
        .expect("row b suppresses the feature")
        .suppressed = Some(false);
    let round_trip = written(&read, decoded.source_fidelity());
    assert_eq!(
        parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width).0,
        "9 mm"
    );
    let b = named(round_trip.ir(), "B");
    assert_eq!(
        b.overrides.parameters[&fixture.width].expression,
        edited.expression
    );
    assert!(
        b.overrides
            .features
            .get(&fixture.feature)
            .is_none_or(|state| state.suppressed == Some(false)),
        "{:?}",
        b.overrides.features
    );
}

#[test]
fn a_parameter_no_column_names_gets_a_column() {
    let (decoded, fixture) = fixture(false);
    let before = stored_table(decoded.ir(), &fixture.entry).columns.len();
    let mut read = saved(decoded.ir());
    let added = length_override(3.0);
    named_mut(&mut read, "B")
        .overrides
        .parameters
        .insert(fixture.width.clone(), added.clone());
    let round_trip = written(&read, decoded.source_fidelity());
    assert_eq!(
        stored_table(round_trip.ir(), &fixture.entry).columns.len(),
        before + 1
    );
    assert_eq!(
        parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width).0,
        "3 mm"
    );
    assert_eq!(
        named(round_trip.ir(), "B").overrides.parameters[&fixture.width].expression,
        added.expression
    );
    let (expression, millimetres) = own(round_trip.ir(), &fixture.width);
    for unchanged in ["a", "c"] {
        let (cell, value) =
            parameter_cell(round_trip.ir(), &fixture.entry, unchanged, &fixture.width);
        assert_eq!(cell, expression, "row {unchanged}");
        assert!(
            (value - millimetres / 10.0).abs() < 1e-9,
            "row {unchanged}: {value}"
        );
    }
    for name in ["A", "C"] {
        let stated = named(round_trip.ir(), name)
            .overrides
            .parameters
            .get(&fixture.width);
        assert!(
            stated.is_none_or(|stated| stated.value
                == Some(ParameterValue::Number(
                    FiniteReal::new(millimetres).unwrap()
                ))),
            "{name}: {stated:?}"
        );
    }
    let documents = f3d_native(round_trip.ir()).design_configurations;
    let column = parameter_column(round_trip.ir(), &fixture.entry, &fixture.width);
    let entries = documents[table(&documents, &fixture.entry)].payload()["testRowData"]
        .as_array()
        .expect("testRowData")
        .iter()
        .map(|entry| serde_json::from_str::<Value>(entry.as_str().unwrap()).unwrap())
        .filter(|entry| entry["ColumnUniqueID"] == column.as_str())
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["DataType"], "ParameterDoubleValue");
    assert_eq!(entries[0]["Expression"], expression.as_str());
}

#[test]
fn a_configuration_added_through_cadir_is_a_row_of_the_written_table() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let mut added = named(&read, "B").clone();
    added.id =
        cadmpeg_ir::design::ids::ConfigurationId::mint("test:configuration:variant#d").unwrap();
    added.name = cadmpeg_core::text::NonBlankString::new("D");
    added.position = None;
    added.native_ref = None;
    added
        .overrides
        .parameters
        .insert(fixture.width.clone(), length_override(4.0));
    read.design.configurations.push(added);
    let round_trip = written(&read, decoded.source_fidelity());
    assert_eq!(
        named(round_trip.ir(), "D").overrides.parameters[&fixture.width].expression,
        length_override(4.0).expression
    );
    assert_eq!(stored_table(round_trip.ir(), &fixture.entry).rows.len(), 4);
}

#[test]
fn an_override_of_one_member_writes_the_cell_it_resolves_to() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let mut expression = length_override(9.0);
    expression.value = None;
    named_mut(&mut read, "B")
        .overrides
        .parameters
        .insert(fixture.width.clone(), expression);
    let mut value = length_override(5.0);
    value.expression = None;
    named_mut(&mut read, "C")
        .overrides
        .parameters
        .insert(fixture.width.clone(), value);
    let c = named(&read, "C").id.clone();
    let (round_trip, losses) = written_with_losses(&read, decoded.source_fidelity());
    let (text, evaluated) = parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width);
    assert_eq!(text, "9 mm");
    assert!((evaluated - 0.9).abs() < 1e-9, "{evaluated}");
    let (expression, millimetres) = own(round_trip.ir(), &fixture.width);
    let (text, cached) = parameter_cell(round_trip.ir(), &fixture.entry, "c", &fixture.width);
    assert_eq!(text, expression);
    assert!((cached - millimetres / 10.0).abs() < 1e-9, "{cached}");
    let stale = naming(
        &losses,
        &format!(
            "design.configurations[{c}].overrides.parameters[{}]",
            fixture.width
        ),
    );
    assert_eq!(stale.len(), 1, "{losses:#?}");
    assert_eq!(stale[0].code.to_string(), "export/value.unwritable");
    assert!(
        stale[0].message.contains("value of their expression"),
        "{stale:#?}"
    );
}

#[test]
fn a_value_of_another_kind_is_charged_once() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let c = named_mut(&mut read, "C");
    c.overrides.parameters.insert(
        fixture.width.clone(),
        ParameterOverride {
            expression: None,
            value: Some(ParameterValue::Boolean(true)),
        },
    );
    let c = c.id.clone();
    let (_, losses) = written_with_losses(&read, decoded.source_fidelity());
    let charged = naming(
        &losses,
        &format!(
            "design.configurations[{c}].overrides.parameters[{}]",
            fixture.width
        ),
    );
    assert_eq!(charged.len(), 1, "{losses:#?}");
}

/// An expression-only override that names another parameter caches the
/// value that parameter takes in the same configuration, its override there
/// among them.
#[test]
fn an_expression_that_names_a_parameter_caches_its_override_in_the_same_row() {
    let (decoded, fixture) = fixture(true);
    let mut ir = decoded.ir().clone();
    let mut depth = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == fixture.width)
        .expect("the design parameter")
        .clone();
    depth.id = ParameterId::mint("synthetic:test:parameter#depth").unwrap();
    depth.name = Some(cadmpeg_core::text::NonBlankString::new("depth").unwrap());
    let depth_id = depth.id.clone();
    ir.design.parameters.push(depth);
    let mut referenced = length_override(4.5);
    referenced.value = None;
    let b = named_mut(&mut ir, "B");
    b.overrides.parameters.insert(depth_id.clone(), referenced);
    b.overrides.parameters.insert(
        fixture.width.clone(),
        ParameterOverride {
            expression: Some(Expression::Neutral(Neutral(Node::Reference(
                ParameterRef {
                    target: RefTarget::Parameter(depth_id),
                    through: None,
                },
            )))),
            value: None,
        },
    );
    let mut losses = Vec::new();
    let stored = crate::test_support::configuration_table::rows(&ir);
    let rows = crate::design_v11::configurations::restate(
        &stored,
        &stored,
        &ir,
        &BTreeMap::new(),
        &BTreeMap::new(),
        crate::design_v11::configurations::ActiveRows::Design,
    )
    .into_rows(&mut losses)
    .rows;
    let b = rows
        .iter()
        .find(|row| row.name.as_deref() == Some("B"))
        .expect("row B");
    let cell = &b.parameters[&fixture.width];
    assert_eq!(cell.expression, "depth", "{losses:#?}");
    let Some(CellValue::Length(cached)) = cell.value else {
        panic!("a length: {cell:?}");
    };
    assert!((cached.get() - 4.5).abs() < 1e-9, "{cached:?}: {losses:#?}");
}

/// The retained Design root selects the active row. Moving the selection in
/// CADIR still keeps row `a` and its `testRowData` on the patch path.
#[test]
fn an_active_row_moved_in_the_design_keeps_the_stored_row_and_is_charged() {
    let (decoded, fixture) = fixture(true);
    let a = named(decoded.ir(), "A").id.clone();
    let b = named(decoded.ir(), "B").id.clone();
    let stored = test_row(decoded.ir(), &fixture.entry, "W");
    for (path, mut ir) in [
        ("decode", decoded.ir().clone()),
        ("CADIR read", saved(decoded.ir())),
    ] {
        ir.design
            .scopes
            .iter_mut()
            .find(|scope| scope.active_configuration.is_some())
            .unwrap()
            .active_configuration = Some(b.clone());
        let (round_trip, losses) = written_with_losses(&ir, decoded.source_fidelity());
        assert_eq!(active(round_trip.ir()), Some(&a), "{path}: {losses:#?}");
        assert_eq!(
            parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width).0,
            "7 mm",
            "{path}"
        );
        assert_eq!(
            test_row(round_trip.ir(), &fixture.entry, "W"),
            stored,
            "{path}"
        );
        let moved = losses
            .iter()
            .filter(|loss| {
                loss.code.to_string() == "export/value.unwritable"
                    && loss.message.contains("DesignConfigurationRoot")
                    && loss.message.contains(b.as_str())
            })
            .count();
        assert_eq!(moved, 1, "{path}: {losses:#?}");
        assert!(
            pinned(&losses, &b, &fixture.width).is_empty(),
            "{path}: {losses:#?}"
        );
    }
}

/// The editor marks the current state stale when it selects a different row.
#[test]
fn synthesis_writes_the_active_row_selected_through_the_editor() {
    let (decoded, _) = fixture(true);
    let mut ir = decoded.ir().clone();
    let b = named(&ir, "B").id.clone();
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.active_configuration.is_some())
        .unwrap()
        .definition
        .clone();
    ir.edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .unwrap()
        .set_active_configuration(&scope, &b)
        .unwrap();
    let (_, bytes) = written_on(&ir, Some(decoded.source_fidelity()), &["synthesized"]);
    let round_trip = decode(&bytes);
    assert_eq!(
        active(round_trip.ir()),
        Some(&named(round_trip.ir(), "B").id)
    );
}

/// A cell edited in the native table alone, of a row a design configuration
/// states: the design wins (cadir-v11.md §3.4, W2), in the write of the
/// decode and of the CADIR read with the sidecar, and in the rows the
/// generator restates without it.
#[test]
fn a_native_cell_edit_loses_to_the_design_configuration() {
    use crate::records::configuration::table::{set_cell, CellData};
    let (decoded, fixture) = fixture(true);
    let edit = |ir: &mut CadIr| {
        crate::test_support::native_fixture::update_f3d_native(ir, |native| {
            let document = native
                .design_configurations
                .iter_mut()
                .find(|document| *document.entry_name() == fixture.entry)
                .unwrap();
            let mut payload = document.payload().clone();
            set_cell(
                &mut payload,
                0,
                "b",
                "W",
                Some(&CellData::Expression {
                    expression: "3 mm".into(),
                    value: FiniteReal::new(0.3).unwrap(),
                }),
            );
            *document = document.with_payload(payload).unwrap();
        });
    };
    let mut held = decoded.ir().clone();
    edit(&mut held);
    let mut read = saved(decoded.ir());
    edit(&mut read);
    for (path, target) in [("decode", &held), ("CADIR read", &read)] {
        let (round_trip, losses) = written_with_losses(target, decoded.source_fidelity());
        assert_eq!(
            parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width).0,
            "7 mm",
            "{path}: {losses:#?}"
        );
    }
    let mut losses = Vec::new();
    let stored = crate::test_support::configuration_table::rows(&read);
    let edited = stored
        .iter()
        .find(|row| row.name.as_deref() == Some("B"))
        .unwrap();
    assert_eq!(edited.parameters[&fixture.width].expression, "3 mm");
    let restated = crate::design_v11::configurations::restate(
        &stored,
        &stored,
        &read,
        &BTreeMap::new(),
        &BTreeMap::new(),
        crate::design_v11::configurations::ActiveRows::Design,
    )
    .into_rows(&mut losses)
    .rows;
    let b = restated
        .iter()
        .find(|row| row.name.as_deref() == Some("B"))
        .expect("row B");
    assert_eq!(
        b.parameters[&fixture.width].expression, "7 mm",
        "{losses:#?}"
    );
}

#[test]
fn a_cell_edited_in_the_design_of_a_held_decode_reaches_the_written_table() {
    let (decoded, fixture) = fixture(true);
    let mut ir = decoded.ir().clone();
    named_mut(&mut ir, "B")
        .overrides
        .parameters
        .insert(fixture.width.clone(), length_override(9.0));
    let round_trip = written(&ir, decoded.source_fidelity());
    let (text, cached) = parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width);
    assert_eq!(text, "9 mm");
    assert!((cached - 0.9).abs() < 1e-9, "{cached}");
}

#[test]
fn an_edit_the_table_has_no_cell_for_is_charged_and_the_rest_is_written() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let b = named_mut(&mut read, "B");
    b.comment = Some("hand-made".into());
    b.overrides
        .parameters
        .insert(fixture.width.clone(), length_override(9.0));
    let id = b.id.to_string();
    let (round_trip, losses) = written_with_losses(&read, decoded.source_fidelity());
    assert!(
        losses
            .iter()
            .any(|loss| loss.code.to_string() == "export/edit.dropped"
                && loss.message.contains(&format!("{id}].comment"))),
        "{losses:#?}"
    );
    assert_eq!(
        parameter_cell(round_trip.ir(), &fixture.entry, "b", &fixture.width).0,
        "9 mm"
    );
}

#[test]
fn a_configuration_s_row_holds_what_it_inherits_and_its_parent_s_name() {
    let (decoded, fixture) = fixture(true);
    let mut read = saved(decoded.ir());
    let b = named(&read, "B").id.clone();
    let c = named_mut(&mut read, "C");
    c.parent = Some(b);
    c.overrides.parameters.remove(&fixture.width);
    let scope = c.scope.clone();
    c.overrides.definitions.insert(
        scope,
        DefinitionOverride {
            part_number: Some(PartNumber::ParentConfigurationName),
            ..DefinitionOverride::default()
        },
    );
    let round_trip = written(&read, decoded.source_fidelity());
    assert_eq!(
        parameter_cell(round_trip.ir(), &fixture.entry, "c", &fixture.width).0,
        "7 mm"
    );
    assert_eq!(
        property_cell(round_trip.ir(), &fixture.entry, "c", "Part Number").as_deref(),
        Some("B")
    );
}

#[test]
fn a_document_name_part_number_is_written_as_its_text() {
    let (decoded, _) = fixture(false);
    let mut read = saved(decoded.ir());
    let b = named_mut(&mut read, "B");
    let scope = b.scope.clone();
    let definition = DefinitionOverride {
        part_number: Some(PartNumber::DocumentName),
        title: Some("Bracket".to_owned()),
        ..DefinitionOverride::default()
    };
    b.overrides.definitions.insert(scope, definition);
    let round_trip = written(&read, decoded.source_fidelity());
    let b = named(round_trip.ir(), "B");
    assert_eq!(
        b.overrides.definitions[&b.scope].part_number,
        Some(PartNumber::Text("Bracket".to_owned()))
    );
}

/// The resolved value of `parameter` in the configuration `name` of `ir`
/// (cadir-v11.md §5.11), in millimetres: its override's value, else the
/// parameter's own.
fn resolved_millimetres(ir: &CadIr, name: &str, parameter: &ParameterId) -> f64 {
    match named(ir, name)
        .overrides
        .parameters
        .get(parameter)
        .and_then(|stated| stated.value.as_ref())
    {
        Some(ParameterValue::Number(value)) => value.get(),
        Some(other) => panic!("a length: {other:?}"),
        None => own(ir, parameter).1,
    }
}

/// The losses of `losses` that charge the parameter `parameter` of the
/// active configuration `configuration`, written at the Design stream's
/// expression and value.
pub(crate) fn pinned<'a>(
    losses: &'a [LossNote],
    configuration: &cadmpeg_ir::design::ids::ConfigurationId,
    parameter: &ParameterId,
) -> Vec<&'a LossNote> {
    losses
        .iter()
        .filter(|loss| {
            loss.code.to_string() == "export/value.unwritable"
                && loss.message.contains("active configuration")
                && loss.message.contains(configuration.as_str())
                && loss.message.contains(parameter.as_str())
        })
        .collect()
}

/// The roles of the other configurations when the Design stream takes the
/// active configuration's value: one that states nothing states the
/// previous value; one that inherits from the active configuration, or from
/// a configuration that states an expression, states nothing; one whose
/// override states only a value keeps the previous expression.
#[test]
fn every_other_configuration_keeps_its_value_when_the_base_takes_the_active_one() {
    use cadmpeg_ir::design::ids::ConfigurationId;
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    let (decoded, fixture) = fixture(true);
    let mut ir = decoded.ir().clone();
    let (_, millimetres) = own(&ir, &fixture.width);
    let previous = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == fixture.width)
        .map(|parameter| parameter.definition.clone())
        .expect("the parameter");
    let ParameterDefinition::Expression(previous) = previous else {
        panic!("an expression: {previous:?}");
    };
    let a = named(&ir, "A").id.clone();
    let b = named(&ir, "B").id.clone();
    named_mut(&mut ir, "A")
        .overrides
        .parameters
        .insert(fixture.width.clone(), length_override(9.0));
    named_mut(&mut ir, "C")
        .overrides
        .parameters
        .remove(&fixture.width);
    let mut cached = length_override(3.0);
    cached.expression = None;
    for (name, parent, stated) in [
        ("D", Some(&a), None),
        ("E", Some(&b), None),
        ("F", None, Some(cached)),
    ] {
        let mut added = named(&ir, "C").clone();
        added.id = ConfigurationId::mint(format!("test:configuration:role#{name}")).unwrap();
        added.name = cadmpeg_core::text::NonBlankString::new(name.to_owned());
        added.position = None;
        added.native_ref = None;
        added.parent = parent.cloned();
        added
            .overrides
            .parameters
            .extend(stated.map(|stated| (fixture.width.clone(), stated)));
        ir.design.configurations.push(added);
    }
    let rebased = crate::design_v11::configurations::rebase::rebased(&ir).expect("rebased");
    let out = &rebased.ir;
    assert!(rebased.losses.is_empty(), "{:#?}", rebased.losses);
    let mut owned = BTreeMap::from([(fixture.width.clone(), OwnParameter::default())]);
    rebased.apply(&mut owned);
    let cell = &owned[&fixture.width].cell;
    assert_eq!(cell.expression, "9 mm");
    let Some(CellValue::Length(length)) = cell.value else {
        panic!("a length: {cell:?}");
    };
    assert!((length.get() - 9.0).abs() < 1e-9, "{length:?}");
    let taken = length_override(9.0);
    let parameter = out
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == fixture.width)
        .expect("the parameter");
    assert_eq!(
        Some(&parameter.definition),
        taken
            .expression
            .map(ParameterDefinition::Expression)
            .as_ref()
    );
    assert_eq!(parameter.value, taken.value);
    let stated = |name: &str| named(out, name).overrides.parameters.get(&fixture.width);
    assert_eq!(stated("A"), None);
    assert_eq!(
        stated("B"),
        named(&ir, "B").overrides.parameters.get(&fixture.width)
    );
    let c = stated("C").expect("C states the previous value");
    assert_eq!(c.expression.as_ref(), Some(&previous));
    assert_eq!(
        c.value,
        Some(ParameterValue::Number(
            FiniteReal::new(millimetres).unwrap()
        ))
    );
    assert_eq!(stated("D"), None);
    assert_eq!(stated("E"), None);
    let f = stated("F").expect("F keeps its override");
    assert_eq!(f.expression.as_ref(), Some(&previous));
    assert_eq!(
        f.value,
        Some(ParameterValue::Number(FiniteReal::new(3.0).unwrap()))
    );
}

#[test]
fn an_authored_active_description_lost_on_v11_readback_is_charged() {
    let (decoded, fixture) = fixture_with_description(true, true);
    let mut ir = decoded.ir().clone();
    let row_a = named_mut(&mut ir, "A");
    let scope = row_a.scope.clone();
    row_a
        .overrides
        .definitions
        .entry(scope)
        .or_default()
        .description = Some("Blue".into());
    let (back, losses) = written_with_losses(&ir, decoded.source_fidelity());
    assert_eq!(
        property_cell(back.ir(), &fixture.entry, "a", "Description").as_deref(),
        Some("Blue")
    );
    assert!(
        losses.iter().any(|loss| {
            loss.message.contains("CADIR v11")
                && loss.message.contains(".description")
                && loss.message.contains("Blue")
        }),
        "{losses:#?}"
    );
}

#[test]
fn an_added_property_column_leaves_an_unstated_cell_sparse_without_loss() {
    let (decoded, fixture) = fixture(true);
    let mut ir = decoded.ir().clone();
    let row_b = named_mut(&mut ir, "B");
    row_b
        .overrides
        .definitions
        .entry(row_b.scope.clone())
        .or_default()
        .description = Some("Blue".into());
    let (back, losses) = written_with_losses(&ir, decoded.source_fidelity());
    let description = |row| property_cell(back.ir(), &fixture.entry, row, "Description");
    assert_eq!(description("a"), None);
    assert_eq!(description("b").as_deref(), Some("Blue"));
    let b = named(back.ir(), "B");
    assert_eq!(
        b.overrides.definitions[&b.scope].description.as_deref(),
        Some("Blue")
    );
    assert!(
        losses.iter().all(|loss| !loss
            .message
            .contains("whose configurations state no value of the property")),
        "{losses:#?}"
    );
}
