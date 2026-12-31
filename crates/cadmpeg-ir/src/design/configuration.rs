// SPDX-License-Identifier: Apache-2.0
//! Configurations, arrangements, and publications.
//!
//! A configuration's value for a parameter, feature state, occurrence state,
//! or material is its own where it states one, else its parent's resolved
//! value, else the base's. An arrangement is a named set of overrides that
//! the user activates independently of a configuration. A publication is a
//! named entry point into a scope.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::dimension::RefTarget;
use super::expr::{print, Expression, Neutral};
use super::feature::FeatureDefinition;
use super::ids::{ArrangementId, ParameterProgramId, PublicationId};
use super::ops::body::TransformStep;
use super::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use super::program::{ParameterProgram, ProgramBody, Statement};
use super::refs::ConfigurationRef;
use super::selection::{OccurrencePath, Picked, SetSelection};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};
use crate::design::nested_override::{NestedOverride, RepresentationRef};
use crate::ids::{AppearanceId, Identity, OccurrenceId, PhysicalMaterialId, ProductDefinitionId};
use crate::scalar::Fraction;
use crate::transform::Transform;

/// A configuration of a scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct DesignConfiguration {
    /// The configuration's identity.
    pub id: ConfigurationId,
    /// The product definition whose scope holds the configuration.
    pub scope: ProductDefinitionId,
    /// The configuration's name. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// The configuration's place, from 0, in the one list where the source
    /// lists the configurations of its scope. It orders display only. `None`
    /// where the source lists none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<u32>,
    /// The configuration a derived configuration inherits from.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parent"
    )]
    pub parent: Option<ConfigurationId>,
    /// The configuration's free text about itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_comment"
    )]
    pub comment: Option<String>,
    /// The configuration's own values.
    pub overrides: Overrides,
    /// The arrangements the configuration puts in force, each in place of the
    /// arrangement of its kind that its parent or the base names.
    #[serde(with = "cadmpeg_core::distinct_keys::set")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<ArrangementId>"))]
    pub active_arrangements: BTreeSet<ArrangementId>,
    /// The materials that override the base material in this configuration.
    pub materials: Vec<MaterialOverride>,
    /// Marks a configuration a record or value of which the document does not
    /// state (§5.11).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// The configuration's native record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(DesignConfiguration, DesignConfiguration, id);

/// Whether any arrangement in `held` replaces `arrangement`.
#[must_use]
pub fn replaced(held: &[&Arrangement], arrangement: &Arrangement) -> bool {
    held.iter().any(|existing| existing.replaces(arrangement))
}

/// Collects the arrangements in force from `chain` followed by `base`, keeping
/// each arrangement not replaced by an earlier one.
pub fn active_arrangements<'a>(
    chain: impl IntoIterator<Item = &'a DesignConfiguration>,
    base: Option<&'a BTreeSet<ArrangementId>>,
    lookup: impl Fn(&ArrangementId) -> Option<&'a Arrangement>,
) -> Vec<&'a Arrangement> {
    let mut in_force: Vec<&Arrangement> = Vec::new();
    for named in chain
        .into_iter()
        .map(|level| &level.active_arrangements)
        .chain(base)
    {
        for id in named {
            let Some(arrangement) = lookup(id) else {
                continue;
            };
            if !replaced(&in_force, arrangement) {
                in_force.push(arrangement);
            }
        }
    }
    in_force
}

impl DesignConfiguration {
    pub(crate) fn states_nothing(&self) -> bool {
        self.overrides == Overrides::default()
            && self.active_arrangements.is_empty()
            && self.materials.is_empty()
    }

    /// The configuration and those it inherits from through `parent`. `held`
    /// gives the configuration of an id.
    pub fn chain<'a>(
        &'a self,
        held: impl Fn(&ConfigurationId) -> Option<&'a Self>,
    ) -> ConfigurationChain<'a> {
        let mut levels = vec![self];
        let mut seen = HashSet::new();
        let mut last = self;
        let end = loop {
            let Some(parent) = &last.parent else {
                break ChainEnd::Base;
            };
            seen.insert(&last.id);
            if seen.contains(parent) {
                break ChainEnd::Cycle(parent);
            }
            let Some(next) = held(parent) else {
                break ChainEnd::Missing(parent);
            };
            levels.push(next);
            last = next;
        };
        ConfigurationChain {
            levels,
            ..ConfigurationChain::new(end)
        }
    }
}

/// A configuration and those it inherits from (§5.11, Resolution).
#[derive(Debug, Clone, cadmpeg_derive::New)]
pub struct ConfigurationChain<'a> {
    /// The configuration, then its parent, and so on.
    pub levels: Vec<&'a DesignConfiguration>,
    /// Why the chain has no further level.
    pub end: ChainEnd<'a>,
}

/// The end of a [`ConfigurationChain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainEnd<'a> {
    /// The last level names no parent.
    Base,
    /// The last level names a level of the chain.
    Cycle(&'a ConfigurationId),
    /// The last level names a configuration that is not held.
    Missing(&'a ConfigurationId),
}

impl<'a> ConfigurationChain<'a> {
    /// The nearest level that is marked: what resolves through it is not
    /// known.
    #[must_use]
    pub fn marked(&self) -> Option<&'a DesignConfiguration> {
        self.levels
            .iter()
            .copied()
            .find(|level| level.unstated.is_some())
    }
}

/// What the overrides that apply where a parameter is read state, beyond the
/// parameters they state (§5.13).
#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct Stated {
    pub(crate) anything: bool,
    pub(crate) occurrences: bool,
}

impl Stated {
    #[doc(hidden)]
    pub fn of(chain: &[&DesignConfiguration]) -> Self {
        Self {
            anything: !chain.iter().all(|level| level.states_nothing()),
            occurrences: chain
                .iter()
                .any(|level| !level.overrides.occurrences.is_empty()),
        }
    }
}

fn own_reads<'a>(
    record: &'a DesignParameter,
    stated: Stated,
    stating: &dyn Fn(&ParameterId) -> Option<&'a ParameterOverride>,
    program: &dyn Fn(&ParameterProgramId) -> Option<&'a ParameterProgram>,
) -> Option<Vec<ParameterId>> {
    let mut nodes = Vec::new();
    match &record.definition {
        ParameterDefinition::Driven
        | ParameterDefinition::Unset
        | ParameterDefinition::Expression(Expression::Source { .. }) => return None,
        ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => {
            nodes.push(node);
        }
        ParameterDefinition::Assigned(id) => {
            let ParameterProgram {
                body: ProgramBody::Neutral(statements),
                ..
            } = program(id)?
            else {
                return None;
            };
            let mut statements: Vec<&Statement> = statements.iter().collect();
            while let Some(statement) = statements.pop() {
                match statement {
                    Statement::Assign { value, .. } => nodes.push(&value.0),
                    Statement::If {
                        condition,
                        then,
                        otherwise,
                    } => {
                        nodes.push(&condition.0);
                        statements.extend(then.iter().chain(otherwise));
                    }
                }
            }
        }
    }
    let mut targets = Vec::new();
    for node in nodes {
        let printed = print(node).ok()?;
        if !printed.measures.is_empty() {
            return None;
        }
        for reference in printed.refs {
            if reference.through.is_some() {
                return None;
            }
            match reference.target {
                RefTarget::External { .. } if stated.occurrences => return None,
                RefTarget::External { .. } => {}
                RefTarget::Parameter(target) if stating(&target).is_some() => return None,
                RefTarget::Parameter(target) => targets.push(target),
            }
        }
    }
    Some(targets)
}

/// The caches of parameters where one set of overrides applies (§5.13): the
/// `value` of the nearest override that states the parameter, else the
/// parameter's own `value` where it holds, which is where nothing it rests on
/// can differ from the base.
///
/// An own value does not hold where the parameter's definition reads, directly or
/// through other parameters, an overridden parameter. Where the overrides
/// state anything it also does not hold where the parameter or one it reads
/// is `Driven`, is assigned by a `Source` program, or has a `Source`
/// expression; where a definition among them reads a measure or a reference
/// `through` an occurrence path; or, where they state an occurrence
/// override, an `External` reference. An `Assigned` parameter reads what its
/// `Neutral` program's conditions and assigned values read. A record that
/// does not resolve or print does not let the value hold.
///
/// The definition of each parameter is read once.
#[doc(hidden)]
pub struct ParameterCaches<'a, 'f> {
    stated: Stated,
    stating: &'f dyn Fn(&ParameterId) -> Option<&'a ParameterOverride>,
    parameter: &'f dyn Fn(&ParameterId) -> Option<&'a DesignParameter>,
    program: &'f dyn Fn(&ParameterProgramId) -> Option<&'a ParameterProgram>,
    found: HashMap<&'a ParameterId, bool>,
}

impl<'a, 'f> ParameterCaches<'a, 'f> {
    #[doc(hidden)]
    pub fn new(
        stated: Stated,
        stating: &'f dyn Fn(&ParameterId) -> Option<&'a ParameterOverride>,
        parameter: &'f dyn Fn(&ParameterId) -> Option<&'a DesignParameter>,
        program: &'f dyn Fn(&ParameterProgramId) -> Option<&'a ParameterProgram>,
    ) -> Self {
        Self {
            stated,
            stating,
            parameter,
            program,
            found: HashMap::new(),
        }
    }

    #[doc(hidden)]
    pub fn of(&mut self, record: &'a DesignParameter) -> Option<&'a ParameterValue> {
        match (self.stating)(&record.id) {
            Some(entry) => entry.value.as_ref(),
            None => record.value.as_ref().filter(|_| self.hold(&record.id)),
        }
    }

    fn hold(&mut self, id: &ParameterId) -> bool {
        let Some(record) = (self.parameter)(id) else {
            return false;
        };
        if !self.stated.anything {
            return true;
        }
        if let Some(holds) = self.found.get(&record.id) {
            return *holds;
        }
        let mut records = vec![record];
        let mut at = HashMap::from([(&record.id, 0)]);
        let mut readers: Vec<Vec<usize>> = vec![Vec::new()];
        let mut failed = Vec::new();
        let mut next = 0;
        while let Some(record) = records.get(next).copied() {
            let targets = own_reads(record, self.stated, self.stating, self.program);
            let holds = targets.is_some_and(|targets| {
                targets.iter().all(|target| {
                    let Some(read) = (self.parameter)(target) else {
                        return false;
                    };
                    if let Some(holds) = self.found.get(&read.id) {
                        return *holds;
                    }
                    let index = *at.entry(&read.id).or_insert_with(|| {
                        records.push(read);
                        readers.push(Vec::new());
                        records.len() - 1
                    });
                    readers[index].push(next);
                    true
                })
            });
            if !holds {
                failed.push(next);
            }
            next += 1;
        }
        let mut holding = vec![true; records.len()];
        while let Some(index) = failed.pop() {
            if std::mem::replace(&mut holding[index], false) {
                failed.append(&mut readers[index]);
            }
        }
        let holds = holding[0];
        self.found
            .extend(records.iter().map(|record| &record.id).zip(holding));
        holds
    }
}

/// A configuration's or an arrangement's own values.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Overrides {
    /// Parameter values, keyed by parameter.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub parameters: BTreeMap<ParameterId, ParameterOverride>,
    /// Feature states, keyed by feature.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub features: BTreeMap<FeatureId, FeatureStateOverride>,
    /// Occurrence states, keyed by occurrence owned by a definition the scope
    /// spans.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub occurrences: BTreeMap<OccurrenceId, OccurrenceOverride>,
    /// The configuration's own values of the identity fields of a definition
    /// its scope spans, keyed by definition.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub definitions: BTreeMap<ProductDefinitionId, DefinitionOverride>,
}

impl Overrides {
    /// What each of `levels`, nearest first, states for the feature (§5.11).
    pub fn feature_states<'a>(
        levels: impl Iterator<Item = &'a Self> + Clone,
        feature: &'a FeatureId,
    ) -> impl Iterator<Item = &'a FeatureStateOverride> + Clone {
        levels.filter_map(move |level| level.features.get(feature))
    }
}

/// The override of the parameter at the nearest of `levels` that states one.
#[must_use]
pub fn nearest_parameter<'a>(
    levels: impl IntoIterator<Item = &'a BTreeMap<ParameterId, ParameterOverride>>,
    parameter: &ParameterId,
) -> Option<&'a ParameterOverride> {
    levels.into_iter().find_map(|level| level.get(parameter))
}

/// The expression of the nearest of `levels` whose override of the parameter
/// states one.
#[doc(hidden)]
#[must_use]
pub fn nearest_expression<'a>(
    levels: impl IntoIterator<Item = &'a BTreeMap<ParameterId, ParameterOverride>>,
    parameter: &ParameterId,
) -> Option<&'a Expression> {
    levels
        .into_iter()
        .find_map(|level| level.get(parameter)?.expression.as_ref())
}

/// Where a parameter's cache finds the records it reads.
#[doc(hidden)]
pub trait ParameterLookup<'a> {
    fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter>;

    fn program(&self, id: &ParameterProgramId) -> Option<&'a ParameterProgram>;

    /// The cache of `record` under the parameter overrides `levels`, nearest
    /// first, where `stated` says what the levels state (§5.13).
    fn cache_over(
        &self,
        record: &'a DesignParameter,
        levels: impl Iterator<Item = &'a BTreeMap<ParameterId, ParameterOverride>> + Clone,
        stated: Stated,
    ) -> Option<&'a ParameterValue> {
        ParameterCaches::new(
            stated,
            &|target| nearest_parameter(levels.clone(), target),
            &|target| self.parameter(target),
            &|program| self.program(program),
        )
        .of(record)
    }
}

/// A configuration's own values of a definition's identity fields. A `None`
/// field leaves the resolved value, and an absent `bom_properties` key leaves
/// that property's resolved value.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct DefinitionOverride {
    /// The member's file name, where the source states it apart from the
    /// member's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_name"
    )]
    pub source_name: Option<String>,
    /// The definition's label.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_label"
    )]
    pub label: Option<String>,
    /// The definition's description.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_description"
    )]
    pub description: Option<String>,
    /// The definition's part number.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_part_number"
    )]
    pub part_number: Option<PartNumber>,
    /// The definition's summary title, where this configuration states one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_title"
    )]
    pub title: Option<String>,
    /// The definition's source-defined bill-of-materials fields; an absent key
    /// leaves the resolved value.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub bom_properties: BTreeMap<NonBlankString, String>,
}

/// A configuration's part number: a text of its own, or a rule evaluated at
/// the configuration that states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum PartNumber {
    /// A part number of the configuration's own.
    Text(String),
    /// The configuration's name.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    ConfigurationName,
    /// The name of the configuration's parent.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    ParentConfigurationName,
    /// The definition's title, else its source name.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DocumentName,
}

/// A configuration's value of one parameter. It states at least one of
/// `expression` and `value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ParameterOverride {
    /// The expression that replaces the parameter's expression in this
    /// configuration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_expression"
    )]
    pub expression: Option<Expression>,
    /// The value the source caches for this configuration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub value: Option<ParameterValue>,
}

/// A configuration's state of one feature. It states at least one of its
/// fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct FeatureStateOverride {
    /// Whether the feature is suppressed in this configuration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suppressed"
    )]
    pub suppressed: Option<bool>,
    /// The feature's definition in this configuration: a structural
    /// difference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition"
    )]
    pub definition: Option<FeatureDefinition>,
}

/// A configuration's state of one occurrence.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct OccurrenceOverride {
    /// Whether the occurrence is suppressed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suppressed"
    )]
    pub suppressed: Option<bool>,
    /// Whether the occurrence is visible.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// The content of its prototype the occurrence shows. `None` changes
    /// nothing.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_representation"
    )]
    pub representation: Option<RepresentationRef>,
    /// The occurrence's placement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<Transform>,
    /// The configuration of its prototype that the occurrence uses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationRef>,
    /// The occurrence's prototype.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_prototype"
    )]
    pub prototype: Option<ProductDefinitionId>,
    /// Whether the occurrence is grounded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_grounded"
    )]
    pub grounded: Option<bool>,
    /// Whether the occurrence is flexible.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_flexible"
    )]
    pub flexible: Option<bool>,
    /// The configuration's nested overrides of the occurrences below this
    /// one.
    pub nested: Vec<NestedOverride>,
}

impl OccurrenceOverride {
    /// Visits the representation of this override and each nested override
    /// that states one.
    pub fn visit_representations<'a>(
        &'a self,
        mut visit: impl FnMut(Option<&'a OccurrencePath>, &'a RepresentationRef),
    ) {
        if let Some(shown) = &self.representation {
            visit(None, shown);
        }
        for nested in &self.nested {
            if let Some(shown) = &nested.representation {
                visit(Some(&nested.path), shown);
            }
        }
    }
}

/// A material that overrides the base material in a configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct MaterialOverride {
    /// The bodies the material applies to, selected by name in the
    /// configuration's current states. `None` is the whole definition.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target"
    )]
    pub target: Option<SetSelection>,
    /// The material.
    pub material: MaterialRef,
}

/// A material of this document, or by the source's name for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum MaterialRef {
    /// A physical material of this document.
    Material(PhysicalMaterialId),
    /// A material by its name.
    Named(NonBlankString),
}

/// A named entry point into a scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Publication {
    /// The publication's identity.
    pub id: PublicationId,
    /// The product definition whose scope the publication enters.
    pub scope: ProductDefinitionId,
    /// The publication's name.
    pub name: NonBlankString,
    /// What the publication names, resolved in the scope's current geometry.
    /// `None` where the source's target is not read or is broken.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target"
    )]
    pub target: Option<Picked>,
}

arena_record!(Publication, DesignPublication, id);

/// A named set of overrides of a scope's occurrences, constraint values, and
/// display that the user activates independently of a configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Arrangement {
    /// The arrangement's identity.
    pub id: ArrangementId,
    /// The product definition whose scope holds the arrangement.
    pub scope: ProductDefinitionId,
    /// The arrangement's name. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// What the arrangement overrides. Absent when the source states no kind.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_kind"
    )]
    pub kind: Option<ArrangementKind>,
    /// The configuration the arrangement belongs to. `None` is an arrangement
    /// available in every configuration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_configuration"
    )]
    pub configuration: Option<ConfigurationId>,
    /// The arrangement's own values, which resolve over the occurrence's
    /// values in the configuration that applies.
    pub overrides: Overrides,
    /// An instance's appearance and transparency.
    pub appearances: Vec<ArrangementAppearance>,
    /// Moves of sets of instances, applied in order after the overrides.
    pub moves: Vec<ArrangementMove>,
    /// For an instance of a sub-assembly, the arrangement of its prototype it
    /// shows while this arrangement is in force.
    pub nested: Vec<NestedArrangement>,
    /// Marks an arrangement a record or value of which the document does not
    /// state (§5.11).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// The arrangement's native record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(Arrangement, DesignArrangement, id);

impl Arrangement {
    #[doc(hidden)]
    pub fn replaces(&self, other: &Self) -> bool {
        self.kind.is_some() && self.kind == other.kind
    }
}

/// What an arrangement overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ArrangementKind {
    /// Relationship values and suppression, pattern offsets, positions,
    /// grounding, flexibility, and the positional arrangement of each
    /// sub-assembly.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Positional,
    /// Occurrence visibility, appearance, and transparency.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Display,
    /// Ordered moves of sets of occurrences, which change appearance only.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Explode,
    /// A kind whose meaning is not established, by the source's kind.
    Native(NonBlankString),
}

/// An instance's appearance and transparency in an arrangement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ArrangementAppearance {
    /// The instance's path.
    pub path: OccurrencePath,
    /// The instance's appearance.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_appearance"
    )]
    pub appearance: Option<InstanceAppearance>,
    /// The instance's transparency.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transparency"
    )]
    pub transparency: Option<Fraction>,
}

/// How an appearance stated in one definition stands against what the
/// definitions it places state for the entities under its target.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    cadmpeg_derive::DeserializeName,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[derive(cadmpeg_derive::Identities)]
pub enum AppearancePrecedence {
    /// The appearance holds over everything the placed definitions state.
    Outer,
    /// The appearance holds over what the placed definitions state on its
    /// own target or a farther one, and under what they state on a nearer one.
    Nearest,
}

/// The appearance an arrangement sets on an instance, and how it stands
/// against what the instance's prototype states (§5.11, §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct InstanceAppearance {
    /// The appearance.
    pub appearance: AppearanceId,
    /// How the appearance stands against what the prototype states.
    pub precedence: crate::design::configuration::AppearancePrecedence,
}

/// A move of the instances it lists in an arrangement: a `Translate` or
/// `Rotate` step (§6.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ArrangementMove {
    /// The paths of the instances the step moves.
    pub occurrences: Vec<OccurrencePath>,
    /// The step.
    pub step: TransformStep,
}

/// The arrangement of its prototype that an instance of a sub-assembly shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct NestedArrangement {
    /// The instance's path.
    pub path: OccurrencePath,
    /// The arrangement of the instance's prototype.
    pub arrangement: ArrangementRef,
}

/// An arrangement of this document, or by the source's name for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ArrangementRef {
    /// An arrangement of this document.
    Local(ArrangementId),
    /// An arrangement by its name.
    Named(NonBlankString),
}

cadmpeg_core::named_optional_field!(deserialize_unstated<T>, T, "unstated");
cadmpeg_core::named_optional_field!(deserialize_appearance<T>, T, "appearance");
cadmpeg_core::named_optional_field!(deserialize_comment<T>, T, "comment");
cadmpeg_core::named_optional_field!(deserialize_configuration<T>, T, "configuration");
cadmpeg_core::named_optional_field!(deserialize_definition<T>, T, "definition");
cadmpeg_core::named_optional_field!(deserialize_description<T>, T, "description");
cadmpeg_core::named_optional_field!(deserialize_expression<T>, T, "expression");
cadmpeg_core::named_optional_field!(deserialize_flexible<T>, T, "flexible");
cadmpeg_core::named_optional_field!(deserialize_grounded<T>, T, "grounded");
cadmpeg_core::named_optional_field!(deserialize_label<T>, T, "label");
cadmpeg_core::named_optional_field!(deserialize_kind<T>, T, "kind");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_parent<T>, T, "parent");
cadmpeg_core::named_optional_field!(deserialize_position<T>, T, "position");
cadmpeg_core::named_optional_field!(deserialize_part_number<T>, T, "part_number");
cadmpeg_core::named_optional_field!(deserialize_title<T>, T, "title");
cadmpeg_core::named_optional_field!(deserialize_prototype<T>, T, "prototype");
cadmpeg_core::named_optional_field!(deserialize_representation<T>, T, "representation");
cadmpeg_core::named_optional_field!(deserialize_source_name<T>, T, "source_name");
cadmpeg_core::named_optional_field!(deserialize_suppressed<T>, T, "suppressed");
cadmpeg_core::named_optional_field!(deserialize_target<T>, T, "target");
cadmpeg_core::named_optional_field!(deserialize_transform<T>, T, "transform");
cadmpeg_core::named_optional_field!(deserialize_transparency<T>, T, "transparency");
cadmpeg_core::named_optional_field!(deserialize_value<T>, T, "value");
cadmpeg_core::named_optional_field!(deserialize_visible<T>, T, "visible");
