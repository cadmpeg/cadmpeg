// SPDX-License-Identifier: Apache-2.0
//! The occurrences that a suppressed timeline item creates.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::new_component::GROUP_TYPE;
use crate::design::decode::scopes::base_feature::BODY_TO_COMPONENT_TYPE_GUID;
use crate::design::decode::scopes::parameter_scope::family::from_type_guid;
use crate::design::features::item_suppressed;
use crate::loss::F3dLossCode;
use crate::xref::InsertReferenceMatch;
use cadmpeg_f3d_native::ids::{
    document_prefix, meta_stream_pairs_entry, native_stream, stream_entry_name,
};
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, SegmentType};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransferMode, DesignOccurrenceTransferSource,
};
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternInstances;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::xref::XrefReference;

const PCB_TYPE_GUID: &str = "B0EEF272-DF39-419E-905C-38FDB5032817";

/// The records that create occurrences, and the timelines that state them.
pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) timelines: &'a [DesignFeatureTimeline],
    pub(crate) types: &'a [SegmentType],
    pub(crate) groups: &'a [DesignNewComponent],
    pub(crate) carriers: &'a [DesignComponentOccurrence],
    pub(crate) references: &'a [XrefReference],
}

/// The kinds of timeline item that create occurrences.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Creator {
    NewComponent,
    Paste,
    DerivedInstance,
    Insert,
    Pattern,
    BodyToComponent,
    Pcb,
}

impl Creator {
    fn of_type(guid: &str) -> Option<Self> {
        [
            (GROUP_TYPE, Self::NewComponent),
            (BODY_TO_COMPONENT_TYPE_GUID, Self::BodyToComponent),
            (PCB_TYPE_GUID, Self::Pcb),
        ]
        .into_iter()
        .find(|(registered, _)| registered.eq_ignore_ascii_case(guid))
        .map(|(_, creator)| creator)
        .or_else(|| Self::of_kind(&from_type_guid(guid)?))
    }

    fn of_kind(kind: &DesignFeatureKind) -> Option<Self> {
        match kind {
            DesignFeatureKind::CopyPaste => Some(Self::Paste),
            DesignFeatureKind::DerivedInstance => Some(Self::DerivedInstance),
            DesignFeatureKind::ComponentInsert => Some(Self::Insert),
            DesignFeatureKind::RPattern
            | DesignFeatureKind::RectangularPattern
            | DesignFeatureKind::CPattern
            | DesignFeatureKind::CircularPattern
            | DesignFeatureKind::PathPattern => Some(Self::Pattern),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::NewComponent => "new-component",
            Self::Paste => "CopyPaste",
            Self::DerivedInstance => "DerivedInstance",
            Self::Insert => "Component Insert",
            Self::Pattern => "pattern",
            Self::BodyToComponent => "body-to-component",
            Self::Pcb => "PCB",
        }
    }

    /// Whether it is assumed that the suppression of the item takes its
    /// occurrences out of the product.
    fn assumed(self) -> bool {
        matches!(self, Self::Insert | Self::Pattern)
    }
}

/// What the items that create one occurrence state.
struct Created {
    /// Each of them is suppressed.
    suppressed: bool,
    /// The suppression of one of them is an assumed one.
    assumed: bool,
}

/// The occurrences that one item creates, by native record or, for an insert
/// that joins no record, by neutral identity.
#[derive(Default)]
struct Joined {
    keys: Vec<String>,
    /// The item creates no other occurrence.
    complete: bool,
}

/// The records that name occurrences, by Design stream.
struct Joins<'a> {
    /// The local placement and the container references of each carrier.
    by_record: HashMap<(&'a str, u64), Vec<&'a str>>,
    /// The one carrier that stores each occurrence GUID.
    by_guid: HashMap<(&'a str, String), Option<u64>>,
    /// The carrier that the step of each new-component group names.
    groups: HashMap<(&'a str, u64), u64>,
    references: &'a [XrefReference],
}

impl<'a> Joins<'a> {
    fn new(sources: &Sources<'a>) -> Self {
        let local = sources.carriers.iter().filter_map(|carrier| {
            Some((
                native_stream(&carrier.id)?,
                u64::from(carrier.record_index),
                carrier.id.as_str(),
                Some(carrier.occurrence_guid.as_str()),
            ))
        });
        let external = sources.references.iter().filter_map(|reference| {
            let source = reference.placement_source.as_ref()?;
            Some((
                source.stream.as_str(),
                source.carrier_record_index,
                reference.id.as_str(),
                source
                    .occurrence_guid
                    .as_ref()
                    .map(DesignRelaxedGuidText::as_str),
            ))
        });
        let mut by_record = HashMap::<_, Vec<_>>::new();
        let mut by_guid = HashMap::new();
        for (stream, record, id, guid) in local.chain(external) {
            by_record.entry((stream, record)).or_default().push(id);
            if let Some(guid) = guid {
                by_guid
                    .entry((stream, guid.to_ascii_lowercase()))
                    .and_modify(|held| {
                        if *held != Some(record) {
                            *held = None;
                        }
                    })
                    .or_insert(Some(record));
            }
        }
        Self {
            by_record,
            by_guid,
            groups: sources
                .groups
                .iter()
                .filter_map(|group| {
                    Some((
                        (native_stream(&group.id)?, u64::from(group.record_index)),
                        u64::from(group.occurrence_record_index),
                    ))
                })
                .collect(),
            references: sources.references,
        }
    }

    /// The occurrences of the carriers `records` of `stream`; `None` is a
    /// carrier that the item does not name.
    fn joined(&self, stream: &str, records: impl IntoIterator<Item = Option<u64>>) -> Joined {
        let mut joined = Joined {
            keys: Vec::new(),
            complete: true,
        };
        for record in records {
            match record.and_then(|record| self.by_record.get(&(stream, record))) {
                Some(ids) => joined.keys.extend(ids.iter().map(|id| (*id).to_owned())),
                None => joined.complete = false,
            }
        }
        joined
    }

    /// The occurrences that the item `record` of `stream` creates.
    fn created(
        &self,
        creator: Creator,
        stream: &str,
        record: u64,
        scope: Option<&DesignParameterScope>,
    ) -> Joined {
        match (creator, scope) {
            (Creator::NewComponent, _) => {
                self.joined(stream, [self.groups.get(&(stream, record)).copied()])
            }
            (Creator::Paste, Some(scope)) => self.joined(stream, [pasted(scope)]),
            (Creator::DerivedInstance, Some(scope)) => {
                let Some(construction) = scope.derived_instance_construction() else {
                    return Joined::default();
                };
                if construction.places_no_source() {
                    return self.joined(stream, []);
                }
                self.joined(
                    stream,
                    construction.sources.iter().map(|source| {
                        let relation = source.relation.as_ref()?;
                        Some(relation.carrier_reference.target)
                    }),
                )
            }
            (Creator::Insert, Some(scope)) => self.inserted(stream, scope),
            (Creator::Pattern, Some(scope)) => {
                match scope
                    .rectangular_pattern_construction()
                    .and_then(|construction| construction.instances())
                {
                    Some(DesignRectangularPatternInstances::Bodies(_)) => self.joined(stream, []),
                    Some(DesignRectangularPatternInstances::Components { generated, .. }) => self
                        .joined(
                            stream,
                            generated.iter().map(|instance| {
                                let guid = instance.occurrence_guid.as_str().to_ascii_lowercase();
                                self.by_guid.get(&(stream, guid)).copied().flatten()
                            }),
                        ),
                    None => Joined::default(),
                }
            }
            (Creator::BodyToComponent | Creator::Pcb, _) | (_, None) => Joined::default(),
        }
    }

    /// The occurrence of the reference that the insert `scope` selects. An
    /// insert that selects none creates the occurrence at its own placement,
    /// and those of the carrier that its relation names. An insert that several
    /// references match creates those of the carrier.
    fn inserted(&self, stream: &str, scope: &DesignParameterScope) -> Joined {
        let mut keys = match crate::xref::component_insert_scope_reference(self.references, scope) {
            InsertReferenceMatch::One(reference) => {
                return Joined {
                    keys: vec![reference.id.clone()],
                    complete: true,
                };
            }
            InsertReferenceMatch::None => {
                let own = crate::record_ids::neutral_component_insert_occurrence_id(scope);
                vec![Identity::from(own).as_str().to_owned()]
            }
            InsertReferenceMatch::Ambiguous(_) => Vec::new(),
        };
        let carrier = match (
            scope.component_insert_construction(),
            scope.component_insert_placement(),
        ) {
            (Some(construction), _) => Some(construction.carrier_record_index),
            (None, Some(placement)) => placement.carrier_record_index,
            (None, None) => return Joined::default(),
        };
        let placed = carrier.and_then(|carrier| self.by_record.get(&(stream, u64::from(carrier))));
        keys.extend(placed.into_iter().flatten().map(|id| (*id).to_owned()));
        Joined {
            keys,
            complete: carrier.is_some() && (placed.is_some() || !self.leaves_unbound(scope)),
        }
    }

    /// Whether the document of the insert `scope` has a reference without a
    /// carrier that can be the one of the insert. A role that the construction
    /// reads excludes the references of the other roles.
    fn leaves_unbound(&self, scope: &DesignParameterScope) -> bool {
        let document = document_prefix(&scope.id);
        self.references.iter().any(|reference| {
            reference.placement_source.is_none()
                && document_prefix(&reference.id) == document
                && scope
                    .component_insert_construction()
                    .is_none_or(|construction| {
                        reference
                            .neutron_role
                            .as_str()
                            .eq_ignore_ascii_case(&construction.neutron_role)
                    })
        })
    }
}

/// The features of the Component Inserts among `scopes` that can create an
/// occurrence which they do not name.
pub(crate) fn inserts_with_unnamed_occurrences(
    scopes: &[DesignParameterScope],
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    occurrences: &[Occurrence],
) -> BTreeSet<FeatureId> {
    let stated = occurrences
        .iter()
        .flat_map(|occurrence| {
            [
                Some(occurrence.id.as_str()),
                occurrence.native_ref.as_ref().map(Identity::as_str),
            ]
        })
        .flatten()
        .collect::<HashSet<_>>();
    let joins = Joins::new(&Sources {
        scopes,
        timelines: &[],
        types: &[],
        groups: &[],
        carriers,
        references,
    });
    scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::ComponentInsert)
        .filter(|scope| {
            let Some(stream) = native_stream(&scope.id) else {
                return false;
            };
            let Joined { keys, complete } = joins.inserted(stream, scope);
            let created = keys.iter().filter(|key| stated.contains(key.as_str()));
            !keys.is_empty() && (!complete || created.count() > 1)
        })
        .map(crate::record_ids::neutral_feature_id)
        .collect()
}

/// The carrier of the copy that the `CopyPaste` scope `scope` creates.
fn pasted(scope: &DesignParameterScope) -> Option<u64> {
    let operation = scope
        .copy_paste_component_operation()
        .map(|operation| operation.copied_occurrence_record_index);
    let transfer = || {
        scope
            .occurrence_transfer
            .as_ref()
            .filter(|transfer| {
                matches!(transfer.source, DesignOccurrenceTransferSource::Copy { .. })
            })
            .map(|transfer| transfer.occurrence_record_index)
    };
    let intent = || {
        scope
            .occurrence_transfer_intent
            .as_ref()
            .filter(|intent| {
                intent.mode == DesignOccurrenceTransferMode::Copy && intent.valid_for_scope(scope)
            })
            .and_then(|intent| intent.occurrence_record_index)
    };
    operation.or_else(transfer).or_else(intent).map(u64::from)
}

/// An item out of the built design whose occurrences are not all joined.
struct Open<'a> {
    creator: Creator,
    stream: &'a str,
    record: u64,
    state: &'static str,
}

/// State each occurrence whose creating timeline items are all suppressed as
/// suppressed. An item after the rollback marker states nothing here: its
/// feature stands after the marker, and the occurrence exists from there on.
pub(crate) fn state(occurrences: &mut [Occurrence], sources: &Sources<'_>) -> Vec<LossNote> {
    let (creations, open) = creations(sources);
    let mut assumed = 0_usize;
    for occurrence in occurrences {
        let created = occurrence
            .native_ref
            .as_ref()
            .and_then(|native| creations.get(native.as_str()))
            .or_else(|| creations.get(occurrence.id.as_str()));
        if let Some(created) = created.filter(|created| created.suppressed) {
            occurrence.suppressed = Some(true);
            if let Some(next) = assumed.checked_add(usize::from(created.assumed)) {
                assumed = next;
            }
        }
    }
    let mut losses = Vec::new();
    if assumed != 0 {
        losses.push(F3dLossCode::FeatureOccurrenceSuppressionAssumed.note(format!(
            "{assumed} occurrence(s) that a suppressed Component Insert or rectangular component pattern creates are stated as suppressed (open item DR-4567)"
        )));
    }
    losses.extend(
        open.iter()
            .filter_map(|item| unjoined(item, &creations, sources)),
    );
    losses
}

fn creations<'a>(sources: &Sources<'a>) -> (BTreeMap<String, Created>, Vec<Open<'a>>) {
    let joins = Joins::new(sources);
    let scopes = sources
        .scopes
        .iter()
        .filter_map(|scope| {
            Some((
                (native_stream(&scope.id)?, u64::from(scope.record_index)),
                scope,
            ))
        })
        .collect::<HashMap<_, _>>();
    let mut creations = BTreeMap::<String, Created>::new();
    let mut open = Vec::new();
    for timeline in sources.timelines {
        let Some(stream) = native_stream(timeline.id()) else {
            continue;
        };
        let types = creating_types(sources.types, stream);
        for item in timeline.frame().items() {
            let record = item.value;
            let scope = scopes.get(&(stream, record)).copied();
            let Some(creator) = scope
                .and_then(|scope| Creator::of_kind(&scope.kind()))
                .or_else(|| types.get(&record).copied())
            else {
                continue;
            };
            let tail = timeline.item_tail(record);
            let suppressed = item_suppressed(tail, scope);
            let joined = joins.created(creator, stream, record, scope);
            for key in joined.keys {
                let created = creations.entry(key).or_insert(Created {
                    suppressed: true,
                    assumed: false,
                });
                created.suppressed &= suppressed;
                created.assumed |= creator.assumed();
            }
            let rolled_back = scope
                .and_then(|scope| scope.tail_flags.as_ref())
                .or(tail)
                .is_some_and(|flags| flags.rolled_back);
            let state = match (suppressed, rolled_back) {
                (true, _) => "suppressed",
                (false, true) => "rolled back",
                (false, false) => continue,
            };
            if !joined.complete {
                open.push(Open {
                    creator,
                    stream,
                    record,
                    state,
                });
            }
        }
    }
    (creations, open)
}

/// The records of the Design stream `stream` whose type creates occurrences.
fn creating_types(types: &[SegmentType], stream: &str) -> HashMap<u64, Creator> {
    let Some(entry) = stream_entry_name(stream) else {
        return HashMap::new();
    };
    types
        .iter()
        .filter_map(|row| Some((Creator::of_type(row.type_guid.as_str())?, row)))
        .filter(|(_, row)| {
            native_stream(row.id()).is_some_and(|scope| meta_stream_pairs_entry(scope, &entry))
        })
        .flat_map(|(creator, row)| row.entities.values().map(move |entity| (*entity, creator)))
        .collect()
}

/// The loss for the item `item`. A pattern can repeat bodies, so its loss
/// needs a repeated occurrence that no item is joined to.
fn unjoined(
    item: &Open<'_>,
    creations: &BTreeMap<String, Created>,
    sources: &Sources<'_>,
) -> Option<LossNote> {
    let Open {
        creator,
        stream,
        record,
        state,
    } = *item;
    let label = creator.label();
    let text = if creator == Creator::Pattern {
        let local = sources.carriers.iter().filter(|carrier| {
            native_stream(&carrier.id) == Some(stream)
                && carrier.occurrence_ordinal() > 1
                && !creations.contains_key(&carrier.id)
        });
        let external = sources.references.iter().filter(|reference| {
            reference.occurrence_ordinal > 0
                && !creations.contains_key(&reference.id)
                && reference
                    .placement_source
                    .as_ref()
                    .is_some_and(|source| source.stream == stream)
        });
        let local_count = local.count();
        let external_count = external.count();
        let copies = local_count.checked_add(external_count);
        if copies == Some(0_usize) {
            return None;
        }
        let copies_text = match copies {
            Some(count) => count.to_string(),
            None => format!("{local_count} local and {external_count} external"),
        };
        format!("the instances of {label} item {record} of {stream}, which is {state}, are not read; {copies_text} repeated occurrence(s) that no item is joined to can be its instances and stay in the product")
    } else {
        format!("{label} item {record} of {stream} is {state}; not every occurrence that it creates is joined to it, and an occurrence that is not joined stays in the product")
    };
    Some(
        F3dLossCode::FeatureOccurrenceSuppressionAssumed
            .note(format!("{text} (open item DR-4567)")),
    )
}
