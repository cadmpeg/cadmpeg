// SPDX-License-Identifier: Apache-2.0
//! The design parameters and features that the columns of a configuration
//! table name through the stored records of the Design stream (f3d.md §1.2).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::parameters::{DesignParameter as Own, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
};
use cadmpeg_ir::scalar::FiniteReal;

use super::{DestinationParameters, Destinations};
use crate::design::configurations::{
    project, typed_value, value_quantity, ArenaRecords, ColumnRecords, ConfigurationTargets,
    Projection,
};
use crate::design::decode::record::is_fatal;
use crate::design_v11::configurations::legacy_value;
use crate::design_v11::configurations::rebase::Rebased;
use crate::native::F3dNative;
use crate::records::configuration::table::{ColumnTarget, ConfigurationColumn};
use crate::records::configuration::DesignConfiguration;
use crate::records::parameters::{DesignParameter as Record, DesignParameterOwner};
use crate::writer::generate::design::parameters::printed_expression;
use crate::writer::patch::parameters::Written;
use crate::writer::primitives::{bases, Bases};

/// The stored records that table columns name, the design parameter or
/// feature of each, and the state that a row resolves where it has no cell.
pub(in crate::writer) struct Columns<'a> {
    pub(super) records: ConfigurationTargets<'a>,
    parameters: BTreeMap<&'a str, ParameterId>,
    features: BTreeMap<&'a str, FeatureId>,
    /// The design parameters, each with the expression and value the write
    /// states for it.
    pub(super) own: Vec<Own>,
    /// The state of each design feature.
    pub(super) history: Vec<Feature>,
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
    /// that they store.
    pub(crate) fn linked(
        records: ConfigurationTargets<'a>,
        own: Vec<Own>,
        history: Vec<Feature>,
    ) -> Self {
        let parameters = linked(
            records
                .parameters
                .iter()
                .map(|record| (record.id.as_str(), crate::ids::neutral_parameter_id(record))),
            own.iter()
                .map(|parameter| (&parameter.id, parameter.native_ref.as_deref())),
        );
        let features = linked(
            records
                .scopes
                .iter()
                .map(|scope| (scope.id.as_str(), crate::ids::neutral_feature_id(scope))),
            history
                .iter()
                .map(|feature| (&feature.id, feature.native_ref.as_deref())),
        );
        Self {
            records,
            parameters,
            features,
            own,
            history,
        }
    }

    /// Give each parameter the name and the expression of its stored record
    /// where the design states that expression, else the design's own
    /// expression printed with the names of the stored records.
    fn state(&mut self, design: &Design) {
        let mut stored = BTreeMap::new();
        let mut vocabularies = BTreeMap::<Option<&str>, HashMap<&str, &ParameterId>>::new();
        for record in self.records.parameters {
            if let Some(id) = self.parameters.get(record.id.as_str()) {
                stored.entry(id).or_insert(record);
                vocabularies
                    .entry(crate::ids::native_stream(&record.id))
                    .or_default()
                    .insert(record.name(), id);
            }
        }
        let names = design
            .parameters
            .iter()
            .filter_map(|parameter| {
                let name = match stored.get(&parameter.id) {
                    Some(record) => record.name(),
                    None => parameter.name.as_ref()?.as_str(),
                };
                Some((&parameter.id, name))
            })
            .collect::<BTreeMap<_, _>>();
        for (own, parameter) in self.own.iter_mut().zip(&design.parameters) {
            if let Some(name) = names.get(&parameter.id) {
                (*name).clone_into(&mut own.name);
            }
            let text = stored
                .get(&parameter.id)
                .filter(|record| {
                    matches!(parameter.definition, ParameterDefinition::Driven)
                        || vocabularies
                            .get(&crate::ids::native_stream(&record.id))
                            .is_some_and(|vocabulary| {
                                parameter.definition
                                    == ParameterDefinition::Expression(
                                        crate::design_v11::parameters::expression(
                                            record.expression(),
                                            parameter.kind.as_ref(),
                                            vocabulary,
                                        ),
                                    )
                            })
                })
                .map(|record| record.expression().to_owned());
            own.expression = text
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
        for own in &mut self.own {
            let Some(destination) = destinations.get(&own.id) else {
                continue;
            };
            destination.expression.clone_into(&mut own.expression);
            let value = own
                .value
                .as_ref()
                .zip(FiniteReal::new(destination.evaluated))
                .and_then(|(own, evaluated)| typed_value(own, evaluated));
            if value.is_some() {
                own.value = value;
            }
        }
    }

    /// Take the expression and value that a patch has `written` into a
    /// parameter record.
    pub(in crate::writer) fn restate(&mut self, written: &BTreeMap<ParameterId, Written>) {
        for own in &mut self.own {
            let Some(written) = written.get(&own.id) else {
                continue;
            };
            if let Some(expression) = &written.expression {
                own.expression.clone_from(expression);
            }
            if let Some(value) = &written.value {
                own.value = Some(value.clone());
            }
        }
    }

    pub(super) fn bases(&self) -> Bases<'_> {
        bases(&self.history, &self.own)
    }

    /// The design parameter whose stored record `target` names.
    pub(super) fn parameter(&self, target: &ColumnTarget) -> Option<&ParameterId> {
        self.parameters
            .get(self.records.parameter(target)?.id.as_str())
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
    ) -> Option<ParameterValue> {
        let own = self.own.iter().find(|own| own.id == *id)?;
        typed_value(own.value.as_ref()?, evaluated)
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
    /// projects them. A projection the decoder recovers from holds no row
    /// and no table.
    pub(in crate::writer) fn decoded(
        &self,
        documents: &[DesignConfiguration],
    ) -> Result<Projection, CodecError> {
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
    ) -> Result<Projection, CodecError> {
        match project(
            documents,
            &Bound {
                columns: self,
                bindings,
                written,
            },
        ) {
            Ok(projection) => Ok(projection),
            Err(error) if is_fatal(&error) => Err(error),
            Err(_) => Ok(Projection::default()),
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
        let own = self.columns.own.iter().find(|own| own.id == *id)?;
        Some((id.clone(), own.value.as_ref().and_then(value_quantity)))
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
        self.held(id).map(|feature| feature.id.clone())
    }
}

impl ArenaRecords for Bound<'_, '_> {
    fn held(&self, id: &FeatureId) -> Option<&Feature> {
        self.columns
            .history
            .iter()
            .find(|feature| feature.id == *id)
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

/// Each parameter of `design`, in the form the rows compare, with no
/// expression.
fn own(design: &Design) -> Vec<Own> {
    design
        .parameters
        .iter()
        .map(|parameter| Own {
            product_definition: None,
            id: parameter.id.clone(),
            owner: None,
            ordinal: 0,
            name: String::new(),
            expression: String::new(),
            display: None,
            value: parameter
                .value
                .as_ref()
                .and_then(|value| legacy_value(value, parameter.kind.as_ref())),
            dependencies: DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: parameter.native_ref.as_ref().map(ToString::to_string),
        })
        .collect()
}

/// Each feature of `design`, in the form the rows compare. A state that a
/// parameter drives is none the design states.
fn history(design: &Design) -> Vec<Feature> {
    design
        .features
        .iter()
        .map(|feature| Feature {
            product_definition: None,
            id: feature.id.clone(),
            ordinal: 0,
            name: feature.name.clone(),
            suppressed: match feature.suppressed {
                Some(Dimension::Literal(suppressed)) => Some(suppressed),
                Some(Dimension::Parameter(_) | Dimension::Negated(_)) | None => None,
            },
            dependencies: DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(
                FeatureOperation::Native {
                    kind: "Generated".into(),
                    parameters: BTreeMap::new(),
                },
            )),
            native_ref: feature.native_ref.as_ref().map(ToString::to_string),
        })
        .collect()
}
