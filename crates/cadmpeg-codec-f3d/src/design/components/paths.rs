// SPDX-License-Identifier: Apache-2.0
//! Resolve native occurrence paths to expanded local instances.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use crate::design::decode::components::StreamComponents;
use crate::records::component_path::{DesignComponentPath, DesignComponentPathElementKind as Kind};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_joint::OperandContainer;

/// The occurrence chain that closes `path`, outermost first, without the root
/// instances of its stream that stand in front of it.
pub(crate) fn occurrence_chain(
    path: &DesignComponentPath,
    root_instances: &BTreeSet<u64>,
) -> Option<Vec<u64>> {
    let mut chain = super::closing_references(path)?;
    let outermost = chain
        .iter()
        .position(|record| !root_instances.contains(record))?;
    chain.drain(..outermost);
    Some(chain)
}

/// The occurrence carriers by Design stream and record.
pub(crate) fn carriers_by_record(
    occurrences: &[DesignComponentOccurrence],
) -> BTreeMap<(&str, u64), &DesignComponentOccurrence> {
    occurrences
        .iter()
        .filter_map(|carrier| {
            let stream = crate::ids::native_stream(&carrier.id)?;
            Some(((stream, u64::from(carrier.record_index)), carrier))
        })
        .collect()
}

/// Follows an occurrence chain, outermost first, through the component
/// structure of `stream`. Gives the component that its last occurrence places
/// and whether each occurrence sits in the component that the one before it
/// places; the first one sits in `container`, where that is given. `None` when
/// a record is no occurrence carrier or its component is not known.
pub(crate) fn follow_chain(
    chain: impl IntoIterator<Item = u64>,
    mut container: Option<u64>,
    (stream, components): (&str, &StreamComponents),
    carriers: &BTreeMap<(&str, u64), &DesignComponentOccurrence>,
) -> Option<(u64, bool)> {
    let mut contained = true;
    for record in chain {
        let carrier = *carriers.get(&(stream, record))?;
        contained &= container.is_none_or(|container| carrier.owner_entity == container);
        container = Some(
            components
                .roots
                .get(&carrier.component_record_index)?
                .root_entity,
        );
    }
    Some((container?, contained))
}

/// Whether an occurrence of `chain` is a fixed frame with a source reference.
pub(crate) fn passes_sourced_frame(
    chain: &[u64],
    stream: &str,
    carriers: &BTreeMap<(&str, u64), &DesignComponentOccurrence>,
) -> bool {
    chain.iter().any(|&record| {
        carriers
            .get(&(stream, record))
            .is_some_and(|carrier| carrier.has_fixed_source_record())
    })
}

/// Component-path carriers whose stored occurrence chain leaves its containers,
/// by Design stream and carrier record.
#[derive(Debug, Default)]
pub(crate) struct SupersededPaths<'a> {
    pub(crate) superseded: BTreeSet<(&'a str, u64)>,
    /// The carriers that keep their pose, because the chain passes a fixed
    /// frame with a source reference.
    pub(crate) kept: BTreeSet<(&'a str, u64)>,
}

/// The component-path carriers whose stored occurrence chain is superseded.
///
/// The chain lists occurrence carriers from the root component to the target
/// (spec §1.4, "Local component paths of any length"). It is superseded when
/// each of its records is an occurrence carrier, the last one is the target,
/// and one of them does not sit in the component that the record before it
/// places. A chain that this function cannot follow is not superseded. One
/// that reaches the target through a fixed frame with a source reference is
/// assumed not to be.
pub(crate) fn superseded_paths<'a>(
    paths: &'a [DesignComponentPath],
    occurrences: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
) -> SupersededPaths<'a> {
    let mut out = SupersededPaths::default();
    if paths.is_empty() {
        return out;
    }
    let carriers = carriers_by_record(occurrences);
    for (path, sourced) in paths.iter().filter_map(|path| {
        let stream = crate::ids::native_stream(&path.id)?;
        let components = components.get(stream)?;
        let chain = occurrence_chain(path, &components.root_instances)?;
        let root = components
            .roots
            .get(&components.root_component?)?
            .root_entity;
        let (target, containers) = chain.split_last()?;
        let target = *carriers.get(&(stream, *target))?;
        let sourced = passes_sourced_frame(containers, stream, &carriers);
        let (_, contained) = follow_chain(chain, Some(root), (stream, components), &carriers)?;
        let names = |kind, record_index| {
            path.elements
                .iter()
                .any(|element| element.kind == kind && element.record_index == record_index)
        };
        let names_target = names(Kind::Component, target.component_record_index)
            && names(Kind::Occurrence, u64::from(target.record_index));
        (names_target && !contained).then_some(((stream, path.carrier_record_index), sourced))
    }) {
        if sourced {
            out.kept.insert(path);
        } else {
            out.superseded.insert(path);
        }
    }
    out
}

/// The pose of the one two-element component path that names `carrier`, unless
/// the occurrence chain of that path is superseded.
pub(crate) fn current_pose<'c>(
    carrier: &'c DesignComponentOccurrence,
    superseded: &BTreeSet<(&str, u64)>,
) -> Option<&'c crate::records::xref::XrefCurrentPose> {
    let stream = crate::ids::native_stream(&carrier.id)?;
    carrier
        .current_pose
        .as_ref()
        .filter(|pose| !superseded.contains(&(stream, pose.carrier_record_index)))
}

/// Mark each current pose whose component path has a superseded occurrence
/// chain.
pub(crate) fn mark_superseded(
    occurrences: &mut [DesignComponentOccurrence],
    paths: &[DesignComponentPath],
    components: &BTreeMap<String, StreamComponents>,
) {
    let superseded = superseded_paths(paths, occurrences, components).superseded;
    for occurrence in occurrences {
        let applies = current_pose(occurrence, &superseded).is_some();
        if let Some(pose) = &mut occurrence.current_pose {
            pose.superseded = !applies;
        }
    }
}

/// The occurrences that a fixed frame with a source reference places, itself or
/// through an occurrence above them.
pub(crate) fn sourced_instances(
    native: &[DesignComponentOccurrence],
    occurrences: &[Occurrence],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
) -> BTreeSet<OccurrenceId> {
    let sourced = native
        .iter()
        .filter(|carrier| carrier.has_fixed_source_record())
        .map(|carrier| carrier.id.as_str())
        .collect::<BTreeSet<_>>();
    if sourced.is_empty() {
        return BTreeSet::new();
    }
    let placed = occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .is_some_and(|native| sourced.contains(native.as_str()))
        })
        .map(|occurrence| &occurrence.id)
        .collect::<BTreeSet<_>>();
    let mut through = BTreeMap::<&OccurrenceId, bool>::new();
    for occurrence in occurrences {
        let mut chain = Vec::new();
        let mut current = Some(&occurrence.id);
        let mut found = false;
        while let Some(id) = current {
            if let Some(known) = through.get(id) {
                found = *known;
                break;
            }
            chain.push(id);
            found = placed.contains(id);
            through.insert(id, found);
            if found {
                break;
            }
            current = parents.get(id);
        }
        through.extend(chain.into_iter().map(|id| (id, found)));
    }
    through
        .into_iter()
        .filter(|(_, found)| *found)
        .map(|(id, _)| id.clone())
        .collect()
}

type InstancePaths = BTreeMap<(String, Vec<String>), Option<OccurrenceId>>;

#[derive(Default)]
pub(crate) struct LocalOccurrencePaths {
    paths: InstancePaths,
    /// The occurrences below a fixed frame with a source reference.
    sourced: BTreeSet<OccurrenceId>,
    unplaced_external: Vec<String>,
    projected_occurrence_is_external: BTreeMap<OccurrenceId, bool>,
}

impl LocalOccurrencePaths {
    /// Paths over local and external occurrences, with each `Component
    /// Insert` occurrence keyed by the source occurrence key of its carrier.
    pub(crate) fn new(
        native: &[DesignComponentOccurrence],
        external: &[crate::records::xref::XrefReference],
        definitions: &[cadmpeg_ir::products::ProductDefinition],
        occurrences: &[Occurrence],
        scopes: &[DesignParameterScope],
    ) -> Self {
        let parents = crate::tree::parent_ids(definitions, occurrences);
        let inserts = scopes
            .iter()
            .filter_map(|scope| {
                let key = scope
                    .component_insert_construction()?
                    .occurrence_key
                    .as_ref()?;
                Some((
                    scope.id.as_str(),
                    (crate::ids::native_stream(&scope.id)?, key.value.as_str()),
                ))
            })
            .collect::<BTreeMap<_, _>>();
        let unplaced_external = external
            .iter()
            .filter(|reference| !crate::xref::has_projected_placement(reference, occurrences))
            .map(|reference| reference.id.clone())
            .collect();
        let external_ids = external
            .iter()
            .map(|reference| reference.id.as_str())
            .collect::<BTreeSet<_>>();
        let projected_occurrence_is_external = occurrences
            .iter()
            .map(|occurrence| {
                let external = occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .is_some_and(|id| external_ids.contains(id));
                (occurrence.id.clone(), external)
            })
            .collect();
        let carriers = native
            .iter()
            .map(|carrier| (carrier.id.as_str(), carrier))
            .collect::<BTreeMap<_, _>>();
        let external = external
            .iter()
            .filter_map(|reference| {
                let source = reference.placement_source.as_ref()?;
                let guid = source.occurrence_guid.as_ref()?;
                Some((reference.id.as_str(), (source.stream.as_str(), guid)))
            })
            .collect::<BTreeMap<_, _>>();
        let instances = occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect::<BTreeMap<_, _>>();
        let sourced = sourced_instances(native, occurrences, &parents);
        let mut paths = InstancePaths::new();
        let mut sourced_paths = InstancePaths::new();
        for leaf in occurrences {
            let mut keys = Vec::new();
            let mut current = leaf;
            let mut stream = None;
            for _ in 0..=occurrences.len() {
                let identity = current
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .and_then(|id| {
                        carriers
                            .get(id)
                            .and_then(|carrier| {
                                crate::ids::native_stream(&carrier.id)
                                    .map(|stream| (stream, carrier.occurrence_guid.as_str()))
                            })
                            .or_else(|| {
                                external
                                    .get(id)
                                    .map(|(stream, guid)| (*stream, guid.as_str()))
                            })
                            .or_else(|| inserts.get(id).copied())
                    });
                if let Some((source_stream, key)) = identity {
                    if stream.is_some_and(|stream| stream != source_stream) {
                        break;
                    }
                    stream = Some(source_stream);
                    keys.push(key.to_ascii_lowercase());
                }
                let Some(parent) = parents.get(&current.id) else {
                    break;
                };
                let Some(parent) = instances.get(parent) else {
                    break;
                };
                current = parent;
            }
            let Some(stream) = stream else {
                continue;
            };
            keys.reverse();
            if keys.is_empty() {
                continue;
            }
            let paths = if sourced.contains(&leaf.id) {
                &mut sourced_paths
            } else {
                &mut paths
            };
            // An operand path starts at an occurrence of the component that
            // stores it, so every chain suffix ending at this leaf selects it.
            for start in 1..keys.len() {
                Self::insert(paths, stream, keys[start..].to_vec(), &leaf.id);
            }
            Self::insert(paths, stream, keys, &leaf.id);
        }
        for (path, id) in sourced_paths {
            paths.entry(path).or_insert(id);
        }
        Self {
            paths,
            sourced,
            unplaced_external,
            projected_occurrence_is_external,
        }
    }

    /// The occurrences below a fixed frame with a source reference.
    pub(crate) fn sourced(&self) -> &BTreeSet<OccurrenceId> {
        &self.sourced
    }

    fn insert(paths: &mut InstancePaths, stream: &str, keys: Vec<String>, id: &OccurrenceId) {
        paths
            .entry((stream.to_owned(), keys))
            .and_modify(|value| {
                if value.as_ref() != Some(id) {
                    *value = None;
                }
            })
            .or_insert_with(|| Some(id.clone()));
    }

    pub(crate) fn requires_external_binding(&self, stream: &str) -> bool {
        self.unplaced_external
            .iter()
            .any(|reference| crate::ids::same_native_occurrence(reference, stream))
    }

    /// Keys left after an external occurrence continue inside its member, which
    /// the archive merge binds. Keys left after a local occurrence can name a
    /// reference that this document omitted.
    pub(crate) fn refuses_residual_keys(
        &self,
        stream: &str,
        occurrence: &OccurrenceId,
        require_complete_local_path: bool,
    ) -> bool {
        (require_complete_local_path || self.requires_external_binding(stream))
            && self.projected_occurrence_is_external.get(occurrence) != Some(&true)
    }

    pub(crate) fn has_projected_joint_operand(&self, container: &OperandContainer) -> bool {
        match container {
            OperandContainer::Root => true,
            OperandContainer::Occurrence { occurrence, .. } => self
                .projected_occurrence_is_external
                .contains_key(occurrence),
            OperandContainer::External { .. } => false,
        }
    }

    pub(crate) fn ambiguous(&self, stream: &str, keys: &[String]) -> bool {
        (1..=keys.len()).any(|count| {
            self.paths
                .get(&(stream.to_owned(), keys[..count].to_vec()))
                .is_some_and(Option::is_none)
        })
    }

    pub(crate) fn resolve_id(&self, stream: &str, id: &OccurrenceId) -> Option<OccurrenceId> {
        let key = cadmpeg_ir::ids::Identity::from(id.clone()).key();
        self.resolve(stream, &[key.as_str().to_owned()])
            .map(|(id, _)| id)
    }

    /// The expanded instance that `id` names: its own where no path starts at
    /// its key.
    pub(crate) fn expanded(&self, stream: &str, id: &OccurrenceId) -> Option<OccurrenceId> {
        let key = cadmpeg_ir::ids::Identity::from(id.clone()).key();
        if self
            .paths
            .contains_key(&(stream.to_owned(), vec![key.as_str().to_owned()]))
        {
            self.resolve_id(stream, id)
        } else {
            Some(id.clone())
        }
    }

    pub(crate) fn resolve(&self, stream: &str, keys: &[String]) -> Option<(OccurrenceId, usize)> {
        for count in (1..=keys.len()).rev() {
            if let Some(id) = self.paths.get(&(stream.to_owned(), keys[..count].to_vec())) {
                return id.clone().map(|id| (id, count));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_component_insert_occurrence_resolves_by_its_carrier_occurrence_key() {
        use crate::records::feature::assembly_features::DesignComponentInsertConstruction;
        use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
        let stream = "f3d:Design/BulkStream.dat";
        let key = "bc7c305e-42cc-4c2d-a213-063506349b08";
        let nested = "d7dd44c5-9574-4a6d-9dd2-dc82af142924";
        let scope_id = format!("{stream}:design-parameter-scope#100");
        let mut scope =
            DesignParameterScope::empty(&scope_id, DesignFeatureKind::ComponentInsert, 9);
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.construction = Some(DesignComponentInsertConstruction {
                relation_record_index: 8,
                carrier_record_index: 7,
                occurrence_identity: Some(17),
                neutron_role: "cccccccc-dddd-eeee-ffff-000000000000".into(),
                neutron_role_offset: 259,
                occurrence_key: Some(crate::records::identity::Located {
                    value: key.to_ascii_uppercase().try_into().unwrap(),
                    offset: 40,
                }),
                placement: None,
            });
        }
        let id = OccurrenceId::mint("f3d:model:occurrence#insert").unwrap();
        let mut occurrence = Occurrence::new(
            id.clone(),
            cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:occurrence#insert/unresolved")
                .unwrap(),
            Some(cadmpeg_ir::transform::Transform::identity()),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(scope_id);
        let keys = [key.to_owned(), nested.to_owned()];
        let paths = LocalOccurrencePaths::new(
            &[],
            &[],
            &[],
            std::slice::from_ref(&occurrence),
            std::slice::from_ref(&scope),
        );
        assert_eq!(paths.resolve(stream, &keys), Some((id, 1)));
        assert_eq!(
            LocalOccurrencePaths::new(&[], &[], &[], std::slice::from_ref(&occurrence), &[])
                .resolve(stream, &keys),
            None
        );
    }

    #[test]
    fn residual_keys_are_refused_after_a_local_occurrence_only() {
        let local = OccurrenceId::mint("f3d:model:occurrence#local").unwrap();
        let external = OccurrenceId::mint("f3d:model:occurrence#external").unwrap();
        let stream = "f3d:Design/BulkStream.dat";
        let paths = LocalOccurrencePaths {
            sourced: BTreeSet::new(),
            unplaced_external: vec!["f3d:xref:reference#1".to_owned()],
            projected_occurrence_is_external: BTreeMap::from([(external.clone(), true)]),
            paths: BTreeMap::new(),
        };
        for require_complete_local_path in [false, true] {
            assert!(paths.refuses_residual_keys(stream, &local, require_complete_local_path));
            assert!(!paths.refuses_residual_keys(stream, &external, require_complete_local_path));
        }
        let without_unplaced = LocalOccurrencePaths {
            unplaced_external: Vec::new(),
            ..paths
        };
        assert!(!without_unplaced.refuses_residual_keys(stream, &local, false));
        assert!(without_unplaced.refuses_residual_keys(stream, &local, true));
        assert!(!without_unplaced.refuses_residual_keys(stream, &external, true));
    }

    #[test]
    fn an_occurrence_expands_to_the_one_instance_that_its_key_names() {
        let stream = "f3d:Design/BulkStream.dat";
        let id = |key: &str| OccurrenceId::mint(format!("f3d:model:occurrence#{key}")).unwrap();
        let paths = LocalOccurrencePaths {
            paths: BTreeMap::from([
                (
                    (stream.to_owned(), vec!["34".to_owned()]),
                    Some(id("nested")),
                ),
                ((stream.to_owned(), vec!["35".to_owned()]), None),
            ]),
            ..Default::default()
        };
        assert_eq!(paths.expanded(stream, &id("34")), Some(id("nested")));
        assert_eq!(paths.expanded(stream, &id("35")), None);
        assert_eq!(paths.expanded(stream, &id("36")), Some(id("36")));
    }

    #[test]
    fn external_occurrence_keys_select_repeated_targets_in_their_source_stream() {
        let key_a = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let key_b = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        let sources = [
            ("f3d:Design/BulkStream.dat", key_a),
            ("f3d:Design/BulkStream.dat", key_b),
            ("f3d:OtherDesign/BulkStream.dat", key_a),
        ];
        let table = crate::xref::XrefTable {
            references: sources
                .iter()
                .enumerate()
                .map(|(index, (stream, key))| {
                    json::from_value(cadmpeg_core::json!({
                        "id":format!("f3d:xref:reference#{index}"), "ordinal":index,
                        "from":"root.f3d", "relative_path":"part.f3d",
                        "neutron_role":"same-role", "neutron_data":"",
                        "placement_source": {
                            "stream":stream, "carrier_record_index":100 + index,
                            "occurrence_guid":key.to_ascii_uppercase()
                        }
                    }))
                    .unwrap()
                })
                .collect(),
            ..Default::default()
        };
        let occurrences = table
            .references
            .iter()
            .map(|reference| {
                let mut occurrence = Occurrence::new(
                    crate::ids::neutral_xref_occurrence_id(reference.ordinal, 0),
                    crate::xref::document_definition_id("part.f3d"),
                    Some(cadmpeg_ir::transform::Transform::identity()),
                );
                occurrence.native_ref = cadmpeg_ir::native::native_record_id(reference.id.clone());
                occurrence
            })
            .collect::<Vec<_>>();
        let paths = LocalOccurrencePaths::new(&[], &table.references, &[], &occurrences, &[]);
        for ((stream, key), occurrence) in sources.iter().zip(&occurrences) {
            assert_eq!(
                paths.resolve(stream, &[(*key).to_owned()]),
                Some((occurrence.id.clone(), 1))
            );
        }
        assert!(paths
            .resolve("f3d:OtherDesign/BulkStream.dat", &[key_b.to_owned()])
            .is_none());
        assert!(paths
            .resolve("f3d:Design/BulkStream.dat", &["same-role".to_owned()])
            .is_none());
        let mut nested = occurrences.clone();
        let definitions = crate::tree::owned_by(&mut nested, &[None, Some(2), None]);
        let nested_paths =
            LocalOccurrencePaths::new(&[], &table.references, &definitions, &nested, &[]);
        assert_eq!(
            nested_paths.resolve(sources[1].0, &[key_b.to_owned()]),
            Some((nested[1].id.clone(), 1))
        );
        assert!(nested_paths
            .resolve(sources[2].0, &[key_b.to_owned()])
            .is_none());
        let key_c = "cccccccc-cccc-cccc-cccc-cccccccccccc";
        let mut table = table;
        table.references[2] = json::from_value(cadmpeg_core::json!({
            "id":"f3d:xref:reference#2", "ordinal":2,
            "from":"root.f3d", "relative_path":"part.f3d",
            "neutron_role":"same-role", "neutron_data":"",
            "placement_source": {
                "stream":sources[0].0, "carrier_record_index":102,
                "occurrence_guid":key_c.to_ascii_uppercase()
            }
        }))
        .unwrap();
        let mut chain = occurrences.clone();
        let definitions = crate::tree::owned_by(&mut chain, &[None, Some(0), Some(1)]);
        let chain_paths =
            LocalOccurrencePaths::new(&[], &table.references, &definitions, &chain, &[]);
        let stream = sources[0].0;
        let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            chain_paths.resolve(stream, &keys(&[key_b, key_c, "dddd"])),
            Some((chain[2].id.clone(), 2))
        );
        assert_eq!(
            chain_paths.resolve(stream, &keys(&[key_a, key_b, key_c])),
            Some((chain[2].id.clone(), 3))
        );
        assert_eq!(
            chain_paths.resolve(stream, &keys(&[key_b])),
            Some((chain[1].id.clone(), 1))
        );
        let mut repeated = chain.clone();
        let mut second = chain[2].clone();
        second.id = OccurrenceId::mint("f3d:model:occurrence#second-c").unwrap();
        repeated.push(second);
        let definitions = crate::tree::owned_by(&mut repeated, &[None, Some(0), Some(1), None]);
        let repeated_paths =
            LocalOccurrencePaths::new(&[], &table.references, &definitions, &repeated, &[]);
        assert!(repeated_paths.ambiguous(stream, &keys(&[key_c])));
        assert_eq!(
            repeated_paths.resolve(stream, &keys(&[key_b, key_c])),
            Some((chain[2].id.clone(), 2))
        );
        let encoded = json::to_value(&table.references[0]).unwrap();
        let retained: crate::records::xref::XrefReference =
            json::from_value(encoded.clone()).unwrap();
        assert_eq!(retained, table.references[0]);
        let mut invalid = encoded;
        invalid["placement_source"]["occurrence_guid"] = cadmpeg_core::json!("part.f3d");
        assert!(json::from_value::<crate::records::xref::XrefReference>(invalid).is_err());
    }
}
