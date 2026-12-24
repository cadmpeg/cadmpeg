// SPDX-License-Identifier: Apache-2.0
//! The configurations of a Fusion design (§5.11): one per row of its
//! configuration table.
//!
//! The model state the document stores is the state of the active row, so
//! the active row is the scope's active configuration and the base, and
//! states no overrides. Every other row states the expression of each
//! parameter its cells set, with the value the cell caches typed as the
//! parameter's value, and the suppression of each feature its cells toggle.
//! Its `Part Number` and `Description` property cells are the part number and
//! the description of the scope's definition (§5.11, Identity carriers); an
//! empty part-number cell is the configuration's name. The scope's definition
//! states the part number and the description of the active row. A scope whose active
//! row does not resolve states no configurations, since a scope with
//! configurations names its active one (part 10). The rows of a document
//! with no scope of its own state no configuration. A loss names each other
//! property of a configuration the design states, each parameter cell whose
//! cached value the design does not state, and each cell whose target the
//! design does not state, the unresolved targets a row keeps as properties
//! among them.
//!
//! [`restate`] is the writer's: it writes what the configurations resolve
//! into the rows of the configuration tables, from which the writer writes
//! the tables. A parameter cell caches the value of its expression in
//! the configuration of its row (f3d.md §1.2).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::write::{edit_dropped, value_unwritable};
use cadmpeg_ir::design::configuration::{
    DefinitionOverride, DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
    PartNumber,
};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, kind_value};
use cadmpeg_ir::design::expr::{Expression, Neutral};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use super::parameters::formula::{self, Vocabulary};
use super::records::Records;
use crate::design::configurations::{
    self, CellValue, Configuration, ConfigurationTargets, OwnFeature, OwnParameter, ParameterCell,
    StatedTargets,
};
use crate::design::features::Feature;
use crate::design::parameters::Parameter;
use crate::ids::document_prefix;
use crate::loss::F3dLossCode;

pub(crate) mod rebase;

/// The configurations of the scopes keyed by document prefix in `scopes`,
/// and each scope's active configuration.
pub(crate) struct Configurations {
    pub(crate) records: Vec<DesignConfiguration>,
    pub(crate) active: BTreeMap<ProductDefinitionId, ConfigurationId>,
}

/// Read configuration rows and report records that cannot be bound to them.
pub(crate) fn rows(
    records: &Records,
    parameters: &[Parameter],
    features: &[Feature<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Configuration>, cadmpeg_core::CodecError> {
    let stated_parameters = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect();
    let stated_features = features.iter().map(|feature| &feature.id).collect();
    let mut documents = BTreeMap::<_, Vec<_>>::new();
    for document in &records.design_configurations {
        documents
            .entry(document_prefix(&document.id()).to_owned())
            .or_default()
            .push(document);
    }
    let mut all = Vec::new();
    for (prefix, documents) in documents {
        let targets = StatedTargets {
            targets: ConfigurationTargets {
                parameters: &records.design_parameters,
                owners: &records.design_parameter_owners,
                scopes: &records.design_parameter_scopes,
                document: Some(&prefix),
            },
            parameters: &stated_parameters,
            features: &stated_features,
        };
        let rows = crate::design::decode::record::recover_partial(
            configurations::read(&documents, &targets),
            losses,
            F3dLossCode::ConfigurationProjectionNative,
            "Configuration projection",
        )?
        .map(|rows| rows.configurations)
        .unwrap_or_default();
        let unbound_rules = documents
            .iter()
            .filter(|rule| {
                rule.rule().is_some_and(|payload| !payload.is_empty())
                    && !rows.iter().any(|row| {
                        row.properties.keys().any(|key| {
                            key.as_str().strip_prefix("activation_rule:") == Some(rule.entry_name())
                        })
                    })
            })
            .count();
        if unbound_rules != 0 {
            losses.push(F3dLossCode::ConfigurationRuleUnbound.note(format!(
                "{unbound_rules} nonempty Design configuration rule(s) were retained without an unambiguous neutral activation target."
            )));
        }
        all.extend(rows);
    }
    Ok(all)
}

/// The loss of the rows whose cell toggles a timeline item that has linked
/// features (`linked`): the cell toggles these features too, and the row states
/// it only for the item.
pub(crate) fn linked_features_unstated(
    rows: &[Configuration],
    linked: &BTreeMap<FeatureId, BTreeSet<FeatureId>>,
) -> Option<LossNote> {
    let unstated = rows
        .iter()
        .filter(|row| !row.active)
        .flat_map(|row| {
            row.features
                .keys()
                .filter_map(|item| linked.get(item))
                .flatten()
                .map(move |feature| format!("{feature} in {}", row.id))
        })
        .collect::<Vec<_>>();
    (!unstated.is_empty()).then(|| {
        F3dLossCode::ConfigurationOverrideUnstated.note(format!(
            "{} linked feature(s) take the suppression of a timeline item that a configuration cell toggles, and their rows state it only for the item: {}",
            unstated.len(),
            unstated.join("; ")
        ))
    })
}

/// Each row takes its place in the one table that holds rows. A document in
/// `hosted`, or one `scopes` does not key, has no scope of its own.
/// `features` holds the ids of the scopes' features and `parameters`
/// their parameters. `definitions` holds the definitions of the scopes. Each
/// class of row or cell the design omits charges one loss to `losses`.
pub(crate) fn project(
    rows: &[Configuration],
    scopes: &BTreeMap<String, ProductDefinitionId>,
    hosted: &BTreeSet<String>,
    features: &BTreeSet<&str>,
    parameters: &[DesignParameter],
    definitions: &[ProductDefinition],
    losses: &mut Vec<LossNote>,
) -> Configurations {
    let mut out = Configurations {
        records: Vec::new(),
        active: BTreeMap::new(),
    };
    let mut unscoped = Vec::new();
    let mut placed = Vec::new();
    for row in rows {
        let prefix = document_prefix(&row.document);
        match scopes.get(prefix) {
            Some(scope) if !hosted.contains(prefix) => {
                if row.active {
                    out.active.insert(scope.clone(), row.id.clone());
                }
                placed.push((row, scope));
            }
            Some(_) | None => unscoped.push(row.id.as_str()),
        }
    }
    let mut inactive = Vec::new();
    let mut omitted = Omitted::default();
    let definitions = definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect::<BTreeMap<_, _>>();
    for (row, scope) in placed {
        if !out.active.contains_key(scope) {
            inactive.push(row.id.as_str());
            continue;
        }
        let base = definitions.get(scope).copied();
        let overrides = projected(row, scope, features, parameters, base, &mut omitted);
        out.records.push(DesignConfiguration {
            id: row.id.clone(),
            scope: scope.clone(),
            name: row.name.clone().and_then(NonBlankString::new),
            position: Some(row.ordinal),
            parent: None,
            comment: None,
            overrides,
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            native_ref: native_record_id(row.document.clone()),
            unstated: None,
        });
    }
    for (code, count, what, named) in [
        (
            F3dLossCode::ConfigurationReferencedDesignUnscoped,
            unscoped.len(),
            "configuration row(s) of documents with no design scope of their own are not stated in the design",
            unscoped.join(" "),
        ),
        (
            F3dLossCode::ConfigurationScopeWithoutActiveRow,
            inactive.len(),
            "configuration row(s) of scopes whose active row does not resolve are not stated in the design",
            inactive.join(" "),
        ),
        (
            F3dLossCode::ConfigurationOverrideUnstated,
            omitted.unstated.len(),
            "configuration cell(s) set a parameter or feature the design does not state, so their rows omit them",
            omitted.unstated.join("; "),
        ),
        (
            F3dLossCode::ConfigurationOverrideValueUnprojected,
            omitted.uncached.len(),
            "configuration cell(s) cache a value the design does not state, so their overrides state only the expression",
            omitted.uncached.join("; "),
        ),
        (
            F3dLossCode::ConfigurationPropertyUnprojected,
            omitted.properties.len(),
            "configuration propert(ies) the design does not state, so their rows omit them",
            omitted.properties.join("; "),
        ),
        (
            F3dLossCode::ConfigurationPartNumberNameAssumed,
            omitted.named.len(),
            "configuration row(s) have an empty part-number cell, which is read as the row name",
            omitted.named.join("; "),
        ),
    ] {
        if count != 0 {
            losses.push(code.note(format!("{count} {what}: {named}")));
        }
    }
    out
}

/// The cells and properties of rows that the design omits: cells whose
/// target it does not state, parameter cells whose cached value it does not
/// state, and properties it does not state. Also the rows whose part number
/// is assumed to be their name.
#[derive(Default)]
struct Omitted {
    unstated: Vec<String>,
    uncached: Vec<String>,
    properties: Vec<String>,
    named: Vec<String>,
}

/// The overrides of `row` of `scope`: none for the active row, else those
/// of its cells and identity properties. Names what the design omits in
/// `omitted`, an identity property of the active row where `base`, the
/// scope's definition, does not state it.
fn projected(
    row: &Configuration,
    scope: &ProductDefinitionId,
    features: &BTreeSet<&str>,
    parameters: &[DesignParameter],
    base: Option<&ProductDefinition>,
    omitted: &mut Omitted,
) -> Overrides {
    let active = row.active;
    let mut overrides = if active {
        Overrides::default()
    } else {
        overrides(
            row,
            scope,
            features,
            parameters,
            &mut omitted.unstated,
            &mut omitted.uncached,
        )
    };
    for (key, text) in &row.properties {
        let named = format!("{key} in {}", row.id);
        if ["suppressed:", "parameter:"]
            .iter()
            .any(|prefix| key.as_str().starts_with(prefix))
        {
            omitted.unstated.push(named);
        } else {
            let stated = if active {
                base.is_some_and(|base| states_identity(base, row, key.as_str(), text))
            } else {
                identity(&mut overrides, scope, key.as_str(), text)
            };
            if !stated {
                omitted.properties.push(named);
            } else if !active && key.as_str() == "property:Part Number" && text.is_empty() {
                omitted.named.push(row.id.to_string());
            }
        }
    }
    overrides
}

/// Whether `base` states the value that the configuration property `key` of
/// the active row `row` sets to `text`: for an empty part number the row's
/// name, and for an empty description none. A definition with no part number
/// does not show that its stored description is empty.
fn states_identity(base: &ProductDefinition, row: &Configuration, key: &str, text: &str) -> bool {
    match key {
        "property:Part Number" => {
            let value = if text.is_empty() {
                row.name.as_deref()
            } else {
                Some(text)
            };
            value.is_some() && base.part_number.as_deref() == value
        }
        "property:Description" => match base.description.as_deref() {
            Some(description) => description == text,
            None => text.is_empty() && base.part_number.is_some(),
        },
        _ => false,
    }
}

/// States in `overrides` the identity field of `scope`'s definition that the
/// configuration property `key` sets to `text`; false where `key` sets none.
fn identity(overrides: &mut Overrides, scope: &ProductDefinitionId, key: &str, text: &str) -> bool {
    let definition = overrides.definitions.entry(scope.clone());
    match key {
        "property:Part Number" => {
            definition.or_default().part_number = Some(if text.is_empty() {
                PartNumber::ConfigurationName
            } else {
                PartNumber::Text(text.to_owned())
            });
        }
        "property:Description" => definition.or_default().description = Some(text.to_owned()),
        _ => return false,
    }
    true
}

/// The overrides of `row`'s cells; each cell that sets a parameter or feature
/// the design does not state is named in `unstated`, and each parameter cell
/// whose cached value the design does not state in `uncached`.
fn overrides(
    row: &Configuration,
    scope: &ProductDefinitionId,
    features: &BTreeSet<&str>,
    parameters: &[DesignParameter],
    unstated: &mut Vec<String>,
    uncached: &mut Vec<String>,
) -> Overrides {
    let scoped = parameters
        .iter()
        .filter(|parameter| &parameter.scope == scope)
        .map(|parameter| (&parameter.id, parameter))
        .collect::<HashMap<_, _>>();
    let vocabulary = Vocabulary::new(scoped.values().copied());
    let mut overrides = Overrides::default();
    for (id, cell) in &row.parameters {
        let Some(parameter) = scoped.get(id) else {
            unstated.push(format!("{id} in {}", row.id));
            continue;
        };
        let value = cell.value.as_ref().and_then(CellValue::design);
        if value.is_none() {
            uncached.push(format!("{id} in {}", row.id));
        }
        overrides.parameters.insert(
            id.clone(),
            ParameterOverride {
                expression: Some(vocabulary.expression(&cell.expression, parameter)),
                value,
            },
        );
    }
    for (id, computed) in &row.features {
        if features.contains(id.as_str()) {
            overrides.features.insert(
                id.clone(),
                FeatureStateOverride {
                    suppressed: Some(!computed),
                    definition: None,
                },
            );
        } else {
            unstated.push(format!("{id} in {}", row.id));
        }
    }
    overrides
}

/// The rows that state a design's configurations, with what they cannot
/// state.
pub(crate) struct Restated {
    rows: RestatedRows,
    charges: Charges,
}

/// The rows of [`restate`].
pub(crate) struct RestatedRows {
    pub(crate) rows: Vec<Configuration>,
    /// The configurations whose rows are active.
    pub(crate) active: BTreeSet<ConfigurationId>,
    /// The cells of active rows that the design configurations state.
    pub(crate) stated: StatedCells,
    /// Distinct activity requests discarded on the retained path.
    pub(crate) kept: BTreeSet<Option<ConfigurationId>>,
}

/// The cells written into active rows from what their configurations
/// resolve.
#[derive(Default)]
pub(crate) struct StatedCells {
    pub(crate) parameters: BTreeSet<(ConfigurationId, ParameterId)>,
    pub(crate) features: BTreeSet<(ConfigurationId, FeatureId)>,
    pub(crate) part_numbers: BTreeMap<ConfigurationId, PartNumber>,
    pub(crate) expressions: BTreeMap<(ConfigurationId, ParameterId), Expression>,
}

/// Which rows [`restate`] makes active.
#[derive(Clone, Copy)]
pub(crate) enum ActiveRows {
    /// The row of each scope's active configuration.
    Design,
    /// The row the stored tables name active.
    Stored,
}

/// What restated rows cannot state.
#[derive(Default)]
struct Charges {
    /// One `<path>: <why>` per field that no row states.
    unstated: Vec<String>,
    /// One `<path>: <cache>` per parameter cell whose expression has no
    /// value here, with the value the cell caches in its place.
    uncached: Vec<String>,
    /// One `<path>` per parameter cell that caches its expression's value in
    /// place of a value the configuration states.
    stale: Vec<String>,
}

impl Restated {
    /// The rows; charges to `losses` each field that no row states, each
    /// cell whose cached value is not its expression's value, and each value
    /// a configuration states that a cell does not cache.
    pub(crate) fn into_rows(self, losses: &mut Vec<LossNote>) -> RestatedRows {
        losses.extend(edit_dropped(
            EntityKind::DesignConfiguration,
            "F3D",
            "drops these configuration edits, which a row of the configuration table cannot state",
            self.charges.unstated,
        ));
        losses.extend(value_unwritable(
            "F3D",
            "writes these parameter cells with the cached value each names: the writer cannot evaluate the cell's expression in the configuration of its row",
            self.charges.uncached,
        ));
        losses.extend(value_unwritable(
            "F3D",
            "writes these parameter cells with the value of their expression in the configuration of their row in place of the value the configuration states, which that expression does not give there: a cell caches the value of its expression (f3d.md §1.2)",
            self.charges.stale,
        ));
        self.rows
    }
}

/// The inputs of one row's overlay.
struct Scoped<'a> {
    scope: &'a ProductDefinitionId,
    /// The ids of the design's features.
    features: &'a BTreeSet<&'a str>,
    parameters: &'a [DesignParameter],
    /// The expression and the value of each parameter in a configuration
    /// that overrides neither.
    own: &'a BTreeMap<ParameterId, OwnParameter>,
    /// The features whose states the rows set.
    history: &'a BTreeMap<FeatureId, OwnFeature>,
    active: &'a BTreeSet<&'a ConfigurationId>,
    /// The scopes whose active configuration differs from the stored
    /// tables' active row.
    moved: &'a BTreeSet<&'a ProductDefinitionId>,
    records: &'a BTreeMap<&'a ConfigurationId, &'a DesignConfiguration>,
    /// The rows the stored configuration tables project, by id.
    stored: &'a BTreeMap<&'a ConfigurationId, &'a Configuration>,
    definitions: &'a [ProductDefinition],
    tolerances: &'a Tolerances,
}

/// `rows`, read from the configuration tables, with what the
/// configurations of the design of `target` state otherwise than [`project`]
/// reads from `stored`, the rows the stored tables project, written in: the
/// neutral record wins (cadir-v11.md §3.4, W2), and a value of `rows` that
/// the design leaves as the stored tables state it is kept. A design scope
/// restates the rows of its documents where they name an active row or
/// there are none. A row of such a scope that the stored tables hold and no
/// configuration states is removed. A configuration with no row becomes a
/// new row unless the stored tables hold its row and it states what that
/// row projects. A changed design position orders the rows by position and
/// identity. Otherwise new rows follow the stored rows in arena order. The
/// rows are numbered again in their order. `history` holds the features whose states the
/// rows set, and `own` the parameters; a cache agrees with its
/// expression's value within the tolerances of `target`. `which` selects
/// the active rows.
pub(crate) fn restate(
    rows: &[Configuration],
    stored: &[Configuration],
    target: &CadIr,
    history: &BTreeMap<FeatureId, OwnFeature>,
    own: &BTreeMap<ParameterId, OwnParameter>,
    which: ActiveRows,
) -> Restated {
    let (design, definitions, tolerances) = (
        &target.design,
        target.model.product_definitions.as_slice(),
        &target.tolerances,
    );
    let scoped = design
        .scopes
        .iter()
        .map(|scope| &scope.definition)
        .collect::<BTreeSet<_>>();
    let features = design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect::<BTreeSet<_>>();
    let scope_of = |row: &Configuration| {
        super::scope_definition(definitions, document_prefix(&row.document))
            .filter(|definition| scoped.contains(definition))
    };
    let mut named = BTreeMap::<ProductDefinitionId, bool>::new();
    for row in rows.iter().chain(
        stored
            .iter()
            .filter(|_| matches!(which, ActiveRows::Stored)),
    ) {
        if let Some(scope) = scope_of(row) {
            *named.entry(scope).or_default() |= row.active;
        }
    }
    let restates = |scope: &ProductDefinitionId| {
        scoped.contains(scope) && named.get(scope).copied().unwrap_or(true)
    };
    let mut active = match which {
        ActiveRows::Stored => stored
            .iter()
            .filter(|row| row.active)
            .map(|row| &row.id)
            .collect(),
        ActiveRows::Design => BTreeSet::new(),
    };
    let (mut moved, mut kept) = (BTreeSet::new(), BTreeSet::new());
    for scope in &design.scopes {
        let held = stored
            .iter()
            .find(|row| row.active && scope_of(row).as_ref() == Some(&scope.definition))
            .map(|row| &row.id);
        let stated = scope.active_configuration.as_ref();
        match which {
            ActiveRows::Design => {
                active.extend(stated);
                if stated != held {
                    moved.insert(&scope.definition);
                }
            }
            ActiveRows::Stored => {
                if stated != held {
                    kept.insert(stated.cloned());
                }
            }
        }
    }
    let stored = stored
        .iter()
        .map(|row| (&row.id, row))
        .collect::<BTreeMap<_, _>>();
    let records = design
        .configurations
        .iter()
        .map(|configuration| (&configuration.id, configuration))
        .collect::<BTreeMap<_, _>>();
    let input = |scope| Scoped {
        scope,
        features: &features,
        parameters: &design.parameters,
        own,
        history,
        active: &active,
        moved: &moved,
        records: &records,
        stored: &stored,
        definitions,
        tolerances,
    };
    let mut out = Restated {
        rows: RestatedRows {
            rows: Vec::new(),
            active: active.iter().map(|id| (*id).clone()).collect(),
            stated: StatedCells::default(),
            kept,
        },
        charges: Charges::default(),
    };
    let present = rows.iter().map(|row| &row.id).collect::<BTreeSet<_>>();
    let retained = stored.values().copied().filter(|row| {
        matches!(which, ActiveRows::Stored)
            && active.contains(&row.id)
            && !present.contains(&row.id)
    });
    let mut held = BTreeSet::new();
    let mut positions = BTreeMap::new();
    for row in rows.iter().chain(retained) {
        let Some(scope) = scope_of(row).filter(|scope| restates(scope)) else {
            out.rows.rows.push(row.clone());
            continue;
        };
        let Some(record) = records.get(&row.id) else {
            match stored.get(&row.id) {
                Some(stored) if matches!(which, ActiveRows::Stored) && active.contains(&row.id) => {
                    out.rows.rows.push((*stored).clone());
                    out.charges.unstated.push(format!(
                        "design.configurations[{}]: the retained DesignConfigurationRoot record still references this row",
                        row.id
                    ));
                }
                Some(_) => {}
                None => out.rows.rows.push(row.clone()),
            }
            continue;
        };
        held.insert(&row.id);
        let mut restated = row.clone();
        if record.scope == scope {
            if let Some(position) = record.position {
                positions.insert(&record.id, position);
            }
            overlay(
                &mut restated,
                record,
                &input(&record.scope),
                &mut out.charges,
                &mut out.rows.stated,
            );
        } else {
            out.charges.unstated.push(format!(
                "design.configurations[{}].scope: the configuration table of its row belongs to {scope}",
                record.id
            ));
        }
        out.rows.rows.push(restated);
    }
    let mut added = Vec::new();
    for record in &design.configurations {
        if held.contains(&record.id) {
            continue;
        }
        if !restates(&record.scope) {
            out.charges.unstated.push(format!(
                "design.configurations[{}]: the design has no scope {}, or the configuration table of that scope names no active row",
                record.id, record.scope
            ));
            continue;
        }
        if stored
            .get(&record.id)
            .is_some_and(|row| states_row(record, row, &input(&record.scope)))
        {
            continue;
        }
        let mut row = Configuration {
            id: record.id.clone(),
            document: record
                .native_ref
                .as_ref()
                .map(|id| id.as_str().to_owned())
                .unwrap_or_default(),
            ordinal: 0,
            active: false,
            name: record.name.as_ref().map(|name| name.as_str().to_owned()),
            properties: BTreeMap::new(),
            parameters: BTreeMap::new(),
            features: BTreeMap::new(),
        };
        overlay(
            &mut row,
            record,
            &input(&record.scope),
            &mut out.charges,
            &mut out.rows.stated,
        );
        if let Some(position) = record.position {
            positions.insert(&record.id, position);
        }
        added.push(row);
    }
    out.rows
        .rows
        .sort_by(|left, right| (left.ordinal, &left.id).cmp(&(right.ordinal, &right.id)));
    out.rows.rows.extend(added);
    if positions
        .iter()
        .any(|(id, position)| stored.get(id).is_none_or(|row| row.ordinal != *position))
    {
        out.rows.rows.sort_by(|left, right| {
            let left_position = positions.get(&left.id);
            let right_position = positions.get(&right.id);
            (left_position.is_none(), left_position, &left.id).cmp(&(
                right_position.is_none(),
                right_position,
                &right.id,
            ))
        });
    }
    for (at, row) in (0_u32..).zip(&mut out.rows.rows) {
        row.ordinal = at;
    }
    out.charges.unstated.sort();
    out.charges.uncached.sort();
    out.charges.stale.sort();
    out
}

/// Whether `record` states what the stored row `row` projects, and nothing
/// a row cannot hold.
fn states_row(record: &DesignConfiguration, row: &Configuration, input: &Scoped<'_>) -> bool {
    record.parent.is_none()
        && record.comment.is_none()
        && record.materials.is_empty()
        && record.active_arrangements.is_empty()
        && row.name.clone().and_then(NonBlankString::new) == record.name
        && projected(
            row,
            input.scope,
            input.features,
            input.parameters,
            None,
            &mut Omitted::default(),
        ) == record.overrides
}

/// `record` and the configurations it inherits from, nearest first: its
/// parent, that one's parent, and so on, while each is a configuration of
/// `record`'s scope that the chain does not hold yet.
fn chain<'a>(
    record: &'a DesignConfiguration,
    records: &BTreeMap<&ConfigurationId, &'a DesignConfiguration>,
) -> Vec<&'a DesignConfiguration> {
    let mut chain = vec![record];
    let mut next = record.parent.as_ref();
    while let Some(parent) = next.and_then(|id| records.get(id).copied()) {
        if parent.scope != record.scope || chain.iter().any(|held| held.id == parent.id) {
            break;
        }
        chain.push(parent);
        next = parent.parent.as_ref();
    }
    chain
}

/// The overrides that the first configuration of `chain` resolves: each
/// value its own where it states one, else the nearest of the others'
/// (cadir-v11.md §5.11, Resolution).
fn resolved(chain: &[&DesignConfiguration]) -> Overrides {
    let mut out = Overrides::default();
    for link in chain.iter().rev() {
        let stated = &link.overrides;
        out.parameters.extend(stated.parameters.clone());
        out.occurrences.extend(stated.occurrences.clone());
        for (id, state) in &stated.features {
            let held = out
                .features
                .entry(id.clone())
                .or_insert(FeatureStateOverride {
                    suppressed: None,
                    definition: None,
                });
            if state.suppressed.is_some() {
                held.suppressed = state.suppressed;
            }
            if state.definition.is_some() {
                held.definition.clone_from(&state.definition);
            }
        }
        for (id, definition) in &stated.definitions {
            let held = out.definitions.entry(id.clone()).or_default();
            for (field, value) in [
                (&mut held.source_name, &definition.source_name),
                (&mut held.label, &definition.label),
                (&mut held.description, &definition.description),
            ] {
                if value.is_some() {
                    field.clone_from(value);
                }
            }
            if definition.part_number.is_some() {
                held.part_number.clone_from(&definition.part_number);
            }
            if definition.title.is_some() {
                held.title.clone_from(&definition.title);
            }
            held.bom_properties
                .extend(definition.bom_properties.clone());
        }
    }
    out
}

/// Write into `row` what `record` resolves otherwise than the overrides the
/// decoder projects from the stored row of its id (else from `row`), read
/// under the record's activity: the active row projects none, and the active
/// configuration states none, so a removal applies to another row only. A
/// value `record` resolves as the stored row states it keeps `row`'s. A row
/// has no parent, so it states the values `record` inherits. Each parameter
/// cell caches its expression's value in the configuration (§5.11,
/// Resolution). Charges to `charges` each field no row states, and each
/// cache the cell does not take from its expression. Adds to `stated` each
/// cell written into the row of an active configuration.
fn overlay(
    row: &mut Configuration,
    record: &DesignConfiguration,
    input: &Scoped<'_>,
    charges: &mut Charges,
    stated_cells: &mut StatedCells,
) {
    let mut stored = input
        .stored
        .get(&row.id)
        .map_or_else(|| row.clone(), |stored| (*stored).clone());
    let active = input.active.contains(&record.id);
    stored.active = active;
    let projected = projected(
        &stored,
        input.scope,
        input.features,
        input.parameters,
        None,
        &mut Omitted::default(),
    );
    let chain = chain(record, input.records);
    let resolved = resolved(&chain);
    let path = |field: &str| format!("design.configurations[{}].{field}", record.id);
    if stored.name.clone().and_then(NonBlankString::new) != record.name {
        row.name = record.name.as_ref().map(|name| name.as_str().to_owned());
    }
    if input.moved.contains(input.scope) {
        row.active = input.active.contains(&record.id);
    }
    let scoped = input
        .parameters
        .iter()
        .filter(|parameter| &parameter.scope == input.scope)
        .map(|parameter| (&parameter.id, parameter))
        .collect::<HashMap<_, _>>();
    let vocabulary = Vocabulary::new(scoped.values().copied());
    let names = scoped
        .values()
        .filter_map(|parameter| Some((&parameter.id, parameter.name.as_ref()?.as_str())))
        .collect::<HashMap<_, _>>();
    let mut values = Values::new(&resolved.parameters, &scoped);
    let mut before = Values::new(&projected.parameters, &scoped);
    for (id, stated) in &resolved.parameters {
        let field = path(&format!("overrides.parameters[{id}]"));
        let Some(parameter) = scoped.get(id) else {
            charges
                .unstated
                .push(format!("{field}: the scope holds no such parameter"));
            continue;
        };
        let typed = |value: Option<ParameterValue>| {
            value.and_then(|value| CellValue::stated(&value, parameter.kind.as_ref()))
        };
        let evaluation = typed(values.evaluation(id));
        if projected.parameters.get(id) == Some(stated) {
            let moved = match (&evaluation, typed(before.evaluation(id))) {
                (Some(now), Some(then)) => !agree(now, &then, input.tolerances),
                _ => false,
            };
            if !moved {
                if let Some(expression) = &stated.expression {
                    stated_cells
                        .expressions
                        .insert((record.id.clone(), id.clone()), expression.clone());
                }
                continue;
            }
        }
        let own = input.own.get(id).map(|own| &own.cell);
        let text = match (&stated.expression, own) {
            (Some(expression), _) => {
                let text = stored
                    .parameters
                    .get(id)
                    .filter(|_| {
                        projected
                            .parameters
                            .get(id)
                            .and_then(|cell| cell.expression.as_ref())
                            == Some(expression)
                    })
                    .map(|cell| cell.expression.clone())
                    .or_else(|| {
                        spelled(expression, &names)
                            .filter(|text| &vocabulary.expression(text, parameter) == expression)
                    });
                let Some(text) = text else {
                    charges.unstated.push(format!(
                        "{field}.expression: a parameter cell has no Fusion text that reads back as it"
                    ));
                    continue;
                };
                text
            }
            (None, Some(own)) => own.expression.clone(),
            (None, None) => {
                charges.unstated.push(format!(
                    "{field}.value: a parameter cell states an expression, and the history holds no expression of the parameter"
                ));
                continue;
            }
        };
        let stated_value = stated
            .value
            .as_ref()
            .and_then(|value| CellValue::stated(value, parameter.kind.as_ref()));
        let charged = stated.value.is_some() && stated_value.is_none();
        if charged {
            charges.unstated.push(format!(
                "{field}.value: the value is not of the parameter's kind"
            ));
        }
        let cell = stored
            .parameters
            .get(id)
            .filter(|cell| cell.expression == text)
            .and_then(|cell| cell.value.as_ref());
        let value = match (evaluation, &stated.expression) {
            (Some(evaluated), _) => match stated_value {
                Some(stated) if agree(&stated, &evaluated, input.tolerances) => Some(stated),
                Some(_) => {
                    charges.stale.push(field);
                    Some(evaluated)
                }
                None => Some(evaluated),
            },
            (None, Some(_)) => match (stated_value, cell) {
                (Some(stated), _) => Some(stated),
                (None, Some(cell)) => Some(cell.clone()),
                (None, None) => {
                    if !charged {
                        charges
                            .uncached
                            .push(format!("{field}: the parameter's own value"));
                    }
                    own.and_then(|own| own.value.clone())
                }
            },
            (None, None) => match (cell, stated_value) {
                (Some(cell), Some(stated)) => {
                    if !agree(cell, &stated, input.tolerances) {
                        charges.uncached.push(format!(
                            "{field}: the stored cell's value in place of the stated value"
                        ));
                    }
                    Some(cell.clone())
                }
                (Some(cell), None) => Some(cell.clone()),
                (None, stated) => stated.or_else(|| own.and_then(|own| own.value.clone())),
            },
        };
        row.parameters.insert(
            id.clone(),
            ParameterCell {
                expression: text,
                value,
            },
        );
        if let Some(expression) = &stated.expression {
            stated_cells
                .expressions
                .insert((record.id.clone(), id.clone()), expression.clone());
        }
        if active {
            stated_cells
                .parameters
                .insert((record.id.clone(), id.clone()));
        }
    }
    if !active {
        for id in projected
            .parameters
            .keys()
            .filter(|id| !resolved.parameters.contains_key(*id))
        {
            row.parameters.remove(id);
        }
    }
    for (id, stated) in &resolved.features {
        if projected.features.get(id) == Some(stated) {
            continue;
        }
        let field = path(&format!("overrides.features[{id}]"));
        if active {
            stated_cells
                .features
                .insert((record.id.clone(), id.clone()));
        }
        if stated.definition.is_some() {
            charges.unstated.push(format!(
                "{field}.definition: a feature cell states only whether the feature is computed"
            ));
        }
        let Some(suppressed) = stated.suppressed else {
            row.features.remove(id);
            continue;
        };
        if !input.history.contains_key(id) || !input.features.contains(id.as_str()) {
            charges.unstated.push(format!(
                "{field}.suppressed: the history holds no such feature"
            ));
            continue;
        }
        row.features.insert(id.clone(), !suppressed);
    }
    if !active {
        for id in projected
            .features
            .keys()
            .filter(|id| !resolved.features.contains_key(*id))
        {
            row.features.remove(id);
        }
    }
    if let Some(part_number) = identities(
        row,
        &chain,
        &resolved,
        &projected,
        input,
        active,
        &mut charges.unstated,
    ) {
        stated_cells
            .part_numbers
            .insert(record.id.clone(), part_number);
    }
    for (stated, field, why) in [
        (
            record.parent.is_some(),
            "parent",
            "a row has no parent row, so the row states the values it inherits".to_owned(),
        ),
        (
            record.comment.is_some(),
            "comment",
            "a row stores no comment".to_owned(),
        ),
        (
            !record.active_arrangements.is_empty(),
            "active_arrangements",
            "a row has no cell for an arrangement".to_owned(),
        ),
        (
            !record.materials.is_empty(),
            "materials",
            "a row has no cell for a material".to_owned(),
        ),
        (
            !resolved.occurrences.is_empty(),
            "overrides.occurrences",
            "a row has no cell for an occurrence".to_owned(),
        ),
    ] {
        if stated {
            charges.unstated.push(format!("{}: {why}", path(field)));
        }
    }
}

/// The deepest chain of references through which [`Values`] evaluates a
/// parameter's value.
const REFERENCE_DEPTH: usize = 64;

/// The relative tolerance within which a cache that is neither a length nor
/// an angle agrees with its expression's value, as validation compares
/// caches.
const CACHE_RELATIVE_TOLERANCE: f64 = 1e-9;

/// The values of a scope's parameters in a configuration that resolves
/// `overrides` (cadir-v11.md §5.11, Resolution).
struct Values<'a> {
    overrides: &'a BTreeMap<ParameterId, ParameterOverride>,
    scoped: &'a HashMap<&'a ParameterId, &'a DesignParameter>,
    evaluated: HashMap<ParameterId, Option<ParameterValue>>,
    open: Vec<ParameterId>,
}

impl<'a> Values<'a> {
    fn new(
        overrides: &'a BTreeMap<ParameterId, ParameterOverride>,
        scoped: &'a HashMap<&'a ParameterId, &'a DesignParameter>,
    ) -> Self {
        Self {
            overrides,
            scoped,
            evaluated: HashMap::new(),
            open: Vec::new(),
        }
    }

    /// The value of the expression of `id` in the configuration: its
    /// override's expression, else its own, with each reference taking the
    /// referenced parameter's [`Self::value`]. `None` where the expression is
    /// not a neutral tree, has no value of the parameter's kind, or reaches
    /// `id` again or deeper than [`REFERENCE_DEPTH`].
    fn evaluation(&mut self, id: &ParameterId) -> Option<ParameterValue> {
        if let Some(value) = self.evaluated.get(id) {
            return value.clone();
        }
        if self.open.contains(id) || self.open.len() >= REFERENCE_DEPTH {
            return None;
        }
        let (overrides, scoped) = (self.overrides, self.scoped);
        let parameter = *scoped.get(id)?;
        let expression = match overrides
            .get(id)
            .and_then(|stated| stated.expression.as_ref())
        {
            Some(expression) => Some(expression),
            None => match &parameter.definition {
                ParameterDefinition::Expression(expression) => Some(expression),
                _ => None,
            },
        };
        let value = match expression {
            Some(Expression::Neutral(Neutral(node))) => {
                self.open.push(id.clone());
                let value = evaluate(node, &mut |reference: &ParameterRef| {
                    let (RefTarget::Parameter(target), None) =
                        (&reference.target, &reference.through)
                    else {
                        return None;
                    };
                    let kind = scoped.get(target)?.kind.as_ref()?;
                    cache_value(kind, &self.value(target)?)
                });
                self.open.pop();
                value
                    .ok()
                    .and_then(|value| kind_value(parameter.kind.as_ref()?, value).ok())
            }
            _ => None,
        };
        self.evaluated.insert(id.clone(), value.clone());
        value
    }

    /// The value of `id` in the configuration: its [`Self::evaluation`],
    /// else the value its override states, else its own cache.
    fn value(&mut self, id: &ParameterId) -> Option<ParameterValue> {
        self.evaluation(id)
            .or_else(|| self.overrides.get(id)?.value.clone())
            .or_else(|| self.scoped.get(id)?.value.clone())
    }
}

/// Whether the cache `left` agrees with `right`: a length within the linear
/// tolerance, an angle within the angular tolerance, a real within
/// [`CACHE_RELATIVE_TOLERANCE`], another value exactly.
pub(crate) fn agree(left: &CellValue, right: &CellValue, tolerances: &Tolerances) -> bool {
    match (left, right) {
        (CellValue::Length(left), CellValue::Length(right)) => {
            (left.get() - right.get()).abs() <= tolerances.linear.get()
        }
        (CellValue::Angle(left), CellValue::Angle(right)) => {
            (left.get() - right.get()).abs() <= tolerances.angular.get()
        }
        (CellValue::Real(left), CellValue::Real(right)) => {
            (left.get() - right.get()).abs()
                <= CACHE_RELATIVE_TOLERANCE * left.get().abs().max(right.get().abs())
        }
        _ => left == right,
    }
}

/// Write into `row` the part number and description that `chain[0]`, whose
/// chain of parents is the rest of `chain`, resolves (`resolved`) for the
/// scope otherwise than `projected`, as the row's `Part Number` and
/// `Description` property cells.
fn identities(
    row: &mut Configuration,
    chain: &[&DesignConfiguration],
    resolved: &Overrides,
    projected: &Overrides,
    input: &Scoped<'_>,
    active: bool,
    unstated: &mut Vec<String>,
) -> Option<PartNumber> {
    let record = chain[0];
    let scope = input.scope;
    let path = |field: &str| format!("design.configurations[{}].{field}", record.id);
    for definition in resolved.definitions.keys() {
        if definition != scope {
            unstated.push(format!(
                "{}: a row's property cells set the definition of its own scope",
                path(&format!("overrides.definitions[{definition}]"))
            ));
        }
    }
    let base = projected
        .definitions
        .get(scope)
        .cloned()
        .unwrap_or_default();
    let stated = match resolved.definitions.get(scope) {
        Some(stated) => stated.clone(),
        None if active => base.clone(),
        None => DefinitionOverride::default(),
    };
    let field = path(&format!("overrides.definitions[{scope}]"));
    if stated.source_name.is_some()
        || stated.label.is_some()
        || stated.title.is_some()
        || !stated.bom_properties.is_empty()
    {
        unstated.push(format!(
            "{field}: a row's property cells set only the part number and the description"
        ));
    }
    let (part_number, expected) = match written_part_number(chain, input) {
        Ok(part_number) => (part_number.clone(), part_number),
        Err(why) => {
            unstated.push(format!("{field}.part_number: {why}"));
            (base.part_number.clone(), None)
        }
    };
    if part_number != base.part_number {
        let text = part_number.map(|part_number| match part_number {
            PartNumber::Text(text) => text,
            _ => String::new(),
        });
        set_property(row, "property:Part Number", text);
    }
    if stated.description != base.description {
        set_property(row, "property:Description", stated.description.clone());
    }
    expected
}

/// The part number that `chain[0]` resolves for the scope, as a row's cell
/// states it: a text, or `ConfigurationName` for the row's own name. A rule
/// is evaluated at the configuration of `chain` that states it, and the
/// string of a rule the cell does not hold is written as `Text`
/// (cadir-v11.md §5.11, Identity). The error names why the rule has no
/// string.
fn written_part_number(
    chain: &[&DesignConfiguration],
    input: &Scoped<'_>,
) -> Result<Option<PartNumber>, &'static str> {
    let stated = chain.iter().enumerate().find_map(|(at, link)| {
        Some((
            at,
            link.overrides
                .definitions
                .get(input.scope)?
                .part_number
                .as_ref()?,
        ))
    });
    let Some((at, part_number)) = stated else {
        return Ok(None);
    };
    let holder = chain[at];
    Ok(Some(match part_number {
        PartNumber::Text(text) => PartNumber::Text(text.clone()),
        PartNumber::ConfigurationName if at == 0 => PartNumber::ConfigurationName,
        PartNumber::ConfigurationName => PartNumber::Text(
            holder
                .name
                .as_ref()
                .map(|name| name.as_str().to_owned())
                .ok_or("the configuration states no name")?,
        ),
        PartNumber::ParentConfigurationName => {
            let parent = holder
                .parent
                .as_ref()
                .and_then(|parent| input.records.get(parent))
                .ok_or("the configuration that states the rule has no parent")?;
            PartNumber::Text(
                parent
                    .name
                    .as_ref()
                    .map(|name| name.as_str().to_owned())
                    .ok_or("the parent configuration states no name")?,
            )
        }
        PartNumber::DocumentName => {
            let own = resolved(&chain[at..]);
            let own = own.definitions.get(input.scope);
            let definition = input
                .definitions
                .iter()
                .find(|definition| &definition.id == input.scope);
            let name = own
                .and_then(|own| own.title.clone())
                .or_else(|| definition.and_then(|definition| definition.title.clone()))
                .or_else(|| own.and_then(|own| own.source_name.clone()))
                .or_else(|| definition.and_then(|definition| definition.source_name.clone()))
                .ok_or("the definition states no title and no source name")?;
            PartNumber::Text(name)
        }
    }))
}

/// Set the property `key` of `row` to `text`, or remove it.
fn set_property(row: &mut Configuration, key: &str, text: Option<String>) {
    match (text, NonBlankString::new(key.to_owned())) {
        (Some(text), Some(key)) => {
            row.properties.insert(key, text);
        }
        _ => {
            row.properties.remove(key);
        }
    }
}

/// The Fusion text of `expression`, with each reference spelled by its
/// parameter's name in `names`; `None` where it has none.
pub(crate) fn spelled(
    expression: &Expression,
    names: &HashMap<&ParameterId, &str>,
) -> Option<String> {
    formula::print(expression, &|id| names.get(id).copied(), number)
}

/// The Fusion literal of `value` in `unit`.
fn number(value: f64, unit: &Unit) -> Option<String> {
    match unit.0.as_slice() {
        [] => Some(format!("{value}")),
        [factor] if factor.power.get() == 1 => Some(format!("{value} {}", factor.symbol.name())),
        _ => None,
    }
}
