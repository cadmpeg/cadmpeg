// SPDX-License-Identifier: Apache-2.0
//! The result bodies of the derived base scopes of a design, and whether the
//! features of the document state them (f3d.md §3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;

use super::records::Records;
use super::timeline::item_feature_id;
use crate::design::decode::derived_base::MIRROR_COMPONENT;
use crate::design::decode::operands::work_constructions::stream_registrations;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::{native_stream, stream_entry_name, DEFAULT_STREAM};
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::feature::derived_base::{
    derived_base_groups, derived_base_results, is_derived_base, named_owner, NamedOwner,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

/// The derived base scopes of a design.
#[derive(Debug, Default)]
pub(crate) struct DerivedBases(Vec<DerivedBase>);

/// What the file stores of one derived base scope.
#[derive(Debug)]
struct DerivedBase {
    scope: String,
    /// The scope whose feature is the derive operation of this scope.
    operation: String,
    owner: Option<Owner>,
    results: Results,
}

/// The record that a scope names as its owner.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Owner {
    stream: String,
    record: u32,
    kind: OwnerKind,
    /// The scope of the record, where it is one.
    scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum OwnerKind {
    ComponentMirror,
    /// A record of this type GUID.
    Typed(String),
    Unread,
}

/// The result bodies that the frame of a scope states.
#[derive(Debug)]
enum Results {
    NoBody,
    Named(Vec<Named>),
    /// The frame repeats its owner and names no result body.
    Unnamed,
    /// Neither an owner nor a body is read.
    Unread,
}

/// One result body by its entity suffix.
#[derive(Debug)]
struct Named {
    suffix: u64,
    row: Row,
}

/// What the Design body map states of a result body.
#[derive(Debug)]
enum Row {
    Absent,
    /// The map has a row, and the decoder reads no one body from it.
    Unread,
    Body(BodyId),
}

/// What the features of a document state of the result bodies of a derived
/// base scope.
#[derive(Debug, PartialEq, Eq)]
enum Answer<'m> {
    /// These features state all the result bodies.
    Stated(BTreeSet<&'m FeatureId>),
    /// The frame states that there is no result body.
    NoResultBody,
    /// This feature of the owner is suppressed or rolled back, and the file
    /// stores none of the result bodies.
    SwitchedOff(&'m FeatureId),
    NotStated(Missing),
}

/// The result bodies that no feature states.
#[derive(Debug, PartialEq, Eq)]
enum Missing {
    /// The entity suffixes of the bodies.
    Bodies(Vec<u64>),
    Unread,
}

impl DerivedBases {
    pub(super) fn new(records: &Records) -> Self {
        let all = records.design_parameter_scopes.as_slice();
        let scopes = all
            .iter()
            .filter(|scope| is_derived_base(scope))
            .collect::<Vec<_>>();
        if scopes.is_empty() {
            return Self::default();
        }
        let rows = BodyRows::new(&records.design_body_bindings);
        let mut operations = HashMap::new();
        for group in derived_base_groups(all, &records.design_body_bindings).into_values() {
            if let Some(first) = group.scopes.first() {
                operations.extend(
                    group
                        .scopes
                        .iter()
                        .map(|scope| (scope.id.as_str(), first.id.as_str())),
                );
            }
        }
        let by_record = all
            .iter()
            .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
            .collect::<HashMap<_, _>>();
        let mut types = HashMap::new();
        let mut owner = |stream: &str, record: u32| {
            let types = types.entry(stream.to_owned()).or_insert_with(|| {
                stream_entry_name(stream)
                    .map(|entry| stream_registrations(&records.design_types, &entry))
                    .unwrap_or_default()
            });
            let kind = match types.get(&u64::from(record)) {
                Some(row) if row.is_type(MIRROR_COMPONENT) => OwnerKind::ComponentMirror,
                Some(row) => OwnerKind::Typed(row.type_guid.as_str().to_owned()),
                None => OwnerKind::Unread,
            };
            Owner {
                stream: stream.to_owned(),
                record,
                kind,
                scope: by_record
                    .get(&(stream, record))
                    .map(|scope| scope.id.as_str().to_owned()),
            }
        };
        Self(
            scopes
                .into_iter()
                .map(|scope| {
                    let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
                    let id = scope.id.as_str();
                    DerivedBase {
                        scope: id.to_owned(),
                        operation: operations.get(id).copied().unwrap_or(id).to_owned(),
                        owner: named_owner(scope)
                            .map(NamedOwner::record_index)
                            .map(|record| owner(stream, record)),
                        results: Results::new(scope, stream, &rows),
                    }
                })
                .collect(),
        )
    }

    /// Charges the scopes with a result body that no feature of `ir` states,
    /// in one note for each owner and one for the scopes without a read owner.
    pub(crate) fn charge(&self, ir: &CadIr, losses: &mut Vec<LossNote>) {
        if self.0.is_empty() {
            return;
        }
        let features = Features::new(ir);
        let mut unstated = BTreeMap::<Option<&Owner>, Vec<(&str, Missing)>>::new();
        for base in &self.0 {
            if let Answer::NotStated(missing) = base.answer(&features) {
                unstated
                    .entry(base.owner.as_ref())
                    .or_default()
                    .push((&base.scope, missing));
            }
        }
        losses.extend(
            unstated
                .into_iter()
                .map(|(owner, scopes)| note(owner, &scopes)),
        );
    }
}

fn note(owner: Option<&Owner>, scopes: &[(&str, Missing)]) -> LossNote {
    let named = scopes
        .iter()
        .map(|(scope, missing)| match missing {
            Missing::Bodies(suffixes) => {
                let suffixes = suffixes.iter().map(u64::to_string).collect::<Vec<_>>();
                format!("{scope} (result bodies {})", suffixes.join(" "))
            }
            Missing::Unread => format!("{scope} (result bodies not read)"),
        })
        .collect::<NamedRecords>();
    let whose = match owner {
        None => "whose owner is not read".to_owned(),
        Some(Owner {
            stream,
            record,
            kind,
            ..
        }) => match kind {
            OwnerKind::ComponentMirror => {
                format!("of the component mirror at record {record} of {stream}")
            }
            OwnerKind::Typed(guid) => {
                format!("of the item at record {record} of {stream}, which has the type {guid},")
            }
            OwnerKind::Unread => {
                format!("of the item at record {record} of {stream}, whose type is not read,")
            }
        },
    };
    let unread = scopes
        .iter()
        .filter(|(_, missing)| *missing == Missing::Unread)
        .count();
    let what = if unread == scopes.len() {
        "have result bodies that are not read, so no feature is known to state them as its result."
    } else if unread == 0 {
        "have result bodies that no feature states as its result."
    } else {
        "have result bodies that no feature states as its result or that are not read."
    };
    scopes.iter().fold(
        F3dLossCode::FeatureDerivedBaseResultUnstated
            .note_records(&named, &format!("derived base scope(s) {whose} {what}")),
        |note, (scope, _)| note.about(scope),
    )
}

impl Results {
    fn new(scope: &DesignParameterScope, stream: &str, rows: &BodyRows<'_>) -> Self {
        if scope.derived_base_without_bodies {
            return Self::NoBody;
        }
        let named = derived_base_results(scope);
        if named.is_empty() {
            return if scope.derived_base_owner.is_some() {
                Self::Unnamed
            } else {
                Self::Unread
            };
        }
        let row = |suffix| match rows.row(stream, suffix) {
            Some(row) => row.body.clone().map_or(Row::Unread, Row::Body),
            None if rows.is_ambiguous(stream, suffix) => Row::Unread,
            None => Row::Absent,
        };
        Self::Named(
            named
                .into_iter()
                .map(|suffix| Named {
                    suffix,
                    row: row(suffix),
                })
                .collect(),
        )
    }
}

impl DerivedBase {
    fn answer<'m>(&self, features: &Features<'m>) -> Answer<'m> {
        let results = match &self.results {
            Results::NoBody => return Answer::NoResultBody,
            Results::Unread => return Answer::NotStated(Missing::Unread),
            // The decoder gives the bodies that the scope makes to its feature.
            Results::Unnamed => {
                return match features.stored_by(&self.operation) {
                    Some(feature) => Answer::Stated(BTreeSet::from([feature])),
                    None => Answer::NotStated(Missing::Unread),
                }
            }
            Results::Named(results) => results,
        };
        let mut stating = BTreeSet::new();
        let mut missing = Vec::new();
        for result in results {
            let found = match &result.row {
                Row::Body(body) => features.stating(body),
                Row::Absent | Row::Unread => BTreeSet::new(),
            };
            if found.is_empty() {
                missing.push(result.suffix);
            }
            stating.extend(found);
        }
        if missing.is_empty() {
            return Answer::Stated(stating);
        }
        let off = results
            .iter()
            .all(|result| matches!(result.row, Row::Absent))
            .then(|| features.switched_off(self.owner.as_ref()?, &self.operation))
            .flatten();
        off.map_or(
            Answer::NotStated(Missing::Bodies(missing)),
            Answer::SwitchedOff,
        )
    }
}

/// The features of a document by what they state as their result.
struct Features<'m> {
    /// The features that state a body directly.
    bodies: HashMap<&'m BodyId, BTreeSet<&'m FeatureId>>,
    /// The features whose result the bodies of an occurrence are.
    occurrences: HashMap<&'m OccurrenceId, BTreeSet<&'m FeatureId>>,
    by_source: HashMap<&'m str, &'m Feature>,
    by_id: HashMap<&'m FeatureId, &'m Feature>,
    /// The features at or after the rollback marker of their timeline.
    rolled_back: HashSet<&'m FeatureId>,
    tree: Tree<'m>,
}

/// The definitions and occurrences of a model, from a body outward.
struct Tree<'m> {
    /// The definitions that hold a body.
    holders: HashMap<&'m BodyId, Vec<&'m ProductDefinitionId>>,
    /// The occurrences of a definition.
    instances: HashMap<&'m ProductDefinitionId, Vec<&'m OccurrenceId>>,
    /// The definitions that hold an occurrence.
    parents: HashMap<&'m OccurrenceId, Vec<&'m ProductDefinitionId>>,
}

impl<'m> Tree<'m> {
    fn new(model: &'m Model) -> Self {
        let mut tree = Self {
            holders: HashMap::new(),
            instances: HashMap::new(),
            parents: HashMap::new(),
        };
        for definition in &model.product_definitions {
            for body in &definition.bodies {
                tree.holders.entry(body).or_default().push(&definition.id);
            }
            for occurrence in &definition.occurrences {
                tree.parents
                    .entry(occurrence)
                    .or_default()
                    .push(&definition.id);
            }
        }
        for occurrence in &model.occurrences {
            tree.instances
                .entry(&occurrence.prototype)
                .or_default()
                .push(&occurrence.id);
        }
        tree
    }

    /// The occurrences whose definition holds `body`, directly or through other
    /// occurrences.
    fn around(&self, body: &BodyId) -> HashSet<&'m OccurrenceId> {
        let mut found = HashSet::new();
        let mut pending = self.holders.get(body).cloned().unwrap_or_default();
        while let Some(definition) = pending.pop() {
            for occurrence in self.instances.get(definition).into_iter().flatten() {
                if found.insert(*occurrence) {
                    pending.extend(self.parents.get(occurrence).into_iter().flatten());
                }
            }
        }
        found
    }
}

impl<'m> Features<'m> {
    fn new(ir: &'m CadIr) -> Self {
        let mut bodies = HashMap::<_, BTreeSet<_>>::new();
        let mut occurrences = HashMap::<_, BTreeSet<_>>::new();
        for feature in &ir.design.features {
            let operation = &feature.definition.operation;
            if let FeatureOperation::Stored {
                bodies: Some(stated),
                ..
            } = operation
            {
                for body in stated {
                    bodies.entry(body).or_default().insert(&feature.id);
                }
            }
            for occurrence in resulting_occurrences(operation) {
                occurrences
                    .entry(occurrence)
                    .or_default()
                    .insert(&feature.id);
            }
        }
        let rolled_back = ir
            .design
            .containers
            .iter()
            .filter_map(|container| {
                let Container::Ordered { members, .. } = container else {
                    return None;
                };
                members.get(container.built()?.len()..)
            })
            .flatten()
            .filter_map(|member| match member {
                Member::Feature(feature) => Some(feature),
                Member::Container(_) => None,
            })
            .collect();
        Self {
            bodies,
            occurrences,
            by_source: ir
                .design
                .features
                .iter()
                .filter_map(|feature| Some((feature.native_ref.as_ref()?.as_str(), feature)))
                .collect(),
            by_id: ir
                .design
                .features
                .iter()
                .map(|feature| (&feature.id, feature))
                .collect(),
            rolled_back,
            tree: Tree::new(&ir.model),
        }
    }

    /// The features that state `body` as their result.
    fn stating(&self, body: &BodyId) -> BTreeSet<&'m FeatureId> {
        let around = self.tree.around(body);
        let placed = around
            .iter()
            .filter_map(|occurrence| self.occurrences.get(occurrence));
        self.bodies
            .get(body)
            .into_iter()
            .chain(placed)
            .flatten()
            .copied()
            .collect()
    }

    /// The feature of the scope `scope`, where it states bodies.
    fn stored_by(&self, scope: &str) -> Option<&'m FeatureId> {
        let feature = *self.by_source.get(scope)?;
        matches!(
            &feature.definition.operation,
            FeatureOperation::Stored { bodies: Some(bodies), .. } if !bodies.is_empty()
        )
        .then_some(&feature.id)
    }

    /// The feature at the timeline item `owner`, where it is suppressed or
    /// rolled back. The scope `operation` can have the position of the item.
    fn switched_off(&self, owner: &Owner, operation: &str) -> Option<&'m FeatureId> {
        let id = item_feature_id(&owner.stream, u64::from(owner.record));
        let feature = self
            .by_id
            .get(&id)
            .or_else(|| self.by_source.get(owner.scope.as_deref()?))
            .or_else(|| self.by_source.get(operation))
            .copied()?;
        (feature.is_suppressed() || self.rolled_back.contains(&feature.id)).then_some(&feature.id)
    }
}

/// The occurrences whose bodies are the result of `operation`. A cut-and-paste
/// moves an occurrence that exists, a new-component group makes a component
/// without a body, and a combine takes bodies that exist into the component that
/// it makes.
fn resulting_occurrences(operation: &FeatureOperation) -> Vec<&OccurrenceId> {
    match operation {
        FeatureOperation::Place(place)
            if !matches!(
                place
                    .source_settings
                    .get("f3d:item_kind")
                    .and_then(NativeOption::literal_text),
                Some("CutPaste" | "NewComponent")
            ) =>
        {
            vec![&place.occurrence]
        }
        FeatureOperation::PlaceSet(set) => set.occurrences.iter().collect(),
        FeatureOperation::ComponentPattern(pattern) => pattern
            .instances
            .iter()
            .flat_map(|instance| &instance.occurrences)
            .collect(),
        FeatureOperation::MirrorComponents(mirror) => mirror
            .results
            .iter()
            .map(|result| &result.occurrence)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
