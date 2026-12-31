// SPDX-License-Identifier: Apache-2.0
//! Observe the staged archive with the production reader.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::design::configuration::PartNumber;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::columns::Columns;
use super::{Destinations, Written};
use crate::design::configurations::{root_document, CellValue, Configuration};
use crate::design_v11::configurations::{agree, chain};
use crate::design_v11::parameters::formula::Vocabulary;
use crate::loss::F3dLossCode;
use crate::writer::{read_written, read_written_document};
use cadmpeg_f3d_native::ids::{neutral_configuration_id, neutral_parameter_id_parts};
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::configuration::table::{test_row_differences, TestRowTarget};
use cadmpeg_f3d_native::records::configuration::{
    DesignConfiguration, DesignConfigurationActiveRow,
};

struct ParameterPlacement {
    id: ParameterId,
    name: String,
    expression: String,
    value: Option<CellValue>,
}

struct NativeComparison {
    losses: Vec<LossNote>,
    matches_plan: bool,
}

pub(in crate::writer) struct Destination<'a> {
    pub(in crate::writer) documents: Cow<'a, [DesignConfiguration]>,
    rows: BTreeMap<String, Configuration>,
    test_rows: Option<(usize, BTreeMap<String, TestRowTarget>)>,
    parameters: BTreeMap<ParameterId, ParameterPlacement>,
    features: BTreeMap<FeatureId, FeatureId>,
    configured_parameters: BTreeSet<ParameterId>,
    part_numbers: BTreeMap<ConfigurationId, PartNumber>,
    generated: bool,
}

impl<'a> Destination<'a> {
    pub(super) fn retained(
        written: Written<'a, '_>,
        columns: &Columns<'_>,
        part_numbers: BTreeMap<ConfigurationId, PartNumber>,
    ) -> Self {
        Self::new(
            written,
            columns,
            None,
            part_numbers,
            None,
            None,
            super::super::DESIGN_BULK,
        )
    }

    pub(in crate::writer::generate) fn synthesized(
        written: Written<'a, '_>,
        columns: &Columns<'_>,
        mut documents: Vec<DesignConfiguration>,
        root: &super::Plan,
        part_numbers: BTreeMap<ConfigurationId, PartNumber>,
        destinations: &Destinations<'_>,
        bulk_stream: &str,
    ) -> Result<Self, CodecError> {
        if let Some((table, row)) = root.active_ids() {
            if let Some(index) = root_document(&documents, table) {
                documents[index].set_active_row(DesignConfigurationActiveRow {
                    record_index: 0,
                    table_id: table.to_owned(),
                    row_id: row.to_owned(),
                })?;
            }
        }
        Ok(Self::new(
            written,
            columns,
            Some(documents),
            part_numbers,
            Some(root),
            Some(destinations),
            bulk_stream,
        ))
    }

    pub(in crate::writer::generate) fn into_owned(self) -> Destination<'static> {
        Destination {
            documents: Cow::Owned(self.documents.into_owned()),
            ..self
        }
    }

    fn new(
        written: Written<'a, '_>,
        columns: &Columns<'_>,
        placed: Option<Vec<DesignConfiguration>>,
        part_numbers: BTreeMap<ConfigurationId, PartNumber>,
        root: Option<&super::Plan>,
        destinations: Option<&Destinations<'_>>,
        bulk_stream: &str,
    ) -> Self {
        let stream = cadmpeg_f3d_native::ids::native_scope(bulk_stream);
        let parameters: BTreeMap<_, _> = destinations
            .into_iter()
            .flat_map(|destinations| &destinations.parameters)
            .map(|(source, place)| {
                (
                    source.clone(),
                    ParameterPlacement {
                        id: neutral_parameter_id_parts(&stream, place.index),
                        name: place.name.to_owned(),
                        expression: place.expression.to_owned(),
                        value: columns
                            .own
                            .get(source)
                            .and_then(|own| own.cell.value.clone()),
                    },
                )
            })
            .collect();
        let features = destinations
            .and_then(|destinations| destinations.features.as_ref())
            .into_iter()
            .flatten()
            .map(|(source, (_, placed))| (source.clone(), placed.clone()))
            .collect();
        let bases = columns.bases();
        let planned = written
            .projection
            .configurations
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect::<BTreeMap<_, _>>();
        let documents = placed.as_deref().unwrap_or(&written.documents);
        let rules = written
            .documents
            .iter()
            .zip(documents.iter())
            .filter(|(source, _)| source.rule().is_some())
            .filter_map(|(source, placed)| {
                let key = |name| {
                    cadmpeg_core::text::NonBlankString::new(format!("activation_rule:{name}"))
                };
                Some((key(source.entry_name())?, key(placed.entry_name())?))
            })
            .collect::<BTreeMap<_, _>>();
        let mut rows = BTreeMap::new();
        for (index, (before, after)) in written.documents.iter().zip(documents.iter()).enumerate() {
            for table in before.tables() {
                for row in &table.rows {
                    let source = neutral_configuration_id(before.entry_name(), &row.id);
                    let (Some(requested), Some(planned)) = (
                        written.expected.get(source.as_str()),
                        planned.get(source.as_str()),
                    ) else {
                        continue;
                    };
                    let row = root.map_or(row.id.as_str(), |root| {
                        root.placed_row(index, table.position, &row.id)
                    });
                    let id = neutral_configuration_id(after.entry_name(), row).to_string();
                    let mut requested = (*requested).clone();
                    requested.parameters.retain(|id, cell| {
                        bases.cell(planned, id).is_some_and(|planned| {
                            planned.expression == cell.expression
                                && (cell.value.is_none() || planned.value == cell.value)
                        })
                    });
                    requested
                        .features
                        .retain(|id, computed| bases.computed(planned, id) == Some(*computed));
                    requested
                        .properties
                        .retain(|key, text| planned.properties.get(key) == Some(text));
                    requested.document = after.id();
                    requested.active = root.map_or(requested.active, |root| {
                        root.active() == Some(requested.id.as_str())
                    });
                    requested.properties = requested
                        .properties
                        .into_iter()
                        .map(|(key, value)| (rules.get(&key).cloned().unwrap_or(key), value))
                        .collect();
                    rows.insert(id, requested);
                }
            }
        }
        Self {
            documents: placed.map_or(written.documents, Cow::Owned),
            rows,
            test_rows: written.test_rows,
            parameters,
            features,
            configured_parameters: written.bindings.parameters.into_values().collect(),
            part_numbers,
            generated: root.is_some(),
        }
    }

    pub(in crate::writer) fn read_back(
        &self,
        token: NativeToken,
        policy: &DecodePolicy,
        archive: &[u8],
        target: &CadIr,
    ) -> Vec<LossNote> {
        if self.documents.is_empty() {
            return Vec::new();
        }
        if self.rows.is_empty() {
            read_written(archive, policy, |ctx, root| {
                let scan = crate::container::scan_with(
                    ctx,
                    root,
                    crate::container::ScanOptions::new(
                        crate::container::ScanScope::Configurations,
                        1,
                    ),
                )?;
                let decoded = crate::design::configurations::decode_configurations(
                    ctx,
                    &scan,
                    &mut Vec::new(),
                )?;
                Ok(self.compare_wire(&decoded.documents).losses)
            })
        } else {
            read_written_document(archive, policy, token, |read, native| {
                self.differences(target, read, native)
            })
        }
        .unwrap_or_else(|error| vec![self.unread(&error)])
    }

    pub(in crate::writer) fn differences(
        &self,
        target: &CadIr,
        read: &CadIr,
        native: &F3dNative,
    ) -> Vec<LossNote> {
        let NativeComparison {
            mut losses,
            matches_plan,
        } = self.compare_wire(&native.design_configurations);
        if matches_plan && !self.rows.is_empty() {
            self.compare_parameters(target, read, &mut losses);
            self.compare_v11(target, read, &mut losses);
        }
        losses
    }

    pub(in crate::writer) fn unread(&self, error: &CodecError) -> LossNote {
        let mut ids: Vec<_> = self.documents.iter().map(DesignConfiguration::id).collect();
        ids.sort_unstable();
        ids.dedup();
        F3dLossCode::WriterConfigurationReadBackUnread.note(format!(
            "the F3D write cannot read the written configuration records ({error}): {}",
            ids.iter()
                .collect::<crate::loss::named_records::NamedRecords>()
        ))
    }

    fn compare_parameters(&self, target: &CadIr, read: &CadIr, losses: &mut Vec<LossNote>) {
        let named = self
            .rows
            .values()
            .flat_map(|row| row.parameters.keys())
            .chain(&self.configured_parameters)
            .collect::<BTreeSet<_>>();
        if read.design.scopes.is_empty() {
            if !named.is_empty() {
                losses.push(F3dLossCode::WriterConfigurationReadBackUnread.note(format!(
                    "the F3D write read back no design scope, so {} configuration parameter(s) could not be compared",
                    named.len()
                )));
            }
            return;
        }
        let actual = read
            .design
            .parameters
            .iter()
            .map(|parameter| (&parameter.id, parameter))
            .collect::<BTreeMap<_, _>>();
        losses.extend(ListedExportLoss::ValueUnwritable.note(
            "F3D",
            "reads these configuration parameters from Design with a different name, own expression or value",
            named.into_iter().filter_map(|id| {
                let ParameterPlacement { id: placed, name, expression, value } =
                    self.parameters.get(id)?;
                let Some(actual_param) = actual.get(placed) else {
                    return Some(format!("{id}: expected Design parameter {name:?}"));
                };
                let value_agrees = match (
                    value,
                    actual_param.value.as_ref().and_then(|value| CellValue::stated(value, actual_param.kind.as_ref())),
                ) {
                    (Some(want), Some(got)) => agree(want, &got, &target.tolerances),
                    (want, got) => want.as_ref() == got.as_ref(),
                };
                let scoped = match &actual_param.definition {
                    ParameterDefinition::Expression(expr) => expr
                        .references()
                        .into_iter()
                        .filter_map(|reference| match &reference.target {
                            cadmpeg_ir::design::dimension::RefTarget::Parameter(ref_id) => {
                                actual.get(ref_id).copied()
                            }
                            cadmpeg_ir::design::dimension::RefTarget::External { .. } => None,
                        })
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                let vocabulary = Vocabulary::new(scoped);
                let agrees = actual_param.name.as_ref().is_some_and(|read| read.as_str() == name)
                    && (matches!(actual_param.definition, ParameterDefinition::Driven)
                        || actual_param.definition
                            == ParameterDefinition::Expression(
                                vocabulary.expression(expression, actual_param),
                            ))
                    && value_agrees;
                (!agrees).then(|| {
                    format!(
                        "{id}: expected {name:?} {expression:?} {value:?}, reads {:?} {:?} {:?}",
                        actual_param.name, actual_param.definition, actual_param.value
                    )
                })
            }),
        ));
    }

    fn compare_wire(&self, read: &[DesignConfiguration]) -> NativeComparison {
        let read = read
            .iter()
            .map(|document| (document.entry_name(), document))
            .collect::<BTreeMap<_, _>>();
        let mut changes = read
            .keys()
            .filter(|name| {
                !self
                    .documents
                    .iter()
                    .any(|document| document.entry_name() == **name)
            })
            .map(|name| format!("{name}: unplanned configuration document"))
            .collect::<Vec<_>>();
        let mut matches_plan = changes.is_empty();
        for (index, expected) in self.documents.iter().enumerate() {
            let name = expected.entry_name();
            let Some(actual) = read.get(name) else {
                changes.push(format!("{name}: missing configuration document"));
                matches_plan = false;
                continue;
            };
            let active = |document: &DesignConfiguration| {
                document
                    .active_row()
                    .map(|row| (row.table_id.clone(), row.row_id.clone()))
            };
            let expected_active = active(expected);
            let actual_active = active(actual);
            matches_plan &=
                expected_active == actual_active && expected.payload() == actual.payload();
            if expected_active != actual_active {
                changes.push(format!(
                    "{name}: active table and row {expected_active:?}, reads {actual_active:?}"
                ));
            }
            if expected.rule() != actual.rule() {
                changes.push(format!(
                    "{name}: activation rule {:?}, reads {:?}",
                    expected.rule(),
                    actual.rule()
                ));
            }
            let test_plan = self
                .test_rows
                .as_ref()
                .filter(|(at, _)| *at == index)
                .map(|(_, rows)| rows);
            let test_rows = test_plan.map_or_else(BTreeSet::new, |target| {
                test_row_differences(actual.payload(), target)
            });
            if test_rows.is_empty()
                && expected.payload().get("testRowData") != actual.payload().get("testRowData")
            {
                changes.push(format!(
                    "{name}: testRowData {:?}, reads {:?}",
                    expected.payload().get("testRowData"),
                    actual.payload().get("testRowData")
                ));
            }
            for column in test_rows {
                let stated = test_plan
                    .and_then(|plan| plan.get(column))
                    .and_then(|target| target.members.as_ref());
                changes.push(format!(
                    "{name}: testRowData column {column} stated {stated:?}"
                ));
            }
            let table_changes = changes.len();
            for table in actual.tables() {
                if !expected
                    .tables()
                    .iter()
                    .any(|planned| planned.id == table.id)
                {
                    changes.push(format!("{name}: unplanned table {}", table.id));
                }
            }
            for table in expected.tables() {
                let Some(back) = actual.tables().iter().find(|back| back.id == table.id) else {
                    changes.push(format!("{name}: missing table {}", table.id));
                    continue;
                };
                if table.columns != back.columns {
                    changes.push(format!(
                        "{name}: table {} columns {:?}, reads {:?}",
                        table.id, table.columns, back.columns
                    ));
                }
                let expected_rows = table.rows.iter().map(|row| (&row.id, &row.name));
                let actual_rows = back.rows.iter().map(|row| (&row.id, &row.name));
                if expected_rows.clone().ne(actual_rows.clone()) {
                    changes.push(format!(
                        "{name}: table {} rows {:?}, reads {:?}",
                        table.id,
                        expected_rows.collect::<Vec<_>>(),
                        actual_rows.collect::<Vec<_>>()
                    ));
                }
                let rows = back
                    .rows
                    .iter()
                    .map(|row| (&row.id, row))
                    .collect::<BTreeMap<_, _>>();
                for row in &table.rows {
                    let Some(back) = rows.get(&row.id) else {
                        continue;
                    };
                    let back_cells = back
                        .cells
                        .iter()
                        .map(|cell| (&cell.column_id, &cell.value))
                        .collect::<BTreeMap<_, _>>();
                    let expected_cells = row
                        .cells
                        .iter()
                        .map(|cell| (&cell.column_id, &cell.value))
                        .collect::<BTreeMap<_, _>>();
                    for column in expected_cells
                        .keys()
                        .chain(back_cells.keys())
                        .copied()
                        .collect::<BTreeSet<_>>()
                    {
                        let (value, back) = (expected_cells.get(column), back_cells.get(column));
                        if value != back {
                            changes.push(format!(
                                "{name}: row {}, column {column} stated {value:?}, reads {back:?}",
                                row.id
                            ));
                        }
                    }
                }
            }
            if expected.rule().is_none() {
                let expected_payload = expected.payload();
                let actual_payload = actual.payload();
                let typed_tables_changed = changes.len() != table_changes;
                for key in expected_payload
                    .keys()
                    .chain(actual_payload.keys())
                    .collect::<BTreeSet<_>>()
                {
                    if key == "testRowData" || (key == "tables" && typed_tables_changed) {
                        continue;
                    }
                    if expected_payload.get(key) != actual_payload.get(key) {
                        changes.push(format!("{name}: configuration payload differs at {key}"));
                    }
                }
            }
        }
        NativeComparison {
            matches_plan,
            losses: ListedExportLoss::ValueUnwritable
                .note(
                    "F3D",
                    "reads different configuration facts from the written archive",
                    changes,
                )
                .into_iter()
                .collect(),
        }
    }

    fn compare_v11(&self, target: &CadIr, actual: &CadIr, losses: &mut Vec<LossNote>) {
        let authored = target
            .design
            .configurations
            .iter()
            .map(|row| (&row.id, row))
            .collect::<BTreeMap<_, _>>();
        let active = actual
            .design
            .scopes
            .iter()
            .filter_map(|scope| Some((&scope.definition, scope.active_configuration.as_ref()?)))
            .collect::<BTreeMap<_, _>>();
        let parameters = actual
            .design
            .parameters
            .iter()
            .map(|parameter| (&parameter.id, parameter))
            .collect::<BTreeMap<_, _>>();
        let read = actual
            .design
            .configurations
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect::<BTreeMap<_, _>>();
        let mut missing = Vec::new();
        for (id, expected) in &self.rows {
            let Some(authored_row) = authored.get(&expected.id) else {
                continue;
            };
            let path = format!("design.configurations[{}]", authored_row.id);
            let Some(actual) = read.get(id.as_str()) else {
                missing.push(format!(
                    "{path}: configuration has no v11 row in the written archive"
                ));
                continue;
            };
            let scope = if self.generated
                && target
                    .root_scope()
                    .is_some_and(|root| root.definition == authored_row.scope)
            {
                crate::tree::file_root_id()
            } else {
                authored_row.scope.clone()
            };
            let document = Some(expected.document.as_str());
            if actual.scope != scope
                || actual
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    != document
            {
                missing.push(format!(
                    "{path}: scope {scope}, native reference {document:?}, reads {} {:?}",
                    actual.scope, actual.native_ref
                ));
            }
            if (active.get(&actual.scope) == Some(&&actual.id)) != expected.active {
                missing.push(format!("{path}: expected active state {}", expected.active));
            }
            let description = chain(authored_row, &authored)
                .iter()
                .filter_map(|level| level.overrides.definitions.get(&authored_row.scope))
                .any(|fields| fields.description.is_some());
            if !expected.active {
                let mut vocabulary = Vocabulary::default();
                for parameter in target
                    .design
                    .parameters
                    .iter()
                    .filter(|p| p.scope == authored_row.scope)
                {
                    let (name, id) = match self.parameters.get(&parameter.id) {
                        Some(bound) => (Some(bound.name.as_str()), &bound.id),
                        None if !self.generated => (
                            parameter
                                .name
                                .as_ref()
                                .map(cadmpeg_core::text::NonBlankString::as_str),
                            &parameter.id,
                        ),
                        None => continue,
                    };
                    if let (Some(name), Some(record)) = (name, parameters.get(id)) {
                        vocabulary.insert(name, record);
                    }
                }
                for (parameter, cell) in &expected.parameters {
                    let text = &cell.expression;
                    let id = self
                        .parameters
                        .get(parameter)
                        .map_or(parameter, |bound| &bound.id);
                    let value = cell.value.as_ref().and_then(CellValue::design);
                    let expression = parameters
                        .get(id)
                        .map(|parameter| vocabulary.expression(text, parameter));
                    let back = actual.overrides.parameters.get(id);
                    if back.is_none_or(|back| back.value != value || back.expression != expression)
                    {
                        missing.push(format!("{path}.overrides.parameters[{parameter}]: expression {text:?}, cache {value:?}, reads {back:?}"));
                    }
                }
                for (feature, computed) in &expected.features {
                    let suppressed = !computed;
                    let back = actual
                        .overrides
                        .features
                        .get(self.features.get(feature).unwrap_or(feature))
                        .and_then(|state| state.suppressed);
                    if back != Some(suppressed) {
                        missing.push(format!("{path}.overrides.features[{feature}].suppressed: {suppressed}, reads {back:?}"));
                    }
                }
            }
            let identity = actual.overrides.definitions.get(&actual.scope);
            if let Some(part_number) = self
                .part_numbers
                .get(&expected.id)
                .filter(|_| expected.properties.contains_key("property:Part Number"))
            {
                let back = identity.and_then(|identity| identity.part_number.as_ref());
                if back != Some(part_number) {
                    missing.push(format!(
                        "{path}.overrides.definitions[{}].part_number: {part_number:?}, reads {back:?}",
                        authored_row.scope
                    ));
                }
            }
            if let Some(text) = expected
                .properties
                .get("property:Description")
                .filter(|_| description)
            {
                let back = identity.and_then(|identity| identity.description.as_ref());
                if back != Some(text) {
                    missing.push(format!(
                        "{path}.overrides.definitions[{}].description: {text:?}, reads {back:?}",
                        authored_row.scope
                    ));
                }
            }
        }
        losses.extend(ListedExportLoss::ValueUnwritable.note(
            "F3D",
            "reads these configuration values differently in CADIR v11",
            missing,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{AddOp, Expression, Neutral, Node};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::scalar::{FiniteReal, Length};

    #[test]
    fn compare_parameters_uses_scoped_vocabulary_for_colliding_names() {
        let scope = ProductDefinitionId::mint("test:design:def#0").unwrap();
        let feature = FeatureId::mint("test:design:feature#0").unwrap();
        let doc_x_id = ParameterId::mint("test:design:param#doc_x").unwrap();
        let feat_x_id = ParameterId::mint("test:design:param#feat_x").unwrap();
        let feat_y_id = ParameterId::mint("test:design:param#feat_y").unwrap();
        let mm = Unit::from(UnitSymbol::Mm);
        let mk_param = |id: ParameterId,
                        owner: Option<ParameterOwner>,
                        name: &str,
                        definition: ParameterDefinition,
                        value: f64| {
            DesignParameter {
                owner,
                name: Some(cadmpeg_core::text::NonBlankString::new(name).unwrap()),
                kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
                unit: Some(mm.clone()),
                value: Some(ParameterValue::Number(FiniteReal::new(value).unwrap())),
                ..DesignParameter::new(id, scope.clone(), definition)
            }
        };
        let doc_x = mk_param(
            doc_x_id,
            None,
            "x",
            ParameterDefinition::Expression(Expression::Neutral(Neutral(
                Node::literal(10.0, UnitSymbol::Mm.into()).unwrap(),
            ))),
            10.0,
        );
        let feat_x = mk_param(
            feat_x_id.clone(),
            Some(ParameterOwner::Feature(feature.clone())),
            "x",
            ParameterDefinition::Expression(Expression::Neutral(Neutral(
                Node::literal(2.0, UnitSymbol::Mm.into()).unwrap(),
            ))),
            2.0,
        );
        let feat_y = mk_param(
            feat_y_id.clone(),
            Some(ParameterOwner::Feature(feature)),
            "y",
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::add(
                Node::Reference(ParameterRef::new(RefTarget::Parameter(feat_x_id))),
                AddOp::Add,
                Node::literal(1.0, UnitSymbol::Mm.into()).unwrap(),
            )))),
            3.0,
        );
        let mut ir = CadIr::empty();
        ir.design.scopes.push(DesignScope::new(scope));
        ir.design.parameters = vec![doc_x, feat_x, feat_y];
        let mut parameters = BTreeMap::new();
        parameters.insert(
            feat_y_id.clone(),
            ParameterPlacement {
                id: feat_y_id.clone(),
                name: "y".to_owned(),
                expression: "x + 1 mm".to_owned(),
                value: Some(CellValue::Length(Length::new(3.0).unwrap())),
            },
        );
        let mut configured_parameters = BTreeSet::new();
        configured_parameters.insert(feat_y_id);
        let destination = Destination {
            documents: Cow::Owned(Vec::new()),
            rows: BTreeMap::new(),
            test_rows: None,
            parameters,
            features: BTreeMap::new(),
            configured_parameters,
            part_numbers: BTreeMap::new(),
            generated: true,
        };
        let mut losses = Vec::new();
        destination.compare_parameters(&ir, &ir, &mut losses);
        assert!(losses.is_empty(), "unexpected false losses: {losses:#?}");
    }

    #[test]
    fn compare_parameters_reports_loss_when_read_back_has_no_design_scope() {
        let scope = ProductDefinitionId::mint("test:design:def#0").unwrap();
        let param_id = ParameterId::mint("test:design:param#x").unwrap();
        let mut target = CadIr::empty();
        target.design.scopes.push(DesignScope::new(scope));
        let read = CadIr::empty();
        let mut parameters = BTreeMap::new();
        parameters.insert(
            param_id.clone(),
            ParameterPlacement {
                id: param_id.clone(),
                name: "x".to_owned(),
                expression: "3 mm".to_owned(),
                value: Some(CellValue::Length(Length::new(3.0).unwrap())),
            },
        );
        let mut configured_parameters = BTreeSet::new();
        configured_parameters.insert(param_id);
        let destination = Destination {
            documents: Cow::Owned(Vec::new()),
            rows: BTreeMap::new(),
            test_rows: None,
            parameters,
            features: BTreeMap::new(),
            configured_parameters,
            part_numbers: BTreeMap::new(),
            generated: true,
        };
        let mut losses = Vec::new();
        destination.compare_parameters(&target, &read, &mut losses);
        assert!(
            !losses.is_empty(),
            "empty read-back design.scopes must report a loss instead of skipping comparison"
        );
    }
}
