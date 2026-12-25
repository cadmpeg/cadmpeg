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
/// instances of its stream that stand in front of it. A record without closing
/// references states the chain by the numbers of its occurrences.
pub(crate) fn occurrence_chain(
    path: &DesignComponentPath,
    components: &StreamComponents,
) -> Option<Vec<u64>> {
    let mut chain = super::closing_references(path)?;
    if chain.is_empty() {
        chain = super::closing_numbers(path)?
            .iter()
            .map(|number| components.occurrence_numbers.get(number).copied())
            .collect::<Option<_>>()?;
    }
    let outermost = chain
        .iter()
        .position(|record| !components.root_instances.contains(record))?;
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

/// The move that a superseded occurrence chain is from before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Supersession {
    /// The occurrence itself moved into another component; the chain states
    /// occurrence numbers.
    OccurrenceMoved,
    /// A containing occurrence moved, or the chain states references. The age
    /// of the record is assumed (DR-1244).
    Assumed,
}

/// Component-path carriers, by Design stream and carrier record, whose stored
/// occurrence chain is not the present containing chain.
#[derive(Default)]
pub(crate) struct ChainFindings<'a> {
    pub(crate) superseded: BTreeMap<(&'a str, u64), Supersession>,
    /// The closing run states references or numbers that give no chain of local
    /// occurrences to the target.
    pub(crate) unresolved_chains: BTreeSet<(&'a str, u64)>,
}

/// Compare the stored occurrence chain of each path with the component
/// structure.
pub(crate) fn chain_findings<'a>(
    paths: &'a [DesignComponentPath],
    occurrences: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
) -> ChainFindings<'a> {
    let mut findings = ChainFindings::default();
    if paths.is_empty() {
        return findings;
    }
    let carriers = carriers_by_record(occurrences);
    for path in paths {
        let Some(stream) = crate::ids::native_stream(&path.id) else {
            continue;
        };
        let key = (stream, path.carrier_record_index);
        let numbered = closes_with_numbers(path);
        let sits = components
            .get(stream)
            .and_then(|components| chain_sits(path, stream, components, &carriers));
        match sits {
            Some(ChainSits {
                containers: true,
                target: true,
            }) => {}
            Some(ChainSits { containers, .. }) => {
                let supersession = if numbered && containers {
                    Supersession::OccurrenceMoved
                } else {
                    Supersession::Assumed
                };
                findings.superseded.insert(key, supersession);
            }
            None if states_chain(path) => {
                findings.unresolved_chains.insert(key);
            }
            None => {}
        }
    }
    findings
}

/// The component-path carriers whose stored occurrence chain is superseded, by
/// Design stream and carrier record.
pub(crate) fn superseded_paths<'a>(
    paths: &'a [DesignComponentPath],
    occurrences: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
) -> BTreeMap<(&'a str, u64), Supersession> {
    chain_findings(paths, occurrences, components).superseded
}

/// Whether the closing run of `path` states a reference or a number.
fn states_chain(path: &DesignComponentPath) -> bool {
    super::closing_run(path)
        .and_then(|mut run| run.u32_le())
        .is_some_and(|references| references != 0)
        || closes_with_numbers(path)
}

/// Whether `path` closes without references and with occurrence numbers.
fn closes_with_numbers(path: &DesignComponentPath) -> bool {
    super::closing_references(path).is_some_and(|references| references.is_empty())
        && super::closing_numbers(path).is_some_and(|numbers| !numbers.is_empty())
}

/// Whether the occurrences of a chain sit in the components that the
/// occurrences before them place.
struct ChainSits {
    /// Every containing occurrence does.
    containers: bool,
    /// The target does.
    target: bool,
}

/// Compare the chain of `path` with the component structure.
///
/// The chain lists occurrence carriers from the root component to the target
/// (spec §1.4, "Local component paths of any length"). `None` where one of its
/// records is no occurrence carrier or the last one is not the target.
fn chain_sits(
    path: &DesignComponentPath,
    stream: &str,
    components: &StreamComponents,
    carriers: &BTreeMap<(&str, u64), &DesignComponentOccurrence>,
) -> Option<ChainSits> {
    let chain = occurrence_chain(path, components)?;
    let (last, containing) = chain.split_last()?;
    let root = components
        .roots
        .get(&components.root_component?)?
        .root_entity;
    let (holder, containers) = follow_chain(
        containing.iter().copied(),
        Some(root),
        (stream, components),
        carriers,
    )?;
    let target = *carriers.get(&(stream, *last))?;
    components.roots.get(&target.component_record_index)?;
    names_target(path, target).then_some(ChainSits {
        containers,
        target: target.owner_entity == holder,
    })
}

/// Whether the elements of `path` name `carrier` and its component.
fn names_target(path: &DesignComponentPath, carrier: &DesignComponentOccurrence) -> bool {
    let names = |kind, record_index| {
        path.elements
            .iter()
            .any(|element| element.kind == kind && element.record_index == record_index)
    };
    names(Kind::Component, carrier.component_record_index)
        && names(Kind::Occurrence, u64::from(carrier.record_index))
}

/// The pose of the one two-element component path that names `carrier`, unless
/// the occurrence chain of that path is superseded.
pub(crate) fn current_pose<'c>(
    carrier: &'c DesignComponentOccurrence,
    superseded: &BTreeMap<(&str, u64), Supersession>,
) -> Option<&'c crate::records::xref::XrefCurrentPose> {
    let stream = crate::ids::native_stream(&carrier.id)?;
    carrier
        .current_pose
        .as_ref()
        .filter(|pose| !superseded.contains_key(&(stream, pose.carrier_record_index)))
}

/// The carriers, by native record, that have a two-element component path and no
/// pose from a record: that path is superseded, and no record with a chain that
/// is not superseded has the carrier as its target.
pub(crate) fn superseded_poses(
    paths: &[DesignComponentPath],
    occurrences: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
) -> BTreeSet<String> {
    let superseded = superseded_paths(paths, occurrences, components);
    if superseded.is_empty() {
        return BTreeSet::new();
    }
    let posed = |carrier: &DesignComponentOccurrence| {
        paths.iter().any(|path| {
            crate::ids::native_stream(&path.id).is_some_and(|stream| {
                crate::ids::native_stream(&carrier.id) == Some(stream)
                    && !superseded.contains_key(&(stream, path.carrier_record_index))
            }) && names_target(path, carrier)
        })
    };
    occurrences
        .iter()
        .filter(|carrier| {
            carrier.current_pose.is_some()
                && current_pose(carrier, &superseded).is_none()
                && !posed(carrier)
        })
        .map(|carrier| carrier.id.clone())
        .collect()
}

/// Mark each current pose whose component path has a superseded occurrence
/// chain.
pub(crate) fn mark_superseded(
    occurrences: &mut [DesignComponentOccurrence],
    paths: &[DesignComponentPath],
    components: &BTreeMap<String, StreamComponents>,
) {
    let superseded = superseded_paths(paths, occurrences, components);
    for occurrence in occurrences {
        let applies = current_pose(occurrence, &superseded).is_some();
        if let Some(pose) = &mut occurrence.current_pose {
            pose.superseded = !applies;
        }
    }
}

#[derive(Default)]
pub(crate) struct LocalOccurrencePaths {
    paths: BTreeMap<(String, Vec<String>), Option<OccurrenceId>>,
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
        let mut result = Self {
            unplaced_external,
            projected_occurrence_is_external,
            ..Self::default()
        };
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
            // An operand path starts at an occurrence of the component that
            // stores it, so every chain suffix ending at this leaf selects it.
            for start in 1..keys.len() {
                result.insert(stream, keys[start..].to_vec(), &leaf.id);
            }
            result.insert(stream, keys, &leaf.id);
        }
        result
    }

    fn insert(&mut self, stream: &str, keys: Vec<String>, id: &OccurrenceId) {
        self.paths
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
