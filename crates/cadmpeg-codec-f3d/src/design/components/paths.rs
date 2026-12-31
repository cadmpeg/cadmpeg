// SPDX-License-Identifier: Apache-2.0
//! Resolve native occurrence paths to expanded local instances.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use crate::design::decode::components::StreamComponents;
use cadmpeg_f3d_native::records::component_path::{
    DesignComponentPath, DesignComponentPathClosingChain, DesignComponentPathElementKind as Kind,
};
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_joint::OperandContainer;

pub(crate) fn occurrence_chain(
    path: &DesignComponentPath,
    components: &StreamComponents,
) -> Option<Vec<u64>> {
    occurrence_chain_from_closing(path.closing_chain.as_ref()?, components)
}

fn occurrence_chain_from_closing(
    closing: &DesignComponentPathClosingChain,
    components: &StreamComponents,
) -> Option<Vec<u64>> {
    let mut chain = match closing {
        DesignComponentPathClosingChain::Records { records } => records.clone(),
        DesignComponentPathClosingChain::Numbers { numbers } => numbers
            .iter()
            .map(|number| components.occurrence_numbers.get(number).copied())
            .collect::<Option<_>>()?,
        DesignComponentPathClosingChain::Unresolved => return None,
    };
    let outermost = chain
        .iter()
        .position(|record| !components.root_instances.contains(record))?;
    chain.drain(..outermost);
    Some(chain)
}

pub(crate) fn carriers_by_record(
    occurrences: &[DesignComponentOccurrence],
) -> BTreeMap<(&str, u64), &DesignComponentOccurrence> {
    occurrences
        .iter()
        .filter_map(|carrier| {
            let stream = cadmpeg_f3d_native::ids::native_stream(&carrier.id)?;
            Some(((stream, u64::from(carrier.record_index)), carrier))
        })
        .collect()
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Supersession {
    OccurrenceMoved,
    /// A containing occurrence moved, or the chain states references. The age
    /// of the record is assumed (DR-1244).
    Assumed,
}

#[derive(Default)]
pub(crate) struct ChainFindings<'a> {
    pub(crate) superseded: BTreeMap<(&'a str, u64), Supersession>,
    pub(crate) unresolved_chains: BTreeSet<(&'a str, u64)>,
    /// The carriers whose chain leaves its containers after a fixed frame with
    /// a source reference. They are assumed to keep their pose.
    pub(crate) kept: BTreeSet<(&'a str, u64)>,
}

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
        let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&path.id) else {
            continue;
        };
        let key = (stream, path.carrier_record_index);
        let closing = path.closing_chain.as_ref();
        let sits = components
            .get(stream)
            .and_then(|components| chain_sits(path, closing?, stream, components, &carriers));
        match sits {
            Some(ChainSits {
                containers: true,
                target: true,
                ..
            }) => {}
            Some(ChainSits { sourced: true, .. }) => {
                findings.kept.insert(key);
            }
            Some(ChainSits { containers, .. }) => {
                let numbered = matches!(
                    closing,
                    Some(DesignComponentPathClosingChain::Numbers { .. })
                );
                let supersession = if numbered && containers {
                    Supersession::OccurrenceMoved
                } else {
                    Supersession::Assumed
                };
                findings.superseded.insert(key, supersession);
            }
            None if closing.is_some() => {
                findings.unresolved_chains.insert(key);
            }
            None => {}
        }
    }
    findings
}

pub(crate) fn superseded_paths<'a>(
    paths: &'a [DesignComponentPath],
    occurrences: &[DesignComponentOccurrence],
    components: &BTreeMap<String, StreamComponents>,
) -> BTreeMap<(&'a str, u64), Supersession> {
    chain_findings(paths, occurrences, components).superseded
}

struct ChainSits {
    containers: bool,
    target: bool,
    /// A containing occurrence is a fixed frame with a source reference.
    sourced: bool,
}

/// Compare the chain of `path` with the component structure.
///
/// The chain lists occurrence carriers from the root component to the target
/// (spec §1.4, "Local component paths of any length"). `None` where one of its
/// records is no occurrence carrier or the last one is not the target.
fn chain_sits(
    path: &DesignComponentPath,
    closing: &DesignComponentPathClosingChain,
    stream: &str,
    components: &StreamComponents,
    carriers: &BTreeMap<(&str, u64), &DesignComponentOccurrence>,
) -> Option<ChainSits> {
    let chain = occurrence_chain_from_closing(closing, components)?;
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
        sourced: passes_sourced_frame(containing, stream, carriers),
    })
}

fn names_target(path: &DesignComponentPath, carrier: &DesignComponentOccurrence) -> bool {
    let names = |kind, record_index| {
        path.elements
            .iter()
            .any(|element| element.kind == kind && element.record_index == record_index)
    };
    names(Kind::Component, carrier.component_record_index)
        && names(Kind::Occurrence, u64::from(carrier.record_index))
}

pub(crate) fn current_pose<'c>(
    carrier: &'c DesignComponentOccurrence,
    superseded: &BTreeMap<(&str, u64), Supersession>,
) -> Option<&'c cadmpeg_f3d_native::records::xref::XrefCurrentPose> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&carrier.id)?;
    carrier
        .current_pose
        .as_ref()
        .filter(|pose| !superseded.contains_key(&(stream, pose.carrier_record_index)))
}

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
            cadmpeg_f3d_native::ids::native_stream(&path.id).is_some_and(|stream| {
                cadmpeg_f3d_native::ids::native_stream(&carrier.id) == Some(stream)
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
    paths: std::collections::HashMap<(String, Vec<String>), Option<OccurrenceId>>,
    unplaced_external: Vec<String>,
    projected_occurrence_is_external: BTreeMap<OccurrenceId, bool>,
    /// The paths of a rigid group, where the design has an insert with a key:
    /// without the keys that yield, and with each insert as a local occurrence.
    settled: Option<Box<LocalOccurrencePaths>>,
}

impl LocalOccurrencePaths {
    pub(crate) fn new(
        native: &[DesignComponentOccurrence],
        external: &[cadmpeg_f3d_native::records::xref::XrefReference],
        definitions: &[cadmpeg_ir::products::ProductDefinition],
        occurrences: &[Occurrence],
        scopes: &[DesignParameterScope],
    ) -> Self {
        let parents = crate::tree::parent_ids(definitions, occurrences);
        let operand_keys = crate::tree::operand_keys::OperandKeys::new(native, external, scopes)
            .among(occurrences);
        let inserted = scopes
            .iter()
            .filter_map(crate::tree::operand_keys::insert_key)
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>();
        let mut paths = Self::with_keys(&operand_keys, external, &inserted, &parents, occurrences);
        if !inserted.is_empty() {
            let settled = operand_keys.settled();
            paths.settled = Some(Box::new(Self::with_keys(
                settled.as_ref().unwrap_or(&operand_keys),
                external,
                &BTreeSet::new(),
                &parents,
                occurrences,
            )));
        }
        paths
    }

    /// The paths that bind the operands of `scope`. A rigid group moves its
    /// members, so it uses no key that yields.
    pub(crate) fn of_scope(&self, scope: &DesignParameterScope) -> &Self {
        self.settled
            .as_deref()
            .filter(|_| crate::design::assembly::rigid_as_built_scope(scope))
            .unwrap_or(self)
    }

    fn with_keys(
        operand_keys: &crate::tree::operand_keys::OperandKeys<'_>,
        external: &[cadmpeg_f3d_native::records::xref::XrefReference],
        inserted: &BTreeSet<&str>,
        parents: &BTreeMap<OccurrenceId, OccurrenceId>,
        occurrences: &[Occurrence],
    ) -> Self {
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
                    .is_some_and(|id| external_ids.contains(id) || inserted.contains(id));
                (occurrence.id.clone(), external)
            })
            .collect();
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
                if let Some((Some(source_stream), key)) = operand_keys.native_with_stream(current) {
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
            for start in 1..keys.len() {
                result.insert(stream, keys[start..].to_vec(), &leaf.id);
            }
            result.insert(stream, keys, &leaf.id);
        }
        result
    }

    fn insert(&mut self, stream: &str, keys: Vec<String>, id: &OccurrenceId) {
        cadmpeg_core::collections::insert_consistent(
            &mut self.paths,
            (stream.to_owned(), keys),
            id.clone(),
        );
    }

    pub(crate) fn requires_external_binding(&self, stream: &str) -> bool {
        self.unplaced_external
            .iter()
            .any(|reference| cadmpeg_f3d_native::ids::same_native_occurrence(reference, stream))
    }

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
        use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction;
        use cadmpeg_f3d_native::records::feature::scope::{
            DesignFeatureKind, DesignScopePayloadMut,
        };
        let stream = "f3d:Design/BulkStream.dat";
        let key = "bc7c305e-42cc-4c2d-a213-063506349b08";
        let nested = "d7dd44c5-9574-4a6d-9dd2-dc82af142924";
        let scope_id = format!("{stream}:design-parameter-scope#100");
        let mut scope =
            DesignParameterScope::try_empty(&scope_id, DesignFeatureKind::ComponentInsert, 9)
                .unwrap();
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.construction = Some(DesignComponentInsertConstruction {
                relation_record_index: 8,
                carrier_record_index: 7,
                occurrence_identity: Some(17),
                neutron_role: "cccccccc-dddd-eeee-ffff-000000000000".into(),
                neutron_role_offset: 259,
                occurrence_key: Some(cadmpeg_f3d_native::records::identity::Located {
                    value: key.to_ascii_uppercase().try_into().unwrap(),
                    offset: 40,
                }),
                carrier_moved: false,
                key_yields: false,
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
        assert!(!paths.refuses_residual_keys(stream, &id, true));
        assert_eq!(paths.resolve(stream, &keys), Some((id.clone(), 1)));
        let mut partly_read = scope.clone();
        if let DesignScopePayloadMut::ComponentInsert(slot) = partly_read.payload_mut() {
            slot.construction = None;
            slot.unresolved_placement = Some(
                json::from_value(cadmpeg_core::json!({
                    "occurrence_identity": 17,
                    "matrix": null,
                    "carrier_record_index": 7,
                    "occurrence_key": {"value": key, "offset": 40}
                }))
                .unwrap(),
            );
        }
        assert_eq!(
            LocalOccurrencePaths::new(
                &[],
                &[],
                &[],
                std::slice::from_ref(&occurrence),
                std::slice::from_ref(&partly_read),
            )
            .resolve(stream, &keys),
            Some((id, 1))
        );
        assert_eq!(
            LocalOccurrencePaths::new(&[], &[], &[], std::slice::from_ref(&occurrence), &[])
                .resolve(stream, &keys),
            None
        );
    }

    #[test]
    fn a_rigid_group_scope_gets_the_paths_without_the_keys_that_yield() {
        let stream = "f3d:Design/BulkStream.dat";
        let key = "bc7c305e-42cc-4c2d-a213-063506349b08";
        let group = crate::test_support::rigid_group_fixture::rigid_scope(
            &format!("{stream}:design-parameter-scope#100"),
            None,
        );
        for (yields, group_reaches) in [(true, false), (false, true)] {
            let insert = crate::test_support::keyed_insert(stream, (200, 201), key, yields);
            let mut occurrence = Occurrence::new(
                OccurrenceId::mint("f3d:model:occurrence#insert").unwrap(),
                crate::xref::document_definition_id("part.f3d"),
                None,
            );
            occurrence.native_ref = cadmpeg_ir::native::native_record_id(insert.id.clone());
            let paths = LocalOccurrencePaths::new(
                &[],
                &[],
                &[],
                std::slice::from_ref(&occurrence),
                std::slice::from_ref(&insert),
            );
            let keys = [key.to_owned()];
            let expected = Some((occurrence.id.clone(), 1));
            assert_eq!(paths.of_scope(&insert).resolve(stream, &keys), expected);
            assert_eq!(
                paths.of_scope(&group).resolve(stream, &keys),
                expected.filter(|_| group_reaches)
            );
            for (scope, refused) in [(&insert, false), (&group, true)] {
                let paths = paths.of_scope(scope);
                assert_eq!(
                    paths.refuses_residual_keys(stream, &occurrence.id, true),
                    refused
                );
            }
        }
    }

    #[test]
    fn an_insert_gives_its_key_to_the_reference_of_its_carrier() {
        use cadmpeg_f3d_native::records::feature::scope::{
            DesignFeatureKind, DesignScopePayloadMut,
        };
        let stream = "f3d:Design/BulkStream.dat";
        let key = "bc7c305e-42cc-4c2d-a213-063506349b08";
        let role = "cccccccc-dddd-eeee-ffff-000000000000";
        let mut scope = DesignParameterScope::try_empty(
            &format!("{stream}:design-parameter-scope#100"),
            DesignFeatureKind::ComponentInsert,
            9,
        )
        .unwrap();
        if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
            slot.construction = Some(
                json::from_value(cadmpeg_core::json!({
                    "relation_record_index": 8, "carrier_record_index": 7,
                    "neutron_role": role, "neutron_role_offset": 259,
                    "occurrence_key": key, "occurrence_key_offset": 40, "key_yields": true,
                    "transform": cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
                }))
                .unwrap(),
            );
        }
        let reference =
            |own: Option<&str>, pose: f64| -> cadmpeg_f3d_native::records::xref::XrefReference {
                let mut reference: cadmpeg_f3d_native::records::xref::XrefReference =
                    json::from_value(cadmpeg_core::json!({
                        "id": "f3d:xref:reference#0", "ordinal": 0,
                        "from": "root.f3d", "relative_path": "part.f3d",
                        "neutron_role": role, "neutron_data": "",
                        "placement_source": {"stream": stream, "carrier_record_index": 7}
                    }))
                    .unwrap();
                reference.placement_source.as_mut().unwrap().occurrence_guid =
                    own.map(|own| own.to_owned().try_into().unwrap());
                reference.transform = Some(
                    [
                        [1.0, 0.0, 0.0, pose],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ]
                    .try_into()
                    .unwrap(),
                );
                reference
            };
        let occurrence = |id: &str, native: &str| {
            let mut occurrence = Occurrence::new(
                OccurrenceId::mint(id).unwrap(),
                crate::xref::document_definition_id("part.f3d"),
                Some(cadmpeg_ir::transform::Transform::identity()),
            );
            occurrence.native_ref = cadmpeg_ir::native::native_record_id(native.to_owned());
            occurrence
        };
        let referenced = occurrence("f3d:model:occurrence#xref-0-0", "f3d:xref:reference#0");
        let inserted = occurrence("f3d:model:occurrence#insert", &scope.id);
        let references = [reference(None, 0.0), {
            let mut second = reference(None, 0.0);
            second.id = "f3d:xref:reference#1".into();
            second
        }];
        assert_eq!(
            LocalOccurrencePaths::new(
                &[],
                &references,
                &[],
                std::slice::from_ref(&inserted),
                std::slice::from_ref(&scope),
            )
            .resolve(stream, &[key.to_owned()]),
            None
        );
        for (reference, occurrences) in [
            (reference(None, 0.0), vec![referenced.clone()]),
            (
                reference(Some(key), 5.0),
                vec![referenced.clone(), inserted],
            ),
        ] {
            let paths = LocalOccurrencePaths::new(
                &[],
                std::slice::from_ref(&reference),
                &[],
                &occurrences,
                std::slice::from_ref(&scope),
            );
            assert_eq!(
                paths.resolve(stream, &[key.to_owned()]),
                Some((referenced.id.clone(), 1))
            );
        }
    }

    #[test]
    fn residual_keys_are_refused_after_a_local_occurrence_only() {
        let local = OccurrenceId::mint("f3d:model:occurrence#local").unwrap();
        let external = OccurrenceId::mint("f3d:model:occurrence#external").unwrap();
        let stream = "f3d:Design/BulkStream.dat";
        let paths = LocalOccurrencePaths {
            unplaced_external: vec!["f3d:xref:reference#1".to_owned()],
            projected_occurrence_is_external: BTreeMap::from([(external.clone(), true)]),
            paths: std::collections::HashMap::new(),
            settled: None,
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
                    cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(reference.ordinal, 0),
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
        let retained: cadmpeg_f3d_native::records::xref::XrefReference =
            json::from_value(encoded.clone()).unwrap();
        assert_eq!(retained, table.references[0]);
        let mut invalid = encoded;
        invalid["placement_source"]["occurrence_guid"] = cadmpeg_core::json!("part.f3d");
        assert!(
            json::from_value::<cadmpeg_f3d_native::records::xref::XrefReference>(invalid).is_err()
        );
    }
}
