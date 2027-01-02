// SPDX-License-Identifier: Apache-2.0
//! Synthetic configuration-table documents and Design configuration root records.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::{CadIr, SourceFidelity};
use serde_json::{Map, Value};

use crate::design::configurations::{
    CellValue, ColumnRecords, ConfigurationTargets, OwnFeature, OwnParameter, ParameterCell,
};
use crate::test_support::{indexed_header, lp_utf16};
use crate::F3dCodec;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::parameters::{DesignParameter, DesignParameterOwner};
use cadmpeg_test_support::bytes::push_lp;

pub(crate) fn unsourced(ir: &CadIr) -> CadIr {
    let mut ir = ir.clone();
    ir.source = None;
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "f3d",
        &[],
    )
    .unwrap();
    ir
}

pub(crate) fn written_on(
    ir: &CadIr,
    fidelity: Option<&SourceFidelity>,
    paths: &[&str],
) -> (ExportReport, Vec<u8>) {
    let mut bytes = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(ir, fidelity))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write");
    let path = report.write_path().to_string();
    assert!(
        paths.contains(&path.as_str()),
        "{path} ({:?}): {:#?}",
        report.synthesis_cause().map(ToString::to_string),
        report.losses
    );
    (report, bytes)
}

pub(crate) const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn typed(kind: &str, value: Value) -> Value {
    json!({"type": kind, "value": value})
}

fn component_value(component: &str, members: Value) -> Value {
    typed(
        &format!("autodesk.configuration:components.{component}"),
        members,
    )
}

fn asset(kind: &str, attributes: Value, components: Value) -> Value {
    json!({
        "id": "", "revisionId": "",
        "type": format!("autodesk.configuration:assets.{kind}"),
        "attributes": attributes, "components": components
    })
}

fn component(name: &str, kind: &str, properties: Value) -> Value {
    json!({
        "name": name,
        "type": format!("autodesk.configuration:components.{kind}"),
        "properties": properties
    })
}

pub(crate) fn property_target(key: &str) -> Value {
    component_value(
        "configuredProperty-1.0.0",
        json!({
            "id": typed("String", json!("00000000-0000-0000-0000-000000000000")),
            "propertyKey": typed("String", json!(key)),
            "propertySet": typed("String", json!("")),
            "type": typed("String", json!("Property"))
        }),
    )
}

pub(crate) fn object_target(record: &str, kind: &str) -> Value {
    component_value(
        "configuredObject-1.0.0",
        json!({"id": typed("String", json!(record)), "type": typed("String", json!(kind))}),
    )
}

pub(crate) fn expression_cell(expression: &str, value: f64) -> Value {
    component_value(
        "variant.expression-1.0.0",
        json!({
            "expression": typed("String", json!(expression)),
            "value": component_value("variant.float64-1.0.0", json!({"value": typed("Float64", json!(value))}))
        }),
    )
}

pub(crate) fn bool_cell(value: bool) -> Value {
    component_value(
        "variant.bool-1.0.0",
        json!({"value": typed("Bool", json!(value))}),
    )
}

pub(crate) fn string_cell(text: &str) -> Value {
    component_value(
        "variant.string-1.0.0",
        json!({"value": typed("String", json!(text))}),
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
                    json!({
                        "id": typed("String", json!(id)),
                        "isCustom": typed("Bool", json!(false)),
                        "object": object,
                        "title": typed("String", json!(id))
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
                            json!({"columnId": typed("String", json!(column)), "data": data}),
                        ),
                    )
                })
                .collect::<Map<_, _>>();
            json!({"asset": asset(
                "row-1.0.0",
                json!({"pim:configuration:rowId": id, "pim:configuration:rowName": name}),
                json!([
                    component("rowData", "rowData-1.0.0", json!({
                        "configRevisionId": typed("String", json!(format!("revision-{id}"))),
                        "default": typed("Bool", json!(false)),
                        "rowCells": typed("map<autodesk.configuration:components.rowCell-1.0.0>", Value::Object(cells))
                    })),
                    component("rowDefinition", "rowDefinition-1.0.0", json!({"id": typed("String", json!(id))}))
                ]),
            )})
        })
        .collect::<Vec<_>>();
    let column_order = columns.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    json!({
        "asset": asset("configuration-1.0.0", json!({}), json!([
            component("tableVersion", "tableData-1.0.0", json!({"tableVersion": typed("Int32", json!(1))}))
        ])),
        "tables": [{
            "asset": asset(
                "configurationTable-1.1.0",
                json!({"pim:configuration:tableId": table_id}),
                json!([component("tableDefinition", "tableDefinition-1.1.0", json!({
                    "columnData": typed("map<autodesk.configuration:components.columnData-1.1.0>", Value::Object(column_data)),
                    "id": typed("String", json!(table_id)),
                    "tableName": typed("String", json!("Configurations")),
                    "tableType": typed("String", json!("Configurations"))
                }))]),
            ),
            "rows": rows,
            "tableView": {"asset": asset("tableView-1.0.0", json!({}), json!([
                component("viewData", "tableViewData-1.0.0", json!({
                    "columnOrder": typed("String", json!(column_order)),
                    "rowOrder": typed("String", json!(row_order))
                }))
            ]))}
        }],
        "cachedRevIds": {},
        "testRowData": []
    })
}

pub(crate) fn root_record(
    class_tag: [u8; 3],
    record_index: u32,
    table_id: &str,
    row_id: &str,
) -> Vec<u8> {
    let mut record = Vec::new();
    indexed_header(&mut record, class_tag, record_index);
    record.extend_from_slice(&0u32.to_le_bytes());
    push_lp(&mut record, "DesignConfigurationRoot");
    record.extend_from_slice(&[0; 11]);
    record.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut record, table_id);
    lp_utf16(&mut record, row_id);
    record.extend_from_slice(&0u32.to_le_bytes());
    record
}

pub(crate) const ROOT_RECORD: u32 = 349;

pub(crate) fn with_root_segment(archive: Vec<u8>, root: Vec<u8>) -> Vec<u8> {
    with_root_segment_in(archive, "FusionDesignSegmentType1", root)
}

pub(crate) fn with_root_segment_in(archive: Vec<u8>, segment: &str, root: Vec<u8>) -> Vec<u8> {
    use std::io::Write;

    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "11111111-2222-3333-4444-555555555555",
            "",
            1,
            "Design",
            &[ROOT_RECORD.into()],
        )],
        &[(ROOT_RECORD.into(), 0)],
    );
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        zip.raw_copy_file(source.by_index_raw(index).unwrap())
            .unwrap();
    }
    for (name, payload) in [("BulkStream.dat", root), ("MetaStream.dat", metadata)] {
        zip.start_file(format!("FusionAssetName[Active]/{segment}/{name}"), stored)
            .unwrap();
        zip.write_all(&payload).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub(crate) fn rows(ir: &cadmpeg_ir::CadIr) -> Vec<crate::design::configurations::Configuration> {
    use crate::design::configurations::StatedTargets;
    let native = crate::test_support::native_fixture::f3d_native(ir);
    let scopes = &native.design_parameter_scopes;
    let ordinals = crate::design::features::ordinals(scopes, native.order_records());
    let parameters = crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &native.design_parameters,
            owners: &native.design_parameter_owners,
            companions: &native.design_parameter_companions,
            scopes,
            ordinals: ordinals.clone(),
            ..Default::default()
        },
        &mut Vec::new(),
    );
    let features = crate::design::features::read(
        scopes,
        &ordinals,
        &native.design_sketch_placements,
        &mut Vec::new(),
    );
    let by_id = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect();
    let feature_ids = features.iter().map(|feature| &feature.id).collect();
    crate::design::configurations::read(
        &native.design_configurations.iter().collect::<Vec<_>>(),
        &StatedTargets {
            targets: ConfigurationTargets {
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                scopes,
                operations: crate::design::features::Operations::new(),
                document: None,
            },
            parameters: &by_id,
            features: &feature_ids,
        },
    )
    .expect("configuration rows")
    .configurations
}

pub(crate) fn set_active_row(ir: &mut cadmpeg_ir::CadIr, row_id: &str) {
    crate::test_support::native_fixture::update_f3d_native(ir, |native| {
        native.design_configurations[0]
            .set_active_row(
                cadmpeg_f3d_native::records::configuration::DesignConfigurationActiveRow {
                    record_index: ROOT_RECORD,
                    table_id: "1".into(),
                    row_id: row_id.into(),
                },
            )
            .unwrap();
    });
}

pub(crate) fn parameter(index: u32, name: &str) -> DesignParameter {
    let mut frame = crate::design::test_support::parameter_record(
        None,
        "10 mm",
        "User Parameter",
        Some("mm"),
        name,
        1.0,
    );
    frame[7..11].copy_from_slice(&index.to_le_bytes());
    let mut parameter =
        crate::design::decode::parameters::parse_design_parameter_record(&frame).unwrap();
    parameter.id = format!("{STREAM}:design-parameter#{index}");
    parameter
}

pub(crate) fn owner(stream: &str, index: u32, parameter: u32) -> DesignParameterOwner {
    json::from_value(json!({
        "id": format!("{stream}:design-parameter-owner#{index}"),
        "byte_offset": 2000,
        "frame_length": 104,
        "class_tag": "351",
        "record_index": index,
        "scope_record_index": 314,
        "local_ordinal": 0,
        "evaluated_value": 1.0,
        "evaluated_value_offset": 2040,
        "parameter_record_index": parameter,
        "owned_ordinal": 1,
        "variant": 0,
        "companion_record_index": index + 1,
    }))
    .unwrap()
}

pub(crate) fn scope(index: u32) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{index}"),
        DesignFeatureKind::Extrude,
        index,
    )
    .unwrap()
}

#[derive(Debug, Clone)]
pub(crate) struct NeutralParameter {
    pub(crate) id: ParameterId,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Option<CellValue>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NeutralFeature {
    pub(crate) id: FeatureId,
    pub(crate) name: Option<String>,
    pub(crate) suppressed: Option<bool>,
    pub(crate) native_ref: Option<String>,
}

pub(crate) fn neutral_parameter(native: &DesignParameter) -> NeutralParameter {
    NeutralParameter {
        id: crate::record_ids::neutral_parameter_id(native),
        name: native.name().to_owned(),
        expression: "10 mm".into(),
        value: None,
        native_ref: None,
    }
}

pub(crate) fn neutral_feature(scope: &DesignParameterScope) -> NeutralFeature {
    NeutralFeature {
        id: crate::record_ids::neutral_feature_id(scope),
        name: Some("Extrusion 2".into()),
        suppressed: Some(false),
        native_ref: None,
    }
}

pub(crate) struct Natives {
    pub(crate) parameters: Vec<DesignParameter>,
    pub(crate) owners: Vec<DesignParameterOwner>,
    pub(crate) scopes: Vec<DesignParameterScope>,
    pub(crate) neutral_parameters: Vec<NeutralParameter>,
    pub(crate) neutral_features: Vec<NeutralFeature>,
}

impl Natives {
    pub(crate) fn complete() -> Self {
        let parameters = vec![parameter(202, "hh"), parameter(329, "d4")];
        let scopes = vec![scope(314)];
        Self {
            neutral_parameters: parameters.iter().map(neutral_parameter).collect(),
            neutral_features: vec![neutral_feature(&scopes[0])],
            owners: vec![owner(STREAM, 330, 329)],
            parameters,
            scopes,
        }
    }

    pub(crate) fn attach(
        &mut self,
        documents: &[cadmpeg_f3d_native::records::configuration::DesignConfiguration],
        changed: &std::collections::HashMap<String, Vec<cadmpeg_ir::ids::BodyId>>,
    ) {
        let mut native = cadmpeg_f3d_native::native::F3dNative {
            design_configurations: documents.to_vec(),
            design_parameters: self.parameters.clone(),
            design_parameter_owners: self.owners.clone(),
            design_parameter_scopes: self.scopes.clone(),
            design_feature_timelines: crate::design::test_support::synthetic_feature_timelines(
                &self.scopes,
            ),
            ..Default::default()
        };
        let parameters = crate::design::parameters::read(
            &crate::design::parameters::Inputs {
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                companions: &native.design_parameter_companions,
                scopes: &native.design_parameter_scopes,
                ordinals: crate::design::features::ordinals(
                    &native.design_parameter_scopes,
                    native.order_records(),
                ),
                annotation_frames: &native.design_dimension_annotation_frames,
                presentation_frames: &native.design_dimension_presentation_frames,
            },
            &mut Vec::new(),
        );
        let archive = super::zip_fixture::f3d_with_configurations(
            &super::smbh_geometry_fixture::synthetic_geometry_smbh(),
            &[],
        );
        let outputs = crate::design::made::ScopeOutputs {
            made: super::producers::made_bodies(&native, changed),
            ..Default::default()
        };
        super::zip_fixture::with_scan(&archive, |scan| {
            crate::decode::attach_design(
                scan,
                &mut native,
                &crate::history::owners::AttachInputs {
                    sketches: &crate::design::sketches::Sketches::default(),
                    parameters: &parameters,
                    scope_histories: &ScopeHistories::default(),
                    outputs: &outputs,
                    history_owners: &std::collections::HashMap::new(),
                },
                &cadmpeg_ir::CadIr::empty(),
                &mut Vec::new(),
            )
        })
        .unwrap();
        self.scopes = native.design_parameter_scopes;
    }

    pub(crate) fn records(&self) -> ConfigurationTargets<'_> {
        ConfigurationTargets {
            parameters: &self.parameters,
            owners: &self.owners,
            scopes: &self.scopes,
            operations: crate::design::features::Operations::new(),
            document: None,
        }
    }

    pub(crate) fn own_parameters(&self) -> Vec<(ParameterId, Option<&str>, OwnParameter)> {
        self.neutral_parameters
            .iter()
            .map(|parameter| {
                let own = OwnParameter {
                    name: parameter.name.clone(),
                    cell: ParameterCell {
                        expression: parameter.expression.clone(),
                        value: match parameter.value {
                            Some(CellValue::Length(length)) => Some(CellValue::Length(length)),
                            _ => None,
                        },
                    },
                };
                (parameter.id.clone(), parameter.native_ref.as_deref(), own)
            })
            .collect()
    }

    pub(crate) fn own_features(&self) -> Vec<(FeatureId, Option<&str>, OwnFeature)> {
        self.neutral_features
            .iter()
            .map(|feature| {
                let own = OwnFeature {
                    name: feature.name.clone(),
                    suppressed: feature.suppressed,
                };
                (feature.id.clone(), feature.native_ref.as_deref(), own)
            })
            .collect()
    }

    pub(crate) fn targets(&self) -> NeutralTargets<'_> {
        NeutralTargets {
            targets: self.records(),
            parameters: &self.neutral_parameters,
            features: &self.neutral_features,
        }
    }
}

pub(crate) struct NeutralTargets<'a> {
    targets: ConfigurationTargets<'a>,
    parameters: &'a [NeutralParameter],
    features: &'a [NeutralFeature],
}

impl ColumnRecords for NeutralTargets<'_> {
    fn parameter(
        &self,
        _column: &str,
        target: &cadmpeg_f3d_native::records::configuration::table::ColumnTarget,
    ) -> Option<(ParameterId, Option<Quantity>)> {
        let id = crate::record_ids::neutral_parameter_id(self.targets.parameter(target)?);
        let parameter = self
            .parameters
            .iter()
            .find(|parameter| parameter.id == id)?;
        let quantity = parameter.value.as_ref().and_then(|value| match value {
            CellValue::Length(_) => Some(Quantity::LENGTH),
            CellValue::Angle(_) => Some(Quantity::ANGLE),
            CellValue::Real(_) => Some(Quantity::REAL),
            CellValue::Integer(_) | CellValue::Boolean(_) | CellValue::String(_) => None,
        });
        Some((id, quantity))
    }

    fn feature(&self, _column: &str, scope: u32) -> Option<FeatureId> {
        let id = crate::record_ids::neutral_feature_id(self.targets.scope(scope)?);
        self.features
            .iter()
            .any(|feature| feature.id == id)
            .then_some(id)
    }
}
