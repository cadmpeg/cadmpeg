// SPDX-License-Identifier: Apache-2.0
//! Decode and project Design configuration records.

use cadmpeg_core::container::ContainerRole;

use crate::container::ContainerScan;
use crate::design::parameters::Parameter;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
use crate::records::configuration::table::{
    ColumnTarget, ConfigurationRow, ConfigurationTable, ConfiguredValue,
};
use crate::records::configuration::{DesignConfiguration, DesignConfigurationKind};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::edit::Value;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::unknown::part::GivenUpPart;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

mod json;

fn configuration_property_key(
    prefix: &'static str,
    suffix: &str,
) -> Result<cadmpeg_core::text::NonBlankString, CodecError> {
    cadmpeg_core::text::NonBlankString::new(format!("{prefix}{suffix}"))
        .ok_or_else(|| CodecError::malformed("configuration property key is blank"))
}

/// Configuration documents and the count of root records that no table
/// document receives.
#[derive(Debug, Default)]
pub(crate) struct DecodedConfigurations {
    pub(crate) documents: Vec<DesignConfiguration>,
    pub(crate) unbound_roots: usize,
}

/// Decode every JSON design-configuration table and rule entry, and attach the
/// active row of the Design root record to its table document. An entry that
/// does not decode is given up as an archive-entry part into `given_up`.
pub(crate) fn decode_configurations(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<DecodedConfigurations, CodecError> {
    let mut documents = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_asset_entry(entry, ContainerRole::DesignConfig))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        match decode_configuration_document(ctx, &entry.name, bytes) {
            Ok(document) => documents.push(document),
            Err(error) if super::decode::record::is_fatal(&error) => return Err(error),
            Err(error) => {
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                given_up.extend(scan.give_up_entry(ctx, &entry.name, cause, error)?);
            }
        }
    }
    let roots = crate::design::decode::configuration_root::decode_configuration_roots(scan)?;
    let unbound_roots = roots.unparsed + attach_roots(&mut documents, roots.rows)?;
    Ok(DecodedConfigurations {
        documents,
        unbound_roots,
    })
}

fn decode_configuration_document(
    ctx: &DecodeContext<'_>,
    name: &str,
    bytes: &[u8],
) -> Result<DesignConfiguration, CodecError> {
    let payload = json::parse_configuration_payload(ctx, name, bytes)?;
    let serde_json::Value::Object(payload) = payload else {
        return Err(CodecError::malformed(
            "F3D configuration JSON must be an object",
        ));
    };
    let kind = if name.ends_with(".dsgcfgrule") {
        DesignConfigurationKind::Rule
    } else {
        DesignConfigurationKind::Table
    };
    DesignConfiguration::try_new(name.to_owned(), kind, payload)
}

/// Attach the active row of the one root record to its table document, and
/// count the root records that no table document receives.
fn attach_roots(
    documents: &mut [DesignConfiguration],
    rows: Vec<crate::records::configuration::DesignConfigurationActiveRow>,
) -> Result<usize, CodecError> {
    if rows.len() > 1 {
        return Ok(rows.len());
    }
    let mut unbound = 0;
    for row in rows {
        match root_document(documents, &row.table_id) {
            Some(index) => documents[index].set_active_row(row)?,
            None => unbound += 1,
        }
    }
    Ok(unbound)
}

/// The table document that holds `table_id`; with no such document, the only
/// table document.
pub(crate) fn root_document(documents: &[DesignConfiguration], table_id: &str) -> Option<usize> {
    let table_documents = || {
        documents
            .iter()
            .enumerate()
            .filter(|(_, document)| document.kind() == DesignConfigurationKind::Table)
    };
    let mut holding = table_documents()
        .filter(|(_, document)| document.tables().iter().any(|table| table.id == table_id));
    let mut candidates = match holding.next() {
        Some(first) => std::iter::once(first).chain(holding).collect::<Vec<_>>(),
        None => table_documents().collect(),
    };
    let (index, _) = candidates.pop()?;
    candidates.is_empty().then_some(index)
}

/// The stored records that configured objects name by indexed-record index.
pub(crate) struct ConfigurationTargets<'a> {
    pub(crate) parameters: &'a [crate::records::parameters::DesignParameter],
    pub(crate) owners: &'a [crate::records::parameters::DesignParameterOwner],
    pub(crate) scopes: &'a [crate::records::feature::scope::DesignParameterScope],
    /// The prefix of the one document whose records the columns name, or
    /// `None` where the records are of one document.
    pub(crate) document: Option<&'a str>,
}

/// The first of `values`, where all of them have one `key`.
fn unique<T, K: PartialEq>(
    mut values: impl Iterator<Item = T>,
    key: impl Fn(&T) -> K,
) -> Option<T> {
    let first = values.next()?;
    let shared = key(&first);
    values.all(|value| key(&value) == shared).then_some(first)
}

impl<'a> ConfigurationTargets<'a> {
    fn holds(&self, id: &str) -> bool {
        self.document
            .is_none_or(|document| crate::ids::document_prefix(id) == document)
    }

    /// The parameter record `record_index`, limited to `stream` when it is
    /// stated.
    fn parameter_in(
        &self,
        record_index: u32,
        stream: Option<&str>,
    ) -> Option<&'a crate::records::parameters::DesignParameter> {
        unique(
            self.parameters.iter().filter(|parameter| {
                parameter.record_index == record_index
                    && self.holds(&parameter.id)
                    && stream.is_none_or(|stream| {
                        crate::ids::native_stream(&parameter.id) == Some(stream)
                    })
            }),
            |parameter| crate::record_ids::neutral_parameter_id(parameter),
        )
    }

    /// The parameter record that a column of `target` names.
    pub(crate) fn parameter(
        &self,
        target: &ColumnTarget,
    ) -> Option<&'a crate::records::parameters::DesignParameter> {
        match target {
            ColumnTarget::Parameter(record) => self.parameter_in(*record, None),
            ColumnTarget::OwnedParameter(record) => {
                let owner = unique(
                    self.owners
                        .iter()
                        .filter(|owner| owner.record_index() == *record && self.holds(owner.id())),
                    |owner| {
                        (
                            crate::ids::native_stream(owner.id()).map(str::to_owned),
                            owner.parameter_record_index(),
                        )
                    },
                )?;
                self.parameter_in(
                    owner.parameter_record_index(),
                    Some(crate::ids::native_stream(owner.id())?),
                )
            }
            ColumnTarget::Property(_) | ColumnTarget::Feature(_) => None,
        }
    }

    /// The parameter scope record `record_index`.
    pub(crate) fn scope(
        &self,
        record_index: u32,
    ) -> Option<&'a crate::records::feature::scope::DesignParameterScope> {
        unique(
            self.scopes
                .iter()
                .filter(|scope| scope.record_index == record_index && self.holds(&scope.id)),
            |scope| crate::record_ids::neutral_feature_id(scope),
        )
    }
}

/// What the columns of a configuration table name, each column by its id and
/// target.
pub(crate) trait ColumnRecords {
    /// A parameter and the quantity of its number, where it has one.
    fn parameter(
        &self,
        column: &str,
        target: &ColumnTarget,
    ) -> Option<(ParameterId, Option<Quantity>)>;

    fn feature(&self, column: &str, scope: u32) -> Option<FeatureId>;
}

/// What the columns name of the features and the parameters that the records
/// state.
pub(crate) struct StatedTargets<'a> {
    pub(crate) targets: ConfigurationTargets<'a>,
    pub(crate) parameters: &'a HashMap<&'a ParameterId, &'a Parameter>,
    pub(crate) features: &'a HashSet<&'a FeatureId>,
}

impl ColumnRecords for StatedTargets<'_> {
    fn parameter(
        &self,
        _column: &str,
        target: &ColumnTarget,
    ) -> Option<(ParameterId, Option<Quantity>)> {
        let id = crate::record_ids::neutral_parameter_id(self.targets.parameter(target)?);
        let parameter = self.parameters.get(&id)?;
        Some((id, parameter.quantity().map(|(quantity, _)| quantity)))
    }

    fn feature(&self, _column: &str, scope: u32) -> Option<FeatureId> {
        let id = crate::record_ids::neutral_feature_id(self.targets.scope(scope)?);
        self.features.contains(&id).then_some(id)
    }
}

/// A row of a configuration table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) id: ConfigurationId,
    /// The id of the document that holds the table.
    pub(crate) document: String,
    pub(crate) ordinal: u32,
    pub(crate) active: bool,
    pub(crate) name: Option<String>,
    pub(crate) properties: BTreeMap<NonBlankString, String>,
    pub(crate) parameters: BTreeMap<ParameterId, ParameterCell>,
    /// Whether the row computes each feature that it toggles.
    pub(crate) features: BTreeMap<FeatureId, bool>,
}

/// The expression and the value that a row gives a parameter.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParameterCell {
    pub(crate) expression: String,
    pub(crate) value: Option<CellValue>,
}

/// The value of a parameter: a length in mm, an angle in rad, a number
/// without a unit, or a value that is no number.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum CellValue {
    Length(Length),
    Angle(Angle),
    Real(FiniteReal),
    Integer(i64),
    Boolean(bool),
    String(String),
}

impl CellValue {
    /// The number `value` of `quantity`, in mm, in rad, or without a unit.
    fn of(quantity: Quantity, value: FiniteReal) -> Option<Self> {
        match quantity {
            Quantity::LENGTH => Length::new(value.get()).map(Self::Length),
            Quantity::ANGLE => Angle::new(value.get()).map(Self::Angle),
            _ => Some(Self::Real(value)),
        }
    }

    /// The number of a length, an angle or a real, with its quantity.
    pub(crate) fn number(&self) -> Option<Value> {
        let (value, quantity) = match self {
            Self::Length(value) => (FiniteReal::new(value.get())?, Quantity::LENGTH),
            Self::Angle(value) => (FiniteReal::new(value.get())?, Quantity::ANGLE),
            Self::Real(value) => (*value, Quantity::REAL),
            Self::Integer(_) | Self::Boolean(_) | Self::String(_) => return None,
        };
        Some(Value::Number { value, quantity })
    }

    /// `value` of a design parameter of `kind`. A value of no stated kind has
    /// none.
    pub(crate) fn stated(value: &ParameterValue, kind: Option<&ValueKind>) -> Option<Self> {
        let kind = kind?;
        match value {
            ParameterValue::Number(number) => [Quantity::LENGTH, Quantity::ANGLE, Quantity::REAL]
                .into_iter()
                .find(|quantity| *kind == ValueKind::Quantity(*quantity))
                .and_then(|quantity| Self::of(quantity, *number)),
            ParameterValue::Integer(integer) if *kind == ValueKind::Integer => {
                Some(Self::Integer(*integer))
            }
            ParameterValue::Boolean(flag) if *kind == ValueKind::Boolean => {
                Some(Self::Boolean(*flag))
            }
            ParameterValue::Text(text) if *kind == ValueKind::Text => {
                Some(Self::String(text.clone()))
            }
            _ => None,
        }
    }

    /// The value as a design parameter states it.
    pub(crate) fn design(&self) -> Option<ParameterValue> {
        match self {
            Self::Length(length) => FiniteReal::new(length.get()).map(ParameterValue::Number),
            Self::Angle(angle) => FiniteReal::new(angle.get()).map(ParameterValue::Number),
            Self::Real(real) => Some(ParameterValue::Number(*real)),
            Self::Integer(integer) => Some(ParameterValue::Integer(*integer)),
            Self::Boolean(flag) => Some(ParameterValue::Boolean(*flag)),
            Self::String(text) => Some(ParameterValue::Text(text.clone())),
        }
    }

    /// The quantity of the value, where it is a number.
    pub(crate) fn quantity(&self) -> Option<Quantity> {
        match self {
            Self::Length(_) => Some(Quantity::LENGTH),
            Self::Angle(_) => Some(Quantity::ANGLE),
            Self::Real(_) => Some(Quantity::REAL),
            Self::Integer(_) | Self::Boolean(_) | Self::String(_) => None,
        }
    }

    /// The value of the same quantity whose number in database units is
    /// `evaluated`.
    pub(crate) fn evaluated(&self, evaluated: FiniteReal) -> Option<Self> {
        Self::of(
            self.quantity()?,
            match self {
                Self::Length(_) => FiniteReal::new(evaluated.get() * DESIGN_LENGTH_TO_MILLIMETRE)?,
                _ => evaluated,
            },
        )
    }
}

/// A parameter in a row that has no cell for it.
#[derive(Debug, Clone, Default)]
pub(crate) struct OwnParameter {
    pub(crate) name: String,
    pub(crate) cell: ParameterCell,
}

/// A feature in a row that has no cell for it.
#[derive(Debug, Clone, Default)]
pub(crate) struct OwnFeature {
    pub(crate) name: Option<String>,
    pub(crate) suppressed: Option<bool>,
}

impl OwnFeature {
    pub(crate) fn computed(&self) -> bool {
        self.suppressed != Some(true)
    }
}

/// The one table whose rows the configurations state, the only
/// table of `native` that holds rows, with the position of its document.
fn projected_table<'a>(
    native: &[&'a DesignConfiguration],
) -> Result<Option<(usize, &'a ConfigurationTable)>, CodecError> {
    let mut populated = native
        .iter()
        .copied()
        .enumerate()
        .flat_map(|(index, document)| {
            document
                .tables()
                .iter()
                .filter(|table| !table.rows.is_empty())
                .map(move |table| (index, table))
        });
    let first = populated.next();
    if populated.next().is_some() {
        return Err(CodecError::NotImplemented(
            "independent nonempty F3D configuration tables have no shared authored order".into(),
        ));
    }
    Ok(first)
}

/// The table at `table`, the position of a document of `documents` and of
/// the table in the document's `tables` array, with the position of its
/// document.
pub(crate) fn table_at(
    documents: &[DesignConfiguration],
    table: Option<(usize, usize)>,
) -> Option<(usize, &ConfigurationTable)> {
    let (document, position) = table?;
    let table = documents
        .get(document)?
        .tables()
        .iter()
        .find(|candidate| candidate.position == position)?;
    Some((document, table))
}

/// The configurations of configuration documents, and the table whose rows
/// state them.
#[derive(Debug, Default, Clone)]
pub(crate) struct TableRows {
    /// The position of the table's document, and of the table in the
    /// document's `tables` array.
    pub(crate) table: Option<(usize, usize)>,
    pub(crate) configurations: Vec<Configuration>,
}

/// Read the rows of the one populated table. Rule documents remain native
/// because a rule is a selector, not a model variant.
pub(crate) fn read(
    native: &[&DesignConfiguration],
    targets: &impl ColumnRecords,
) -> Result<TableRows, CodecError> {
    let mut configurations = Vec::new();
    let table = projected_table(native)?;
    if let Some((index, table)) = table {
        let document = native[index];
        let active_row = document
            .active_row()
            .filter(|row| row.table_id == table.id)
            .map(|row| row.row_id.as_str());
        for (ordinal, row) in table.rows.iter().enumerate() {
            let ordinal = u32::try_from(ordinal).map_err(|_| {
                CodecError::Malformed("F3D configuration ordinal exceeds u32".into())
            })?;
            let active = active_row == Some(row.id.as_str());
            configurations.push(read_row(document, row, ordinal, active, targets)?);
        }
    }
    for (rule, payload) in native.iter().filter_map(|rule| Some((rule, rule.rule()?))) {
        let Some(condition) = payload.get("when").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(target) = payload.get("activate").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let mut matches = configurations
            .iter_mut()
            .filter(|configuration| configuration.name.as_deref() == Some(target));
        let Some(configuration) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        let key = configuration_property_key("activation_rule:", rule.entry_name())?;
        configuration.properties.insert(key, condition.to_owned());
    }
    configurations.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(TableRows {
        table: table.map(|(index, table)| (index, table.position)),
        configurations,
    })
}

fn read_row(
    document: &DesignConfiguration,
    row: &ConfigurationRow,
    ordinal: u32,
    active: bool,
    targets: &impl ColumnRecords,
) -> Result<Configuration, CodecError> {
    let record = document.id();
    let (namespace, _) = crate::ids::derived(
        &record,
        cadmpeg_ir::identity_namespace!("f3d", "configuration", "variant"),
    );
    let mut configuration = Configuration {
        id: crate::ids::configuration_id(&namespace, document.entry_name(), &row.id),
        document: record,
        ordinal,
        active,
        name: Some(row.name.clone()),
        properties: BTreeMap::new(),
        parameters: BTreeMap::new(),
        features: BTreeMap::new(),
    };
    for cell in &row.cells {
        let (target, expression, evaluated) = match &cell.value {
            ConfiguredValue::Property { key, text } => {
                let key = configuration_property_key("property:", key)?;
                configuration.properties.insert(key, text.clone());
                continue;
            }
            ConfiguredValue::Feature {
                record_index,
                computed,
            } => {
                match targets.feature(&cell.column_id, *record_index) {
                    Some(feature) => {
                        configuration.features.insert(feature, *computed);
                    }
                    None => {
                        let key = configuration_property_key("suppressed:", &cell.column_id)?;
                        configuration
                            .properties
                            .insert(key, (!computed).to_string());
                    }
                }
                continue;
            }
            ConfiguredValue::Parameter {
                record_index,
                expression,
                value,
            } => (ColumnTarget::Parameter(*record_index), expression, *value),
            ConfiguredValue::OwnedParameter {
                owner_record_index,
                expression,
                value,
            } => (
                ColumnTarget::OwnedParameter(*owner_record_index),
                expression,
                *value,
            ),
        };
        match targets.parameter(&cell.column_id, &target) {
            Some((parameter, quantity)) => {
                let value = match quantity {
                    Some(Quantity::LENGTH) => {
                        FiniteReal::new(evaluated.get() * DESIGN_LENGTH_TO_MILLIMETRE)
                    }
                    Some(_) => Some(evaluated),
                    None => None,
                };
                let cell = ParameterCell {
                    expression: expression.clone(),
                    value: quantity
                        .zip(value)
                        .and_then(|(quantity, value)| CellValue::of(quantity, value)),
                };
                configuration.parameters.insert(parameter, cell);
            }
            None => {
                let key = configuration_property_key("parameter:", &cell.column_id)?;
                configuration.properties.insert(key, expression.clone());
            }
        }
    }
    Ok(configuration)
}

/// State on each scope the suppression that the active row supplies: the row
/// supplies the state of a feature whose records do not decide it and which is
/// not of `producers` (f3d.md §1.2). Returns these states by feature.
pub(crate) fn configure(
    native: &mut crate::native::F3dNative,
    producers: &HashSet<cadmpeg_ir::design::ids::FeatureId>,
) -> BTreeMap<cadmpeg_ir::design::ids::FeatureId, bool> {
    let mut configured = BTreeMap::new();
    let documents = native.design_configurations.iter().collect::<Vec<_>>();
    let Ok(Some((document, table))) = projected_table(&documents) else {
        return configured;
    };
    let active = documents[document]
        .active_row()
        .filter(|row| row.table_id == table.id);
    let cells = table
        .rows
        .iter()
        .filter(|row| active.is_some_and(|active| active.row_id == row.id))
        .flat_map(|row| &row.cells);
    for cell in cells {
        let ConfiguredValue::Feature {
            record_index,
            computed,
        } = cell.value
        else {
            continue;
        };
        let Some(scope) = unique(
            native
                .design_parameter_scopes
                .iter_mut()
                .filter(|scope| scope.record_index == record_index),
            |scope| crate::record_ids::neutral_feature_id(scope),
        ) else {
            continue;
        };
        let feature = crate::record_ids::neutral_feature_id(scope);
        if scope.stated_suppression().is_none() && !producers.contains(&feature) {
            scope.configured_suppression = Some(!computed);
            configured.insert(feature, !computed);
        }
    }
    configured
}

pub(crate) fn unresolved_configuration_member_count(native: &[DesignConfiguration]) -> usize {
    native
        .iter()
        .map(DesignConfiguration::unknown_member_count)
        .sum()
}

#[cfg(test)]
mod tests;
