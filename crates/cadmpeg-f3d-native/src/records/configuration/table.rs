// SPDX-License-Identifier: Apache-2.0
//! Typed rows and cells of a configuration-table document, in authored row order.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::FiniteReal;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const ASSET_PREFIX: &str = "autodesk.configuration:assets.";
const COMPONENT_PREFIX: &str = "autodesk.configuration:components.";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdmittedTables {
    pub tables: Vec<ConfigurationTable>,
    pub unassigned: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigurationTable {
    pub id: String,
    pub position: usize,
    pub columns: Vec<ConfigurationColumn>,
    pub rows: Vec<ConfigurationRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigurationColumn {
    pub id: String,
    pub target: ColumnTarget,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigurationRow {
    pub id: String,
    pub name: String,
    pub cells: Vec<ConfigurationCell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigurationCell {
    pub column_id: String,
    pub value: ConfiguredValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfiguredValue {
    Property {
        key: String,
        text: String,
    },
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
    Feature {
        record_index: u32,
        computed: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ColumnTarget {
    Property(String),
    Parameter(u32),
    OwnedParameter(u32),
    Feature(u32),
}

/// A stored type name and the target that a column with this type configures.
type RecordTarget = (&'static str, fn(u32) -> ColumnTarget);

const RECORD_TARGETS: [RecordTarget; 3] = [
    ("UserParameterValue", ColumnTarget::Parameter),
    ("ParameterDoubleValue", ColumnTarget::OwnedParameter),
    ("DcFeature", ColumnTarget::Feature),
];

impl ColumnTarget {
    fn of_record(kind: &str, record: u32) -> Option<Self> {
        let (_, target) = RECORD_TARGETS.iter().find(|(name, _)| *name == kind)?;
        Some(target(record))
    }

    /// The type name and the id of the configured record.
    fn record(&self) -> Option<(&'static str, u32)> {
        let record = match self {
            Self::Property(_) => return None,
            Self::Parameter(record) | Self::OwnedParameter(record) | Self::Feature(record) => {
                *record
            }
        };
        let (kind, _) = RECORD_TARGETS
            .iter()
            .find(|(_, target)| target(record) == *self)?;
        Some((kind, record))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellData {
    Text(String),
    Computed(bool),
    Expression {
        expression: String,
        value: FiniteReal,
    },
}

pub struct RowGuids {
    pub asset: String,
    pub revision: String,
    pub configuration_revision: String,
}

fn add_unassigned(total: &mut usize, delta: usize) {
    *total = total.checked_add(delta).unwrap_or(*total);
}

impl AdmittedTables {
    pub fn admit(payload: &Map<String, Value>) -> Self {
        let mut admitted = Self::default();
        let versioned = payload.get("asset").is_some_and(is_versioned_document);
        for (name, value) in payload {
            let assigned = match name.as_str() {
                "asset" => versioned,
                "tables" if versioned => match value {
                    Value::Array(tables) => {
                        for (position, value) in tables.iter().enumerate() {
                            let mut unassigned: usize = 0;
                            match table(value, position, &mut unassigned) {
                                Some(table) => {
                                    admitted.tables.push(table);
                                    add_unassigned(&mut admitted.unassigned, unassigned);
                                }
                                None => {
                                    let rows = value.get("rows").and_then(Value::as_array);
                                    add_unassigned(&mut admitted.unassigned, 1);
                                    add_unassigned(
                                        &mut admitted.unassigned,
                                        rows.map_or(0, Vec::len),
                                    );
                                }
                            }
                        }
                        true
                    }
                    _ => false,
                },
                "cachedRevIds" => match value {
                    Value::Object(ids) => {
                        add_unassigned(&mut admitted.unassigned, ids.len());
                        true
                    }
                    _ => false,
                },
                "testRowData" => value
                    .as_array()
                    .is_some_and(|cells| cells.iter().all(Value::is_string)),
                _ => false,
            };
            add_unassigned(&mut admitted.unassigned, usize::from(!assigned));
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
        let target = typed_component(column, "columnData-1.1.0")
            .filter(|column| string(column, "id") == Some(column_id))
            .and_then(column_target);
        match target {
            Some(target) => {
                typed_columns.push(ConfigurationColumn {
                    id: column_id.clone(),
                    target: target.clone(),
                });
                targets.insert(column_id.as_str(), target);
            }
            None => add_unassigned(unassigned, 1),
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
    add_unassigned(
        unassigned,
        members
            .keys()
            .filter(|name| !matches!(name.as_str(), "asset" | "rows" | "tableView"))
            .count(),
    );
    Some(ConfigurationTable {
        id: id.to_owned(),
        position,
        columns: typed_columns,
        rows: ordered,
    })
}

pub fn rename_ids(
    payload: &mut Map<String, Value>,
    position: usize,
    table: (&str, &str),
    row: (&str, &str),
) -> bool {
    let Some(members) = table_mut(payload, position) else {
        return false;
    };
    let table_ok = members.get("asset").is_none_or(|asset| {
        can_rename_asset(
            asset,
            "pim:configuration:tableId",
            "tableDefinition",
            table.0,
        )
    });
    let rows_ok = members
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| value.get("asset"))
        .all(|asset| can_rename_asset(asset, "pim:configuration:rowId", "rowDefinition", row.0));
    if !table_ok || !rows_ok {
        return false;
    }
    let mut changed = false;
    if let Some(asset) = members.get_mut("asset") {
        changed |= rename_asset(asset, "pim:configuration:tableId", "tableDefinition", table);
    }
    for value in members
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(asset) = value.get_mut("asset") {
            changed |= rename_asset(asset, "pim:configuration:rowId", "rowDefinition", row);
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
            changed = true;
        }
    }
    changed
}

pub fn set_row_name(
    payload: &mut Map<String, Value>,
    position: usize,
    row: &str,
    name: &str,
) -> bool {
    let mut changed = false;
    for attributes in rows_mut(payload, position)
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
        changed = true;
    }
    changed
}

pub fn rewrite_expressions<E>(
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

pub fn set_cell(
    payload: &mut Map<String, Value>,
    position: usize,
    row: &str,
    column: &str,
    data: Option<&CellData>,
) -> bool {
    let cells = row_mut(payload, position, row)
        .and_then(|asset| component_mut(asset, "rowData"))
        .and_then(|data| data.get_mut("rowCells"))
        .and_then(|cells| cells.get_mut("value"))
        .and_then(Value::as_object_mut);
    let Some(cells) = cells else {
        return false;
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
            true
        }
        None => cells.remove(column).is_some(),
    }
}

pub fn push_row(payload: &mut Map<String, Value>, position: usize, row: Value) -> bool {
    let Some(rows) = rows_mut(payload, position) else {
        return false;
    };
    rows.push(row);
    true
}

pub fn remove_row(payload: &mut Map<String, Value>, position: usize, row: &str) -> bool {
    let Some(rows) = rows_mut(payload, position) else {
        return false;
    };
    let before = rows.len();
    rows.retain(|value| row_id(value) != Some(row));
    rows.len() != before
}

pub fn set_row_order(payload: &mut Map<String, Value>, position: usize, order: &[&str]) -> bool {
    let Some(stated) = table_mut(payload, position)
        .and_then(|members| members.get_mut("tableView"))
        .and_then(|view| view.get_mut("asset"))
        .and_then(|asset| component_mut(asset, "viewData"))
        .and_then(|view| view.get_mut("rowOrder"))
        .and_then(|order| order.get_mut("value"))
    else {
        return false;
    };
    *stated = Value::from(order);
    true
}

/// A row of id `id` and name `name` with no cells and `default` false, in
/// the form [`AdmittedTables::admit`] reads (f3d.md §1.2).
pub fn new_row(id: &str, name: &str, guids: RowGuids) -> Value {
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

pub fn push_column(
    payload: &mut Map<String, Value>,
    position: usize,
    id: &str,
    title: &str,
    target: &ColumnTarget,
) -> bool {
    let Some((kind, record)) = target.record() else {
        return false;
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

pub fn bind_column_target(
    payload: &mut Map<String, Value>,
    position: usize,
    column: &str,
    target: &ColumnTarget,
) -> bool {
    let Some((kind, record)) = target.record() else {
        return false;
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
        typed_value("String", Value::from(record.to_string())),
    );
    object.insert("type".to_owned(), typed_value("String", Value::from(kind)));
    true
}

pub fn push_property_column(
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

pub fn property_component(payload: &Map<String, Value>, position: usize) -> Option<String> {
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
pub struct TestRowWrite {
    pub added: bool,
    pub rewritten: bool,
}

#[derive(Clone)]
pub struct TestRowTarget {
    pub members: Option<Map<String, Value>>,
    pub required: bool,
}

pub fn write_test_rows(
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

pub fn test_row_differences<'a>(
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

pub struct TableNames<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
}

/// A table document with one table, `names`, that has no column and no row,
/// in the form [`AdmittedTables::admit`] reads (f3d.md §1.2). `guid` gives
/// the id and the revision id of each asset from a domain name.
pub fn new_document(names: &TableNames<'_>, guid: impl Fn(&str) -> String) -> Map<String, Value> {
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

fn rows_mut(payload: &mut Map<String, Value>, position: usize) -> Option<&mut Vec<Value>> {
    table_mut(payload, position)?
        .get_mut("rows")?
        .as_array_mut()
}

fn row_mut<'a>(
    payload: &'a mut Map<String, Value>,
    position: usize,
    row: &str,
) -> Option<&'a mut Value> {
    rows_mut(payload, position)?
        .iter_mut()
        .find(|value| row_id(value) == Some(row))?
        .get_mut("asset")
}

fn row_id(value: &Value) -> Option<&str> {
    value
        .get("asset")?
        .get("attributes")?
        .get("pim:configuration:rowId")?
        .as_str()
}

fn table_mut(payload: &mut Map<String, Value>, position: usize) -> Option<&mut Map<String, Value>> {
    payload
        .get_mut("tables")?
        .as_array_mut()?
        .get_mut(position)?
        .as_object_mut()
}

fn can_rename_asset(asset: &Value, attribute: &str, definition: &str, old: &str) -> bool {
    let states_old = asset
        .get("attributes")
        .and_then(|attributes| attributes.get(attribute))
        .and_then(Value::as_str)
        == Some(old);
    if !states_old {
        return true;
    }
    asset
        .get("components")
        .and_then(Value::as_array)
        .is_none_or(|components| {
            components
                .iter()
                .filter(|component| {
                    component.get("name").and_then(Value::as_str) == Some(definition)
                })
                .count()
                <= 1
        })
}

fn rename_asset(asset: &mut Value, attribute: &str, definition: &str, id: (&str, &str)) -> bool {
    if !can_rename_asset(asset, attribute, definition, id.0) {
        return false;
    }
    let Some(stated) = asset
        .get_mut("attributes")
        .and_then(|attributes| attributes.get_mut(attribute))
        .filter(|stated| stated.as_str() == Some(id.0))
    else {
        return false;
    };
    *stated = Value::from(id.1);
    if let Some(stated) = component_mut(asset, definition)
        .and_then(|definition| definition.get_mut("id"))
        .and_then(|typed| typed.get_mut("value"))
        .filter(|stated| stated.as_str() == Some(id.0))
    {
        *stated = Value::from(id.1);
    }
    true
}

fn component_mut<'a>(asset: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    let mut matches = asset
        .get_mut("components")?
        .as_array_mut()?
        .iter_mut()
        .filter(|component| component.get("name").and_then(Value::as_str) == Some(name));
    let found = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    found.get_mut("properties")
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
    ColumnTarget::of_record(string(object, "type")?, record.parse().ok()?)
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
    add_unassigned(unassigned, usize::from(boolean(data, "default")?));
    let cells = typed(
        data.get("rowCells")?,
        "map<autodesk.configuration:components.rowCell-1.0.0>",
    )?
    .as_object()?;
    let mut typed_cells = Vec::new();
    for (column_id, cell) in cells {
        if !columns.contains_key(column_id) {
            return None;
        }
        let value = targets.get(column_id.as_str()).and_then(|target| {
            let cell = typed_component(cell, "rowCell-1.0.0")
                .filter(|cell| string(cell, "columnId") == Some(column_id))?;
            cell_value(target, cell.get("data")?)
        });
        match value {
            Some(value) => typed_cells.push(ConfigurationCell {
                column_id: column_id.clone(),
                value,
            }),
            None => add_unassigned(unassigned, 1),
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

fn expression(data: &Value) -> Option<(String, FiniteReal)> {
    let value = typed_component(data, "variant.expression-1.0.0")?;
    let evaluated = typed_component(value.get("value")?, "variant.float64-1.0.0")?;
    let evaluated = FiniteReal::new(typed(evaluated.get("value")?, "Float64")?.as_f64()?)?;
    Some((string(value, "expression")?.to_owned(), evaluated))
}

#[cfg(test)]
mod tests;
