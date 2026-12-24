// SPDX-License-Identifier: Apache-2.0
//! Synthetic configuration-table documents and Design configuration root records.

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
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::test_support::{indexed_header, lp_ascii, lp_utf16};
use crate::F3dCodec;

/// `ir` with no source and no unknown native records.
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

/// `ir` written with `fidelity`: the report, which names one of the write
/// paths `paths`, and the bytes.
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

/// The Design stream of the parameter records of [`Natives`].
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

/// The `object` value of a document-property column.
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

/// The `object` value of a column that names Design record `record` of `kind`.
pub(crate) fn object_target(record: &str, kind: &str) -> Value {
    component_value(
        "configuredObject-1.0.0",
        json!({"id": typed("String", json!(record)), "type": typed("String", json!(kind))}),
    )
}

/// The `data` value of a parameter cell.
pub(crate) fn expression_cell(expression: &str, value: f64) -> Value {
    component_value(
        "variant.expression-1.0.0",
        json!({
            "expression": typed("String", json!(expression)),
            "value": component_value("variant.float64-1.0.0", json!({"value": typed("Float64", json!(value))}))
        }),
    )
}

/// The `data` value of a feature cell.
pub(crate) fn bool_cell(value: bool) -> Value {
    component_value(
        "variant.bool-1.0.0",
        json!({"value": typed("Bool", json!(value))}),
    )
}

/// The `data` value of a property cell.
pub(crate) fn string_cell(text: &str) -> Value {
    component_value(
        "variant.string-1.0.0",
        json!({"value": typed("String", json!(text))}),
    )
}

/// One table row: id, name, and `(column id, data)` cells.
pub(crate) type Row<'a> = (&'a str, &'a str, Vec<(&'a str, Value)>);

/// A table document with one table `table_id`, the `(column id, object)`
/// columns, `rows` in array order, and the authored `row_order`.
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

/// A Design `DesignConfigurationRoot` record that names `row_id` of `table_id`.
pub(crate) fn root_record(
    class_tag: [u8; 3],
    record_index: u32,
    table_id: &str,
    row_id: &str,
) -> Vec<u8> {
    let mut record = Vec::new();
    indexed_header(&mut record, class_tag, record_index);
    record.extend_from_slice(&0u32.to_le_bytes());
    lp_ascii(&mut record, "DesignConfigurationRoot");
    record.extend_from_slice(&[0; 11]);
    record.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut record, table_id);
    lp_utf16(&mut record, row_id);
    record.extend_from_slice(&0u32.to_le_bytes());
    record
}

/// Indexed-record index of the root record that [`with_root_segment`] stores.
pub(crate) const ROOT_RECORD: u32 = 349;

/// `archive` with a `FusionDesignSegmentType1` segment whose one primary record
/// is `root`, which must carry class tag `256` and index [`ROOT_RECORD`].
pub(crate) fn with_root_segment(archive: Vec<u8>, root: Vec<u8>) -> Vec<u8> {
    with_root_segment_in(archive, "FusionDesignSegmentType1", root)
}

/// [`with_root_segment`] with the segment folder `segment`.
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
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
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

/// The rows that the native configuration documents of `ir` read as against
/// its native and neutral records.
pub(crate) fn rows(ir: &cadmpeg_ir::CadIr) -> Vec<crate::design::configurations::Configuration> {
    use crate::design::configurations::StatedTargets;
    let native = crate::test_support::native_fixture::f3d_native(ir);
    let scopes = &native.design_parameter_scopes;
    let timelines = &native.design_feature_timelines;
    let ordinals = crate::design::features::ordinals(scopes, timelines);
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
    )
    .unwrap();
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
                document: None,
            },
            parameters: &by_id,
            features: &feature_ids,
        },
    )
    .expect("configuration rows")
    .configurations
}

/// Attach the active row `row_id` of table `1` to the first native
/// configuration document.
pub(crate) fn set_active_row(ir: &mut cadmpeg_ir::CadIr, row_id: &str) {
    crate::test_support::native_fixture::update_f3d_native(ir, |native| {
        native.design_configurations[0]
            .set_active_row(
                crate::records::configuration::DesignConfigurationActiveRow {
                    record_index: ROOT_RECORD,
                    table_id: "1".into(),
                    row_id: row_id.into(),
                },
            )
            .unwrap();
    });
}

/// Document parameter record `index` in the test parameter stream.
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
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{index}"),
        DesignFeatureKind::Extrude,
        index,
    )
}

/// A parameter of the design, as a configuration column names it.
#[derive(Debug, Clone)]
pub(crate) struct NeutralParameter {
    pub(crate) id: ParameterId,
    pub(crate) name: String,
    pub(crate) expression: String,
    pub(crate) value: Option<CellValue>,
    pub(crate) native_ref: Option<String>,
}

/// A feature of the design, as a configuration column names it.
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

/// Native and neutral records of a configuration table whose columns name
/// parameter records 202 and 329 (through owner 330) and parameter scope 314.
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

    /// Run the decoder's design attachment over `documents` and these
    /// records, and keep the parameter scopes in the state that it leaves
    /// them.
    pub(crate) fn attach(
        &mut self,
        documents: &[crate::records::configuration::DesignConfiguration],
    ) {
        let mut native = crate::native::F3dNative {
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
                    &native.design_feature_timelines,
                ),
                annotation_frames: &native.design_dimension_annotation_frames,
                presentation_frames: &native.design_dimension_presentation_frames,
            },
            &mut Vec::new(),
        )
        .unwrap();
        let mut ir = cadmpeg_ir::CadIr::empty();
        let archive = super::zip_fixture::f3d_with_configurations(
            &super::smbh_geometry_fixture::synthetic_geometry_smbh(),
            &[],
        );
        super::zip_fixture::with_scan(&archive, |scan| {
            super::with_decode_context(|ctx| {
                crate::decode::attach_design(
                    ctx,
                    scan,
                    &mut native,
                    &crate::history::owners::AttachInputs {
                        sketches: &crate::design::sketches::Sketches::default(),
                        parameters: &parameters,
                        scope_histories: &std::collections::HashMap::new(),
                        inactive_outputs: &std::collections::BTreeSet::new(),
                        history_owners: &std::collections::HashMap::new(),
                    },
                    &mut ir,
                    &mut Vec::new(),
                )
            })
        })
        .unwrap();
        self.scopes = native.design_parameter_scopes;
    }

    pub(crate) fn records(&self) -> ConfigurationTargets<'_> {
        ConfigurationTargets {
            parameters: &self.parameters,
            owners: &self.owners,
            scopes: &self.scopes,
            document: None,
        }
    }

    /// The id, the record and the state of each neutral parameter.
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

    /// The id, the record and the state of each neutral feature.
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

/// Configuration columns resolved against neutral parameter and feature
/// records.
pub(crate) struct NeutralTargets<'a> {
    targets: ConfigurationTargets<'a>,
    parameters: &'a [NeutralParameter],
    features: &'a [NeutralFeature],
}

impl ColumnRecords for NeutralTargets<'_> {
    fn parameter(
        &self,
        _column: &str,
        target: &crate::records::configuration::table::ColumnTarget,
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
