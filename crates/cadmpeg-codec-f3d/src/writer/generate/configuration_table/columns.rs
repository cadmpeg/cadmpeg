// SPDX-License-Identifier: Apache-2.0
//! The design parameters and features that the columns of a configuration
//! table name through the stored records of the Design stream (f3d.md §1.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::scalar::FiniteReal;

use super::{DestinationParameters, Destinations};
use crate::design::configurations::{
    read, CellValue, ColumnRecords, ConfigurationTargets, OwnFeature, OwnParameter, ParameterCell,
    TableRows,
};
use crate::design::decode::record::is_fatal;
use crate::design_v11::configurations::rebase::Rebased;
use crate::design_v11::parameters::formula::Vocabulary;
use crate::native::F3dNative;
use crate::records::configuration::table::{ColumnTarget, ConfigurationColumn};
use crate::records::configuration::DesignConfiguration;
use crate::records::parameters::{DesignParameter as Record, DesignParameterOwner};
use crate::writer::generate::design::parameters::printed_expression;
use crate::writer::generate::renames::Renames;
use crate::writer::patch::parameters::Written;
use crate::writer::primitives::Bases;

/// The stored records that table columns name, the design parameter or
/// feature of each, and the state that a row resolves where it has no cell.
pub(in crate::writer) struct Columns<'a> {
    pub(super) records: ConfigurationTargets<'a>,
    parameters: BTreeMap<&'a str, ParameterId>,
    features: BTreeMap<&'a str, FeatureId>,
    /// The design parameters, each with the expression and value the write
    /// states for it.
    pub(super) own: BTreeMap<ParameterId, OwnParameter>,
    /// The state of each design feature.
    pub(super) history: BTreeMap<FeatureId, OwnFeature>,
}

/// The design parameter or feature that each column of a table names, by
/// column id.
#[derive(Default)]
pub(super) struct Bindings {
    pub(super) parameters: BTreeMap<String, ParameterId>,
    pub(super) features: BTreeMap<String, FeatureId>,
}

impl<'a> Columns<'a> {
    /// The records of `native` with the parameters and features of `design`
    /// that they store.
    pub(in crate::writer) fn new(native: &'a F3dNative, design: &Design) -> Self {
        let mut columns = Self::linked(
            ConfigurationTargets {
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                scopes: &native.design_parameter_scopes,
                document: None,
            },
            own(design),
            history(design),
        );
        columns.state(design);
        columns
    }

    /// `records` with the parameters of `own` and the features of `history`
    /// that they store. Each of both has its id and its `native_ref`.
    pub(crate) fn linked(
        records: ConfigurationTargets<'a>,
        own: Vec<(ParameterId, Option<&str>, OwnParameter)>,
        history: Vec<(FeatureId, Option<&str>, OwnFeature)>,
    ) -> Self {
        let parameters = linked(
            records.parameters.iter().map(|record| {
                (
                    record.id.as_str(),
                    crate::record_ids::neutral_parameter_id(record),
                )
            }),
            own.iter().map(|(id, record, _)| (id, *record)),
        );
        let features = linked(
            records.scopes.iter().map(|scope| {
                (
                    scope.id.as_str(),
                    crate::record_ids::neutral_feature_id(scope),
                )
            }),
            history.iter().map(|(id, record, _)| (id, *record)),
        );
        Self {
            records,
            parameters,
            features,
            own: own.into_iter().map(|(id, _, own)| (id, own)).collect(),
            history: history.into_iter().map(|(id, _, own)| (id, own)).collect(),
        }
    }

    /// Give each parameter the name and the expression of its stored record
    /// where the design states that expression, else the design's own
    /// expression printed with the names of the stored records.
    fn state(&mut self, design: &Design) {
        let mut stored = BTreeMap::new();
        for record in self.records.parameters {
            if let Some(id) = self.parameters.get(record.id.as_str()) {
                stored.entry(id).or_insert(record);
            }
        }
        let mut vocabulary = Vocabulary::default();
        let names = design
            .parameters
            .iter()
            .filter_map(|parameter| {
                let name = match stored.get(&parameter.id) {
                    Some(record) => {
                        vocabulary.insert(record.name(), parameter);
                        record.name()
                    }
                    None => parameter.name.as_ref()?.as_str(),
                };
                Some((&parameter.id, name))
            })
            .collect::<BTreeMap<_, _>>();
        for parameter in &design.parameters {
            let Some(own) = self.own.get_mut(&parameter.id) else {
                continue;
            };
            if let Some(name) = names.get(&parameter.id) {
                (*name).clone_into(&mut own.name);
            }
            let text = stored
                .get(&parameter.id)
                .filter(|record| {
                    matches!(parameter.definition, ParameterDefinition::Driven)
                        || parameter.definition
                            == ParameterDefinition::Expression(
                                vocabulary.expression(record.expression(), parameter),
                            )
                })
                .map(|record| record.expression().to_owned());
            own.cell.expression = text
                .or_else(|| printed_expression(&parameter.definition, &|id| names.get(id).copied()))
                .unwrap_or_default();
        }
    }

    /// Take the expression and value that `rebased` gives a parameter.
    pub(in crate::writer) fn rebase(&mut self, rebased: &Rebased) {
        rebased.apply(&mut self.own);
    }

    /// Take the expression and value of each written parameter record.
    pub(in crate::writer::generate) fn place(&mut self, destinations: &DestinationParameters<'_>) {
        for (id, own) in &mut self.own {
            let Some(destination) = destinations.get(id) else {
                continue;
            };
            let cell = &mut own.cell;
            destination.expression.clone_into(&mut cell.expression);
            let value = cell
                .value
                .as_ref()
                .zip(FiniteReal::new(destination.evaluated))
                .and_then(|(own, evaluated)| own.evaluated(evaluated));
            if value.is_some() {
                cell.value = value;
            }
        }
    }

    /// Take the expression and value that a patch has `written` into a
    /// parameter record.
    pub(in crate::writer) fn restate(&mut self, written: &BTreeMap<ParameterId, Written>) {
        for (id, own) in &mut self.own {
            let Some(written) = written.get(id) else {
                continue;
            };
            if let Some(expression) = &written.expression {
                own.cell.expression.clone_from(expression);
            }
            if let Some(value) = &written.value {
                own.cell.value = Some(value.clone());
            }
        }
    }

    pub(super) fn bases(&self) -> Bases<'_> {
        Bases {
            features: &self.history,
            parameters: &self.own,
        }
    }

    /// The design parameter whose stored record `target` names.
    pub(super) fn parameter(&self, target: &ColumnTarget) -> Option<&ParameterId> {
        self.parameters
            .get(self.records.parameter(target)?.id.as_str())
    }

    pub(super) fn renames<'d>(
        &'d self,
        destinations: &'d DestinationParameters<'_>,
    ) -> Renames<'d> {
        Renames::new(self.records.parameters, |record| {
            let id = self.parameters.get(record.id.as_str())?;
            Some(destinations.get(id)?.name)
        })
    }

    /// The stored record of the design parameter `id`.
    pub(super) fn record(&self, id: &ParameterId) -> Option<&'a Record> {
        self.records.parameters.iter().find(|record| {
            self.parameters
                .get(record.id.as_str())
                .is_some_and(|linked| linked == id)
        })
    }

    /// The design feature whose scope record is `record`.
    pub(super) fn feature(&self, record: u32) -> Option<&FeatureId> {
        self.features.get(self.records.scope(record)?.id.as_str())
    }

    /// The suppression of each design feature whose stored scope holds one.
    pub(super) fn suppressions(&self) -> BTreeMap<&FeatureId, bool> {
        self.records
            .scopes
            .iter()
            .filter_map(|scope| {
                Some((
                    self.feature(scope.record_index)?,
                    scope.stored_suppression()?,
                ))
            })
            .collect()
    }

    /// The target of a column that names the parameter `id`: the owner
    /// record of its stored record, else that record (f3d.md §1.2). `None`
    /// where the target names another parameter.
    pub(super) fn parameter_column(&self, id: &ParameterId) -> Option<ColumnTarget> {
        let record = self.record(id)?;
        let stream = crate::ids::native_stream(&record.id);
        let mut owners = self.records.owners.iter().filter(|owner| {
            owner.parameter_record_index() == record.record_index
                && crate::ids::native_stream(owner.id()) == stream
        });
        let target = owners.next().map_or(
            ColumnTarget::Parameter(record.record_index),
            |owner: &DesignParameterOwner| ColumnTarget::OwnedParameter(owner.record_index()),
        );
        (owners.next().is_none() && self.parameter(&target) == Some(id)).then_some(target)
    }

    /// The target of a column that names the feature `id`: its scope record.
    /// `None` where the target names another feature.
    pub(super) fn feature_column(&self, id: &FeatureId) -> Option<ColumnTarget> {
        let scope = self.records.scopes.iter().find(|scope| {
            self.features
                .get(scope.id.as_str())
                .is_some_and(|linked| linked == id)
        })?;
        (self.feature(scope.record_index) == Some(id))
            .then_some(ColumnTarget::Feature(scope.record_index))
    }

    /// The value of parameter `id` whose evaluation in database units is
    /// `evaluated`, typed as the parameter's own value.
    pub(super) fn parameter_value(
        &self,
        id: &ParameterId,
        evaluated: FiniteReal,
    ) -> Option<CellValue> {
        self.own.get(id)?.cell.value.as_ref()?.evaluated(evaluated)
    }

    /// The bindings of the stored `columns`.
    pub(super) fn bindings(&self, columns: &[ConfigurationColumn]) -> Bindings {
        let mut bindings = Bindings::default();
        for column in columns {
            match column.target {
                ColumnTarget::Parameter(_) | ColumnTarget::OwnedParameter(_) => {
                    if let Some(id) = self.parameter(&column.target) {
                        bindings.parameters.insert(column.id.clone(), id.clone());
                    }
                }
                ColumnTarget::Feature(record) => {
                    if let Some(id) = self.feature(record) {
                        bindings.features.insert(column.id.clone(), id.clone());
                    }
                }
                ColumnTarget::Property(_) => {}
            }
        }
        bindings
    }

    /// The rows of the configuration tables `documents`, as the decoder
    /// reads them. Rows that do not read are no rows and no table.
    pub(in crate::writer) fn decoded(
        &self,
        documents: &[DesignConfiguration],
    ) -> Result<TableRows, CodecError> {
        self.projection(documents, &Bindings::default(), None)
    }

    /// The rows of `documents`, whose columns name what `bindings` binds them
    /// to, as they read back from a stream that holds the records of
    /// `written`; the stored records where it is `None`.
    pub(super) fn projection(
        &self,
        documents: &[DesignConfiguration],
        bindings: &Bindings,
        written: Option<&Destinations<'_>>,
    ) -> Result<TableRows, CodecError> {
        match read(
            &documents.iter().collect::<Vec<_>>(),
            &Bound {
                columns: self,
                bindings,
                written,
            },
        ) {
            Ok(projection) => Ok(projection),
            Err(error) if is_fatal(&error) => Err(error),
            Err(_) => Ok(TableRows::default()),
        }
    }
}

struct Bound<'c, 'a> {
    columns: &'c Columns<'a>,
    bindings: &'c Bindings,
    written: Option<&'c Destinations<'c>>,
}

impl ColumnRecords for Bound<'_, '_> {
    fn parameter(
        &self,
        column: &str,
        target: &ColumnTarget,
    ) -> Option<(ParameterId, Option<Quantity>)> {
        let id = self
            .bindings
            .parameters
            .get(column)
            .or_else(|| self.columns.parameter(target))
            .filter(|id| {
                self.written
                    .is_none_or(|written| written.parameters.contains_key(id))
            })?;
        let own = self.columns.own.get(id)?;
        let quantity = own.cell.value.as_ref().and_then(CellValue::quantity);
        Some((id.clone(), quantity))
    }

    fn feature(&self, column: &str, scope: u32) -> Option<FeatureId> {
        let id = self
            .bindings
            .features
            .get(column)
            .or_else(|| self.columns.feature(scope))
            .filter(|id| {
                self.written.is_none_or(|written| {
                    written
                        .features
                        .as_ref()
                        .is_some_and(|features| features.contains_key(id))
                })
            })?;
        self.columns.history.contains_key(id).then(|| id.clone())
    }
}

/// The design record of each stored record, keyed by stored record id: the
/// one of the id the decoder gives it, else the first whose `native_ref`
/// names it and that no other stored record holds. `records` pairs each
/// stored record's id with that design id, and `design` each design record's
/// id with its `native_ref`.
pub(in crate::writer::generate) fn linked<'r, 'd, Id: Clone + Ord + 'd>(
    records: impl Iterator<Item = (&'r str, Id)>,
    design: impl Iterator<Item = (&'d Id, Option<&'d str>)> + Clone,
) -> BTreeMap<&'r str, Id> {
    let ids = design.clone().map(|(id, _)| id).collect::<BTreeSet<_>>();
    let (mut linked, unmatched): (BTreeMap<_, _>, Vec<_>) = records.fold(
        Default::default(),
        |(mut linked, mut unmatched), (record, id)| {
            if ids.contains(&id) {
                linked.insert(record, id);
            } else {
                unmatched.push(record);
            }
            (linked, unmatched)
        },
    );
    let held = linked.values().cloned().collect::<BTreeSet<_>>();
    let mut references = BTreeMap::new();
    for (id, reference) in design.filter(|(id, _)| !held.contains(id)) {
        if let Some(reference) = reference {
            references.entry(reference).or_insert(id);
        }
    }
    linked.extend(
        unmatched
            .into_iter()
            .filter_map(|record| Some((record, (*references.get(record)?).clone()))),
    );
    linked
}

/// The id, the stored record and the value of each parameter of `design`.
fn own(design: &Design) -> Vec<(ParameterId, Option<&str>, OwnParameter)> {
    design
        .parameters
        .iter()
        .map(|parameter| {
            let value = parameter
                .value
                .as_ref()
                .and_then(|value| CellValue::stated(value, parameter.kind.as_ref()));
            let own = OwnParameter {
                cell: ParameterCell {
                    value,
                    ..ParameterCell::default()
                },
                ..OwnParameter::default()
            };
            (
                parameter.id.clone(),
                parameter
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str),
                own,
            )
        })
        .collect()
}

/// The id, the stored record and the state of each feature of `design`. A
/// state that a parameter drives is none the design states.
fn history(design: &Design) -> Vec<(FeatureId, Option<&str>, OwnFeature)> {
    design
        .features
        .iter()
        .map(|feature| {
            let own = OwnFeature {
                name: feature.name.clone(),
                suppressed: match feature.suppressed {
                    Some(Dimension::Literal(suppressed)) => Some(suppressed),
                    Some(Dimension::Parameter(_) | Dimension::Negated(_)) | None => None,
                },
            };
            (
                feature.id.clone(),
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str),
                own,
            )
        })
        .collect()
}
