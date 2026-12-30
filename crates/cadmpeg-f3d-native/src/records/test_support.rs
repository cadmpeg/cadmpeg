// SPDX-License-Identifier: Apache-2.0
//! Pure record and configuration JSON builders shared by `records/` unit tests.

pub(crate) mod direction_frame;

use cadmpeg_core::json;
use serde_json::{Map, Value};

fn typed(kind: &str, value: &Value) -> Value {
    json!({"type": kind, "value": value})
}

fn component_value(component: &str, members: &Value) -> Value {
    typed(
        &format!("autodesk.configuration:components.{component}"),
        members,
    )
}

fn asset(kind: &str, attributes: &Value, components: &Value) -> Value {
    json!({
        "id": "", "revisionId": "",
        "type": format!("autodesk.configuration:assets.{kind}"),
        "attributes": attributes, "components": components
    })
}

fn component(name: &str, kind: &str, properties: &Value) -> Value {
    json!({
        "name": name,
        "type": format!("autodesk.configuration:components.{kind}"),
        "properties": properties
    })
}

pub(crate) fn property_target(key: &str) -> Value {
    component_value(
        "configuredProperty-1.0.0",
        &json!({
            "id": typed("String", &json!("00000000-0000-0000-0000-000000000000")),
            "propertyKey": typed("String", &json!(key)),
            "propertySet": typed("String", &json!("")),
            "type": typed("String", &json!("Property"))
        }),
    )
}

pub(crate) fn object_target(record: &str, kind: &str) -> Value {
    component_value(
        "configuredObject-1.0.0",
        &json!({"id": typed("String", &json!(record)), "type": typed("String", &json!(kind))}),
    )
}

pub(crate) fn expression_cell(expression: &str, value: f64) -> Value {
    component_value(
        "variant.expression-1.0.0",
        &json!({
            "expression": typed("String", &json!(expression)),
            "value": component_value("variant.float64-1.0.0", &json!({"value": typed("Float64", &json!(value))}))
        }),
    )
}

pub(crate) fn bool_cell(value: bool) -> Value {
    component_value(
        "variant.bool-1.0.0",
        &json!({"value": typed("Bool", &json!(value))}),
    )
}

pub(crate) fn string_cell(text: &str) -> Value {
    component_value(
        "variant.string-1.0.0",
        &json!({"value": typed("String", &json!(text))}),
    )
}

pub(crate) type Row<'a> = (&'a str, &'a str, Vec<(&'a str, Value)>);

pub(crate) fn table_document(
    table_id: &str,
    columns: &[(&str, Value)],
    rows: &[Row<'_>],
    row_order: &[&str],
) -> Value {
    let column_data = columns
        .iter()
        .map(|(id, object)| {
            (
                (*id).to_owned(),
                component_value(
                    "columnData-1.1.0",
                    &json!({
                        "id": typed("String", &json!(id)),
                        "isCustom": typed("Bool", &json!(false)),
                        "object": object,
                        "title": typed("String", &json!(id))
                    }),
                ),
            )
        })
        .collect::<Map<_, _>>();
    let rows = rows
        .iter()
        .map(|(id, name, cells)| {
            let cells = cells
                .iter()
                .map(|(column, data)| {
                    (
                        (*column).to_owned(),
                        component_value(
                            "rowCell-1.0.0",
                            &json!({"columnId": typed("String", &json!(column)), "data": data}),
                        ),
                    )
                })
                .collect::<Map<_, _>>();
            json!({"asset": asset(
                "row-1.0.0",
                &json!({"pim:configuration:rowId": id, "pim:configuration:rowName": name}),
                &json!([
                    component("rowData", "rowData-1.0.0", &json!({
                        "configRevisionId": typed("String", &json!(format!("revision-{id}"))),
                        "default": typed("Bool", &json!(false)),
                        "rowCells": typed("map<autodesk.configuration:components.rowCell-1.0.0>", &Value::Object(cells))
                    })),
                    component("rowDefinition", "rowDefinition-1.0.0", &json!({"id": typed("String", &json!(id))}))
                ]),
            )})
        })
        .collect::<Vec<_>>();
    let column_order = columns.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    json!({
        "asset": asset("configuration-1.0.0", &json!({}), &json!([
            component("tableVersion", "tableData-1.0.0", &json!({"tableVersion": typed("Int32", &json!(1))}))
        ])),
        "tables": [{
            "asset": asset(
                "configurationTable-1.1.0",
                &json!({"pim:configuration:tableId": table_id}),
                &json!([component("tableDefinition", "tableDefinition-1.1.0", &json!({
                    "columnData": typed("map<autodesk.configuration:components.columnData-1.1.0>", &Value::Object(column_data)),
                    "id": typed("String", &json!(table_id)),
                    "tableName": typed("String", &json!("Configurations")),
                    "tableType": typed("String", &json!("Configurations"))
                }))]),
            ),
            "rows": rows,
            "tableView": {"asset": asset("tableView-1.0.0", &json!({}), &json!([
                component("viewData", "tableViewData-1.0.0", &json!({
                    "columnOrder": typed("String", &json!(column_order)),
                    "rowOrder": typed("String", &json!(row_order))
                }))
            ]))}
        }],
        "cachedRevIds": {},
        "testRowData": []
    })
}

pub(crate) fn read_emboss_construction(
    scope: &mut crate::records::feature::scope::DesignParameterScope,
    control_words: [u32; 2],
) {
    let construction = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "control_words": control_words,
        "native_pair": [17, 23],
        "depth_owner": {"value": 60, "offset": 29},
        "auxiliary_group": {"value": 72, "offset": 40},
        "horizontal_owner": {"value": 63, "offset": 51},
        "rotation_owner": {"value": 69, "offset": 82},
        "face_group": {"value": 48, "offset": 93},
        "vertical_owner": {"value": 66, "offset": 104},
        "profile_group": {"value": 41, "offset": 119}
    }))
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 430;
            draft.paired_byte_offset = 430;
            draft.reference_count_offset = 235;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                41, 44, 48, 51, 60, 63, 66, 69, 72,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
            draft.payload =
                crate::records::feature::scope::DesignScopePayload::Emboss(Some(construction));
        })
        .unwrap();
}
