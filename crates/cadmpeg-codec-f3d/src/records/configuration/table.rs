// SPDX-License-Identifier: Apache-2.0
//! Typed rows and cells of a configuration-table document, in authored row order.

use cadmpeg_ir::scalar::FiniteReal;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const ASSET_PREFIX: &str = "autodesk.configuration:assets.";
const COMPONENT_PREFIX: &str = "autodesk.configuration:components.";

/// Tables of one document and the count of members that no table typing assigns.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AdmittedTables {
    pub(crate) tables: Vec<ConfigurationTable>,
    pub(crate) unassigned: usize,
}

/// One table with its typed columns and its rows in `rowOrder` order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigurationTable {
    pub(crate) id: String,
    /// The position of the table in the document's `tables` array.
    pub(crate) position: usize,
    /// The columns whose target the table types, in `columnData` order.
    pub(crate) columns: Vec<ConfigurationColumn>,
    pub(crate) rows: Vec<ConfigurationRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigurationColumn {
    pub(crate) id: String,
    pub(crate) target: ColumnTarget,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigurationRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) cells: Vec<ConfigurationCell>,
}

/// A cell whose value matches the target of its column.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigurationCell {
    pub(crate) column_id: String,
    pub(crate) value: ConfiguredValue,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ConfiguredValue {
    /// Value of a document property with an empty property set.
    Property { key: String, text: String },
    /// Source expression of a document parameter record, and its evaluated
    /// value in database units.
    Parameter {
        record_index: u32,
        expression: String,
        value: FiniteReal,
    },
    /// Source expression of the parameter of a parameter owner record, and
    /// its evaluated value in database units.
    OwnedParameter {
        owner_record_index: u32,
        expression: String,
        value: FiniteReal,
    },
    /// Whether the feature of a parameter scope record is computed.
    Feature { record_index: u32, computed: bool },
}

/// The object a column configures: a document property by key, or the
/// Design record of a parameter, a parameter owner, or a parameter scope by
/// indexed-record index.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ColumnTarget {
    Property(String),
    Parameter(u32),
    OwnedParameter(u32),
    Feature(u32),
}

/// The data of a cell: a property value, whether a feature is computed, or
/// a parameter expression and its evaluated value in database units.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CellData {
    Text(String),
    Computed(bool),
    Expression {
        expression: String,
        value: FiniteReal,
    },
}

/// The GUIDs of a written row asset: the asset id and revision id, and the
/// `configRevisionId` of its row data.
pub(crate) struct RowGuids {
    pub(crate) asset: String,
    pub(crate) revision: String,
    pub(crate) configuration_revision: String,
}

impl AdmittedTables {
    /// Type every table of a table document. A member, table, column, row
    /// flag, or cell outside the typed form is counted, not refused.
    pub(crate) fn admit(payload: &Map<String, Value>) -> Self {
        let mut admitted = Self::default();
        let versioned = payload.get("asset").is_some_and(is_versioned_document);
        for (name, value) in payload {
            let assigned = match name.as_str() {
                "asset" => versioned,
                "tables" if versioned => match value {
                    Value::Array(tables) => {
                        for (position, value) in tables.iter().enumerate() {
                            let mut unassigned = 0;
                            match table(value, position, &mut unassigned) {
                                Some(table) => {
                                    admitted.tables.push(table);
                                    admitted.unassigned += unassigned;
                                }
                                None => admitted.unassigned += 1,
                            }
                        }
                        true
                    }
                    _ => false,
                },
                "cachedRevIds" => match value {
                    Value::Object(ids) => {
                        admitted.unassigned += ids.len();
                        true
                    }
                    _ => false,
                },
                "testRowData" => value
                    .as_array()
                    .is_some_and(|cells| cells.iter().all(Value::is_string)),
                _ => false,
            };
            admitted.unassigned += usize::from(!assigned);
        }
        admitted
    }
}

fn typed<'a>(value: &'a Value, kind: &str) -> Option<&'a Value> {
    let value = value.as_object()?;
    (value.get("type")?.as_str()? == kind).then_some(value.get("value")?)
}

fn typed_component<'a>(value: &'a Value, component: &str) -> Option<&'a Map<String, Value>> {
    let kind = value.as_object()?.get("type")?.as_str()?;
    if kind.strip_prefix(COMPONENT_PREFIX)? != component {
        return None;
    }
    typed(value, kind)?.as_object()
}

fn string<'a>(members: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    typed(members.get(name)?, "String")?.as_str()
}

fn boolean(members: &Map<String, Value>, name: &str) -> Option<bool> {
    typed(members.get(name)?, "Bool")?.as_bool()
}

fn asset<'a>(value: &'a Value, kind: &str) -> Option<&'a Map<String, Value>> {
    let asset = value.as_object()?;
    (asset.get("type")?.as_str()?.strip_prefix(ASSET_PREFIX)? == kind).then_some(asset)
}

fn attribute<'a>(asset: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    asset.get("attributes")?.as_object()?.get(name)?.as_str()
}

/// Properties of the one component with `name` and type `component`.
fn component<'a>(
    asset: &'a Map<String, Value>,
    name: &str,
    component: &str,
) -> Option<&'a Map<String, Value>> {
    let mut matches = asset
        .get("components")?
        .as_array()?
        .iter()
        .filter_map(Value::as_object)
        .filter(|candidate| candidate.get("name").and_then(Value::as_str) == Some(name));
    let found = matches.next()?;
    if matches.next().is_some()
        || found
            .get("type")?
            .as_str()?
            .strip_prefix(COMPONENT_PREFIX)?
            != component
    {
        return None;
    }
    found.get("properties")?.as_object()
}

fn is_versioned_document(value: &Value) -> bool {
    asset(value, "configuration-1.0.0")
        .and_then(|asset| component(asset, "tableVersion", "tableData-1.0.0"))
        .and_then(|version| typed(version.get("tableVersion")?, "Int32")?.as_u64())
        == Some(1)
}

fn table(value: &Value, position: usize, unassigned: &mut usize) -> Option<ConfigurationTable> {
    let members = value.as_object()?;
    let table_asset = asset(members.get("asset")?, "configurationTable-1.1.0")?;
    let id = attribute(table_asset, "pim:configuration:tableId")?;
    let definition = component(table_asset, "tableDefinition", "tableDefinition-1.1.0")?;
    if string(definition, "id")? != id {
        return None;
    }
    let columns = typed(
        definition.get("columnData")?,
        "map<autodesk.configuration:components.columnData-1.1.0>",
    )?
    .as_object()?;
    let mut targets = HashMap::new();
    let mut typed_columns = Vec::new();
    for (column_id, column) in columns {
        let column = typed_component(column, "columnData-1.1.0")?;
        if string(column, "id")? != column_id {
            return None;
        }
        match column_target(column) {
            Some(target) => {
                typed_columns.push(ConfigurationColumn {
                    id: column_id.clone(),
                    target: target.clone(),
                });
                targets.insert(column_id.as_str(), target);
            }
            None => *unassigned += 1,
        }
    }
    let view = asset(
        members.get("tableView")?.as_object()?.get("asset")?,
        "tableView-1.0.0",
    )?;
    let view = component(view, "viewData", "tableViewData-1.0.0")?;
    let order = typed(view.get("rowOrder")?, "String")?.as_array()?;
    let mut rows = HashMap::new();
    for value in members.get("rows")?.as_array()? {
        let row = row(value, columns, &targets, unassigned)?;
        let id = row.id.clone();
        if rows.insert(id, row).is_some() {
            return None;
        }
    }
    if order.len() != rows.len() {
        return None;
    }
    let mut ordered = Vec::new();
    for id in order {
        ordered.push(rows.remove(id.as_str()?)?);
    }
    *unassigned += members
        .keys()
        .filter(|name| !matches!(name.as_str(), "asset" | "rows" | "tableView"))
        .count();
    Some(ConfigurationTable {
        id: id.to_owned(),
        position,
        columns: typed_columns,
        rows: ordered,
    })
}

/// Rewrite the id of the table at `position` of the `tables` array from
/// `table.0` to `table.1`, and the id of its row `row.0` to `row.1`, at
/// every position [`AdmittedTables::admit`] reads them: the table's
/// attribute and definition, and the row's attribute, definition, and
/// `rowOrder` entry.
pub(crate) fn rename_ids(
    payload: &mut Map<String, Value>,
    position: usize,
    table: (&str, &str),
    row: (&str, &str),
) {
    let Some(members) = table_mut(payload, position) else {
        return;
    };
    if let Some(asset) = members.get_mut("asset") {
        rename_asset(asset, "pim:configuration:tableId", "tableDefinition", table);
    }
    for value in members
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(asset) = value.get_mut("asset") {
            rename_asset(asset, "pim:configuration:rowId", "rowDefinition", row);
        }
    }
    let order = members
        .get_mut("tableView")
        .and_then(|view| view.get_mut("asset"))
        .and_then(|asset| component_mut(asset, "viewData"))
        .and_then(|view| view.get_mut("rowOrder"))
        .and_then(|order| order.get_mut("value"))
        .and_then(Value::as_array_mut);
    for id in order.into_iter().flatten() {
        if id.as_str() == Some(row.0) {
            *id = Value::from(row.1);
        }
    }
}

/// Rewrite the name of the row `row` of the table at `position` of the
/// `tables` array to `name`, at the position [`AdmittedTables::admit`] reads
/// it: the row's attribute.
pub(crate) fn set_row_name(
    payload: &mut Map<String, Value>,
    position: usize,
    row: &str,
    name: &str,
) {
    let rows = table_mut(payload, position)
        .and_then(|members| members.get_mut("rows"))
        .and_then(Value::as_array_mut);
    for attributes in rows
        .into_iter()
        .flatten()
        .filter_map(|value| {
            value
                .get_mut("asset")?
                .get_mut("attributes")?
                .as_object_mut()
        })
        .filter(|attributes| {
            attributes
                .get("pim:configuration:rowId")
                .and_then(Value::as_str)
                == Some(row)
        })
    {
        attributes.insert("pim:configuration:rowName".to_owned(), Value::from(name));
    }
}

/// Edit only the expression strings, including those of the test entries.
/// Test entries identify their column without a table position.
pub(crate) fn rewrite_expressions<E>(
    payload: &mut Map<String, Value>,
    mut rewrite: impl FnMut(Option<usize>, Option<&str>, &str) -> Result<Option<String>, E>,
) -> Result<bool, E> {
    let mut changed = false;
    let tables = payload.get_mut("tables").and_then(Value::as_array_mut);
    for (position, table) in tables.into_iter().flatten().enumerate() {
        let rows = table.get_mut("rows").and_then(Value::as_array_mut);
        for row in rows.into_iter().flatten() {
            let cells = row
                .get_mut("asset")
                .and_then(|asset| component_mut(asset, "rowData"))
                .and_then(|data| data.get_mut("rowCells"))
                .and_then(|cells| cells.get_mut("value"))
                .and_then(Value::as_object_mut);
            for (column, cell) in cells.into_iter().flatten() {
                let Some(data) = cell.pointer_mut("/value/data") else {
                    continue;
                };
                if typed_component(data, "variant.expression-1.0.0").is_none() {
                    continue;
                }
                if let Some(Value::String(text)) = data.pointer_mut("/value/expression/value") {
                    if let Some(placed) = rewrite(Some(position), Some(column), text)? {
                        *text = placed;
                        changed = true;
                    }
                }
            }
        }
    }
    let tests = payload.get_mut("testRowData").and_then(Value::as_array_mut);
    for cell in tests.into_iter().flatten() {
        let Some(mut entry) = test_row_members(cell) else {
            continue;
        };
        let Some(text) = entry.get("Expression").and_then(Value::as_str) else {
            continue;
        };
        if let Some(placed) = rewrite(None, test_row_column(&entry), text)? {
            entry.insert("Expression".into(), Value::from(placed));
            *cell = Value::from(Value::Object(entry).to_string());
            changed = true;
        }
    }
    Ok(changed)
}

/// Write `data` into the cell of column `column` of the row `row` of the
/// table at `position` of the `tables` array, or remove the cell when `data`
/// is `None`.
pub(crate) fn set_cell(
    payload: &mut Map<String, Value>,
    position: usize,
    row: &str,
    column: &str,
    data: Option<&CellData>,
) {
    let cells = row_mut(payload, position, row)
        .and_then(|asset| component_mut(asset, "rowData"))
        .and_then(|data| data.get_mut("rowCells"))
        .and_then(|cells| cells.get_mut("value"))
        .and_then(Value::as_object_mut);
    let Some(cells) = cells else {
        return;
    };
    match data {
        Some(data) => {
            let cell = typed_value(
                &format!("{COMPONENT_PREFIX}rowCell-1.0.0"),
                cadmpeg_core::json!({
                    "columnId": typed_value("String", Value::from(column)),
                    "data": cell_data(data),
                }),
            );
            cells.insert(column.to_owned(), cell);
        }
        None => {
            cells.remove(column);
        }
    }
}

/// Append `row`, a row of [`new_row`], to the `rows` array of the table at
/// `position` of the `tables` array.
pub(crate) fn push_row(payload: &mut Map<String, Value>, position: usize, row: Value) {
    if let Some(rows) = table_mut(payload, position)
        .and_then(|members| members.get_mut("rows"))
        .and_then(Value::as_array_mut)
    {
        rows.push(row);
    }
}

/// Remove the row `row` from the `rows` array of the table at `position` of
/// the `tables` array.
pub(crate) fn remove_row(payload: &mut Map<String, Value>, position: usize, row: &str) {
    if let Some(rows) = table_mut(payload, position)
        .and_then(|members| members.get_mut("rows"))
        .and_then(Value::as_array_mut)
    {
        rows.retain(|value| row_id(value) != Some(row));
    }
}

/// Write `order` as the `rowOrder` of the table at `position` of the
/// `tables` array.
pub(crate) fn set_row_order(payload: &mut Map<String, Value>, position: usize, order: &[&str]) {
    if let Some(stated) = table_mut(payload, position)
        .and_then(|members| members.get_mut("tableView"))
        .and_then(|view| view.get_mut("asset"))
        .and_then(|asset| component_mut(asset, "viewData"))
        .and_then(|view| view.get_mut("rowOrder"))
        .and_then(|order| order.get_mut("value"))
    {
        *stated = Value::from(order);
    }
}

/// A row of id `id` and name `name` with no cells and `default` false, in
/// the form [`AdmittedTables::admit`] reads (f3d.md §1.2).
pub(crate) fn new_row(id: &str, name: &str, guids: RowGuids) -> Value {
    use cadmpeg_core::json;

    let component = |name: &str, kind: &str, properties: Value| json!({"name": name, "type": format!("{COMPONENT_PREFIX}{kind}"), "properties": properties});
    json!({"asset": {
        "id": guids.asset,
        "revisionId": guids.revision,
        "type": format!("{ASSET_PREFIX}row-1.0.0"),
        "attributes": {"pim:configuration:rowId": id, "pim:configuration:rowName": name},
        "components": [
            component("rowData", "rowData-1.0.0", json!({
                "configRevisionId": typed_value("String", Value::from(guids.configuration_revision)),
                "default": typed_value("Bool", Value::from(false)),
                "rowCells": typed_value(&format!("map<{COMPONENT_PREFIX}rowCell-1.0.0>"), json!({})),
            })),
            component("rowDefinition", "rowDefinition-1.0.0", json!({
                "id": typed_value("String", Value::from(id)),
            })),
        ],
    }})
}

/// Add the column `id` with the display title `title` that names the Design
/// record of `target` to the table at `position` of the `tables` array: its
/// `columnData` entry and its `columnOrder` entry. A document-property
/// target is added by [`push_property_column`]. Returns whether the column
/// was added.
pub(crate) fn push_column(
    payload: &mut Map<String, Value>,
    position: usize,
    id: &str,
    title: &str,
    target: &ColumnTarget,
) -> bool {
    let (kind, record) = match target {
        ColumnTarget::Parameter(record) => ("UserParameterValue", record),
        ColumnTarget::OwnedParameter(record) => ("ParameterDoubleValue", record),
        ColumnTarget::Feature(record) => ("DcFeature", record),
        ColumnTarget::Property(_) => return false,
    };
    let object = typed_value(
        &format!("{COMPONENT_PREFIX}configuredObject-1.0.0"),
        cadmpeg_core::json!({
            "id": typed_value("String", Value::from(record.to_string())),
            "type": typed_value("String", Value::from(kind)),
        }),
    );
    insert_column(payload, position, id, title, &object)
}

/// Set the indexed object that a typed column configures.
pub(crate) fn bind_column_target(
    payload: &mut Map<String, Value>,
    position: usize,
    column: &str,
    target: &ColumnTarget,
) -> bool {
    let (kind, target) = match target {
        ColumnTarget::Parameter(record) => ("UserParameterValue", record),
        ColumnTarget::OwnedParameter(record) => ("ParameterDoubleValue", record),
        ColumnTarget::Feature(record) => ("DcFeature", record),
        ColumnTarget::Property(_) => return false,
    };
    let Some(object) = table_mut(payload, position)
        .and_then(|table| table.get_mut("asset"))
        .and_then(|asset| component_mut(asset, "tableDefinition"))
        .and_then(|definition| definition.get_mut("columnData"))
        .and_then(|columns| columns.get_mut("value"))
        .and_then(|columns| columns.get_mut(column))
        .and_then(|column| column.get_mut("value"))
        .and_then(|column| column.get_mut("object"))
        .and_then(|object| object.get_mut("value"))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    object.insert(
        "id".to_owned(),
        typed_value("String", Value::from(target.to_string())),
    );
    object.insert("type".to_owned(), typed_value("String", Value::from(kind)));
    true
}

/// Add the column `id` that names the document property `key`, in the
/// empty property set, of the component `component`, under the title
/// `key`, to the table at `position` of the `tables` array. Returns whether
/// the column was added.
pub(crate) fn push_property_column(
    payload: &mut Map<String, Value>,
    position: usize,
    id: &str,
    key: &str,
    component: &str,
) -> bool {
    let object = typed_value(
        &format!("{COMPONENT_PREFIX}configuredProperty-1.0.0"),
        cadmpeg_core::json!({
            "id": typed_value("String", Value::from(component)),
            "propertyKey": typed_value("String", Value::from(key)),
            "propertySet": typed_value("String", Value::from("")),
            "type": typed_value("String", Value::from("Property")),
        }),
    );
    insert_column(payload, position, id, key, &object)
}

/// The `id` of the first property column of the table at `position` of the
/// `tables` array: the component whose properties the column names.
pub(crate) fn property_component(payload: &Map<String, Value>, position: usize) -> Option<String> {
    let table = payload.get("tables")?.as_array()?.get(position)?;
    let table = asset(table.get("asset")?, "configurationTable-1.1.0")?;
    let definition = component(table, "tableDefinition", "tableDefinition-1.1.0")?;
    typed(
        definition.get("columnData")?,
        "map<autodesk.configuration:components.columnData-1.1.0>",
    )?
    .as_object()?
    .values()
    .find_map(|column| {
        let column = typed_component(column, "columnData-1.1.0")?;
        let property = typed_component(column.get("object")?, "configuredProperty-1.0.0")?;
        string(property, "id").map(str::to_owned)
    })
}

#[derive(Default)]
pub(crate) struct TestRowWrite {
    pub(crate) added: bool,
    pub(crate) rewritten: bool,
}

#[derive(Clone)]
pub(crate) struct TestRowTarget {
    pub(crate) members: Option<Map<String, Value>>,
    pub(crate) required: bool,
}

/// Replace the known members of the targeted entries. Preserve opaque entries
/// and extra members.
pub(crate) fn write_test_rows(
    payload: &mut Map<String, Value>,
    target: &BTreeMap<String, TestRowTarget>,
) -> TestRowWrite {
    let mut result = TestRowWrite::default();
    if let Some(cells) = payload.get_mut("testRowData").and_then(Value::as_array_mut) {
        let mut present = BTreeSet::new();
        for cell in cells.iter_mut() {
            let Some(mut entry) = test_row_members(cell) else {
                continue;
            };
            let Some((column, expected)) =
                test_row_column(&entry).and_then(|column| target.get_key_value(column))
            else {
                continue;
            };
            present.insert(column.as_str());
            if let Some(expected) = &expected.members {
                if !test_row_agrees(&entry, expected) {
                    entry.extend(expected.clone());
                    *cell = Value::from(Value::Object(entry).to_string());
                    result.rewritten = true;
                }
            }
        }
        for (column, expected) in target {
            let missing = expected.required && !present.contains(column.as_str());
            if let Some(expected) = expected.members.as_ref().filter(|_| missing) {
                cells.push(Value::from(Value::Object(expected.clone()).to_string()));
                result.added = true;
            }
        }
    }
    result
}

/// Read the declared test-row members and identify each differing target.
pub(crate) fn test_row_differences<'a>(
    payload: &Map<String, Value>,
    target: &'a BTreeMap<String, TestRowTarget>,
) -> BTreeSet<&'a str> {
    let mut read = BTreeSet::new();
    let mut unwritten = BTreeSet::new();
    for entry in payload
        .get("testRowData")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(test_row_members)
    {
        if let Some((column, expected)) =
            test_row_column(&entry).and_then(|column| target.get_key_value(column))
        {
            read.insert(column.as_str());
            if !expected
                .members
                .as_ref()
                .is_some_and(|expected| test_row_agrees(&entry, expected))
            {
                unwritten.insert(column.as_str());
            }
        }
    }
    unwritten.extend(
        target
            .iter()
            .filter(|(column, expected)| {
                expected.required && expected.members.is_some() && !read.contains(column.as_str())
            })
            .map(|(column, _)| column.as_str()),
    );
    unwritten
}

fn test_row_members(cell: &Value) -> Option<Map<String, Value>> {
    serde_json::from_str(cell.as_str()?).ok()
}

fn test_row_column(entry: &Map<String, Value>) -> Option<&str> {
    entry.get("ColumnUniqueID")?.as_str()
}

fn test_row_agrees(entry: &Map<String, Value>, expected: &Map<String, Value>) -> bool {
    expected
        .iter()
        .all(|(key, value)| entry.get(key) == Some(value))
}

/// Add the column `id` with the title `title` and the configured `object`
/// to the table at `position` of the `tables` array: its `columnData` entry
/// and its `columnOrder` entry.
fn insert_column(
    payload: &mut Map<String, Value>,
    position: usize,
    id: &str,
    title: &str,
    object: &Value,
) -> bool {
    use cadmpeg_core::json;

    let Some(members) = table_mut(payload, position) else {
        return false;
    };
    let Some(columns) = members
        .get_mut("asset")
        .and_then(|asset| component_mut(asset, "tableDefinition"))
        .and_then(|definition| definition.get_mut("columnData"))
        .and_then(|columns| columns.get_mut("value"))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    columns.insert(
        id.to_owned(),
        typed_value(
            &format!("{COMPONENT_PREFIX}columnData-1.1.0"),
            json!({
                "id": typed_value("String", Value::from(id)),
                "isCustom": typed_value("Bool", Value::from(false)),
                "object": object,
                "title": typed_value("String", Value::from(title)),
            }),
        ),
    );
    if let Some(order) = members
        .get_mut("tableView")
        .and_then(|view| view.get_mut("asset"))
        .and_then(|asset| component_mut(asset, "viewData"))
        .and_then(|view| view.get_mut("columnOrder"))
        .and_then(|order| order.get_mut("value"))
        .and_then(Value::as_array_mut)
    {
        order.push(Value::from(id));
    }
    true
}

/// The names of a table that [`new_document`] writes.
pub(crate) struct TableNames<'a> {
    pub(crate) id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) kind: &'a str,
}

/// A table document with one table, `names`, that has no column and no row,
/// in the form [`AdmittedTables::admit`] reads (f3d.md §1.2). `guid` gives
/// the id and the revision id of each asset from a domain name.
pub(crate) fn new_document(
    names: &TableNames<'_>,
    guid: impl Fn(&str) -> String,
) -> Map<String, Value> {
    use cadmpeg_core::json;

    let asset = |domain: &str, kind: &str, attributes: Value, components: Value| {
        json!({
            "id": guid(&format!("{domain} asset")),
            "revisionId": guid(&format!("{domain} revision")),
            "type": format!("{ASSET_PREFIX}{kind}"),
            "attributes": attributes,
            "components": components,
        })
    };
    let component = |name: &str, kind: &str, properties: Value| json!({"name": name, "type": format!("{COMPONENT_PREFIX}{kind}"), "properties": properties});
    Map::from_iter([
        (
            "asset".to_owned(),
            asset(
                "configuration document",
                "configuration-1.0.0",
                json!({}),
                json!([component(
                    "tableVersion",
                    "tableData-1.0.0",
                    json!({"tableVersion": typed_value("Int32", Value::from(1))})
                ),]),
            ),
        ),
        (
            "tables".to_owned(),
            json!([{
                "asset": asset(
                    "configuration table",
                    "configurationTable-1.1.0",
                    json!({"pim:configuration:tableId": names.id}),
                    json!([component("tableDefinition", "tableDefinition-1.1.0", json!({
                        "columnData": typed_value(&format!("map<{COMPONENT_PREFIX}columnData-1.1.0>"), json!({})),
                        "id": typed_value("String", Value::from(names.id)),
                        "tableName": typed_value("String", Value::from(names.name)),
                        "tableType": typed_value("String", Value::from(names.kind)),
                    }))]),
                ),
                "rows": [],
                "tableView": {"asset": asset("configuration table view", "tableView-1.0.0", json!({}), json!([
                    component("viewData", "tableViewData-1.0.0", json!({
                        "columnOrder": typed_value("String", json!([])),
                        "rowOrder": typed_value("String", json!([])),
                    })),
                ]))},
            }]),
        ),
        ("cachedRevIds".to_owned(), json!({})),
        ("testRowData".to_owned(), json!([])),
    ])
}

fn typed_value(kind: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([
        ("type".to_owned(), Value::from(kind)),
        ("value".to_owned(), value),
    ]))
}

/// The `data` value of a cell, the form [`cell_value`] reads.
fn cell_data(data: &CellData) -> Value {
    use cadmpeg_core::json;

    let component =
        |kind: &str, members: Value| typed_value(&format!("{COMPONENT_PREFIX}{kind}"), members);
    match data {
        CellData::Text(text) => component(
            "variant.string-1.0.0",
            json!({"value": typed_value("String", Value::from(text.as_str()))}),
        ),
        CellData::Computed(computed) => component(
            "variant.bool-1.0.0",
            json!({"value": typed_value("Bool", Value::from(*computed))}),
        ),
        CellData::Expression { expression, value } => component(
            "variant.expression-1.0.0",
            json!({
                "expression": typed_value("String", Value::from(expression.as_str())),
                "value": component(
                    "variant.float64-1.0.0",
                    json!({"value": typed_value("Float64", Value::from(value.get()))}),
                ),
            }),
        ),
    }
}

/// The asset of the row `row` of the table at `position` of the `tables`
/// array.
fn row_mut<'a>(
    payload: &'a mut Map<String, Value>,
    position: usize,
    row: &str,
) -> Option<&'a mut Value> {
    table_mut(payload, position)?
        .get_mut("rows")?
        .as_array_mut()?
        .iter_mut()
        .find(|value| row_id(value) == Some(row))?
        .get_mut("asset")
}

/// The id attribute of a value of a `rows` array.
fn row_id(value: &Value) -> Option<&str> {
    value
        .get("asset")?
        .get("attributes")?
        .get("pim:configuration:rowId")?
        .as_str()
}

/// The members of the table at `position` of the `tables` array.
fn table_mut(payload: &mut Map<String, Value>, position: usize) -> Option<&mut Map<String, Value>> {
    payload
        .get_mut("tables")?
        .as_array_mut()?
        .get_mut(position)?
        .as_object_mut()
}

/// Rewrite the id `id.0` of `asset` to `id.1` in its attribute `attribute`
/// and in the `id` of its component `definition`.
fn rename_asset(asset: &mut Value, attribute: &str, definition: &str, id: (&str, &str)) {
    let Some(stated) = asset
        .get_mut("attributes")
        .and_then(|attributes| attributes.get_mut(attribute))
        .filter(|stated| stated.as_str() == Some(id.0))
    else {
        return;
    };
    *stated = Value::from(id.1);
    if let Some(stated) = component_mut(asset, definition)
        .and_then(|definition| definition.get_mut("id"))
        .and_then(|typed| typed.get_mut("value"))
        .filter(|stated| stated.as_str() == Some(id.0))
    {
        *stated = Value::from(id.1);
    }
}

/// The properties of the first component of `asset` named `name`.
fn component_mut<'a>(asset: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    asset
        .get_mut("components")?
        .as_array_mut()?
        .iter_mut()
        .find(|component| component.get("name").and_then(Value::as_str) == Some(name))?
        .get_mut("properties")
}

fn column_target(column: &Map<String, Value>) -> Option<ColumnTarget> {
    if boolean(column, "isCustom")? {
        return None;
    }
    let object = column.get("object")?;
    if let Some(property) = typed_component(object, "configuredProperty-1.0.0") {
        if string(property, "type")? != "Property" || !string(property, "propertySet")?.is_empty() {
            return None;
        }
        return Some(ColumnTarget::Property(
            string(property, "propertyKey")?.to_owned(),
        ));
    }
    let object = typed_component(object, "configuredObject-1.0.0")?;
    let record = string(object, "id")?;
    if record.is_empty() || !record.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let record = record.parse().ok()?;
    match string(object, "type")? {
        "UserParameterValue" => Some(ColumnTarget::Parameter(record)),
        "ParameterDoubleValue" => Some(ColumnTarget::OwnedParameter(record)),
        "DcFeature" => Some(ColumnTarget::Feature(record)),
        _ => None,
    }
}

fn row(
    value: &Value,
    columns: &Map<String, Value>,
    targets: &HashMap<&str, ColumnTarget>,
    unassigned: &mut usize,
) -> Option<ConfigurationRow> {
    let row_asset = asset(value.as_object()?.get("asset")?, "row-1.0.0")?;
    let id = attribute(row_asset, "pim:configuration:rowId")?;
    let name = attribute(row_asset, "pim:configuration:rowName")?;
    let data = component(row_asset, "rowData", "rowData-1.0.0")?;
    let definition = component(row_asset, "rowDefinition", "rowDefinition-1.0.0")?;
    if string(definition, "id")? != id {
        return None;
    }
    string(data, "configRevisionId")?;
    *unassigned += usize::from(boolean(data, "default")?);
    let cells = typed(
        data.get("rowCells")?,
        "map<autodesk.configuration:components.rowCell-1.0.0>",
    )?
    .as_object()?;
    let mut typed_cells = Vec::new();
    for (column_id, cell) in cells {
        let cell = typed_component(cell, "rowCell-1.0.0")?;
        if string(cell, "columnId")? != column_id || !columns.contains_key(column_id) {
            return None;
        }
        let value = targets
            .get(column_id.as_str())
            .and_then(|target| cell_value(target, cell.get("data")?));
        match value {
            Some(value) => typed_cells.push(ConfigurationCell {
                column_id: column_id.clone(),
                value,
            }),
            None => *unassigned += 1,
        }
    }
    Some(ConfigurationRow {
        id: id.to_owned(),
        name: name.to_owned(),
        cells: typed_cells,
    })
}

fn cell_value(target: &ColumnTarget, data: &Value) -> Option<ConfiguredValue> {
    match target {
        ColumnTarget::Property(key) => {
            let value = typed_component(data, "variant.string-1.0.0")?;
            Some(ConfiguredValue::Property {
                key: key.clone(),
                text: string(value, "value")?.to_owned(),
            })
        }
        ColumnTarget::Parameter(record) => {
            let (expression, value) = expression(data)?;
            Some(ConfiguredValue::Parameter {
                record_index: *record,
                expression,
                value,
            })
        }
        ColumnTarget::OwnedParameter(record) => {
            let (expression, value) = expression(data)?;
            Some(ConfiguredValue::OwnedParameter {
                owner_record_index: *record,
                expression,
                value,
            })
        }
        ColumnTarget::Feature(record) => {
            let value = typed_component(data, "variant.bool-1.0.0")?;
            Some(ConfiguredValue::Feature {
                record_index: *record,
                computed: boolean(value, "value")?,
            })
        }
    }
}

/// Source expression and evaluated value of an expression cell whose
/// evaluated value is a number.
fn expression(data: &Value) -> Option<(String, FiniteReal)> {
    let value = typed_component(data, "variant.expression-1.0.0")?;
    let evaluated = typed_component(value.get("value")?, "variant.float64-1.0.0")?;
    let evaluated = FiniteReal::new(typed(evaluated.get("value")?, "Float64")?.as_f64()?)?;
    Some((string(value, "expression")?.to_owned(), evaluated))
}

#[cfg(test)]
mod tests;
