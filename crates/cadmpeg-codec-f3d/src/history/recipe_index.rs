// SPDX-License-Identifier: Apache-2.0
//! Index persistent recipe selectors once per immutable history snapshot.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, FamilySlots};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::sync::OnceLock;

pub(super) struct ReferenceLaneFaces {
    pub(super) faces: Vec<cadmpeg_ir::ids::FaceId>,
    pub(super) disjoint_names: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NameReferences {
    Union,
    Common,
}

pub(super) fn reference_lane_faces(
    lane: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
) -> ReferenceLaneFaces {
    reference_lane_faces_by(lane, NameReferences::Union)
}

/// Whether the distinct `selector_offset` groups of `lane` share no face.
pub(super) fn lane_names_disjoint(
    lane: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
) -> bool {
    let mut first_selector: Option<u64> = None;
    let mut multiple_selectors = false;
    for reference in lane {
        if crate::design::face_resolve::effective_faces(reference).is_empty() {
            continue;
        }
        match first_selector {
            None => first_selector = Some(reference.selector_offset),
            Some(first) if first != reference.selector_offset => {
                multiple_selectors = true;
                break;
            }
            Some(_) => {}
        }
    }
    multiple_selectors && reference_lane_faces(lane).disjoint_names
}

pub(super) fn reference_lane_faces_by(
    lane: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
    combine: NameReferences,
) -> ReferenceLaneFaces {
    let mut references: FastMap<u64, Vec<&[cadmpeg_ir::ids::FaceId]>> = FastMap::default();
    for reference in lane {
        references
            .entry(reference.selector_offset)
            .or_default()
            .push(crate::design::face_resolve::effective_faces(reference));
    }
    let mut offsets: Vec<u64> = references.keys().copied().collect();
    if offsets.len() > 1 {
        offsets.sort_unstable();
    }
    let mut names = offsets
        .into_iter()
        .filter_map(|offset| references.remove(&offset))
        .map(|references| name_faces(&references, combine))
        .filter(|faces| !faces.is_empty());
    let mut faces = names.next().unwrap_or_default();
    let mut union = faces.clone();
    let mut union_set: Option<FastSet<cadmpeg_ir::ids::FaceId>> = None;
    for name in names {
        if name.len() > 8 && faces.len() > 4 {
            let name_set: FastSet<&str> =
                name.iter().map(cadmpeg_ir::ids::FaceId::as_str).collect();
            faces.retain(|face| name_set.contains(face.as_str()));
        } else {
            faces.retain(|face| name.contains(face));
        }
        if union.len() > 8 || name.len() > 8 {
            let seen = union_set.get_or_insert_with(|| union.iter().cloned().collect());
            for face in name {
                if seen.insert(face.clone()) {
                    union.push(face);
                }
            }
        } else {
            for face in name {
                if !union.contains(&face) {
                    union.push(face);
                }
            }
        }
    }
    let disjoint_names = faces.is_empty() && !union.is_empty();
    ReferenceLaneFaces {
        faces: if disjoint_names { union } else { faces },
        disjoint_names,
    }
}

fn name_faces(
    references: &[&[cadmpeg_ir::ids::FaceId]],
    combine: NameReferences,
) -> Vec<cadmpeg_ir::ids::FaceId> {
    let total: usize = references.iter().map(|group| group.len()).sum();
    let mut union: Vec<cadmpeg_ir::ids::FaceId> = Vec::new();
    if total > 12 {
        let mut seen = FastSet::default();
        for face in references.iter().copied().flatten() {
            if seen.insert(face.as_str()) {
                union.push(face.clone());
            }
        }
    } else {
        for face in references.iter().copied().flatten() {
            if !union.contains(face) {
                union.push(face.clone());
            }
        }
    }
    if combine == NameReferences::Union || references.len() <= 1 {
        return union;
    }
    let common: Vec<_> = if total > 12 {
        let sets: Vec<FastSet<&str>> = references
            .iter()
            .map(|group| group.iter().map(cadmpeg_ir::ids::FaceId::as_str).collect())
            .collect();
        union
            .iter()
            .filter(|face| sets.iter().all(|faces| faces.contains(face.as_str())))
            .cloned()
            .collect()
    } else {
        union
            .iter()
            .filter(|face| references.iter().all(|faces| faces.contains(face)))
            .cloned()
            .collect()
    };
    if common.is_empty() {
        union
    } else {
        common
    }
}

type NameWords = (u32, u32);

#[derive(Clone, Copy)]
pub(super) enum ReferenceJoin<'r> {
    Every,
    Plain,
    Named(&'r [cadmpeg_f3d_native::records::dimensions::DesignRecipeReference]),
}

fn discriminated_groups(
    tags: &cadmpeg_f3d_native::history_records::SharedVec<
        cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag,
    >,
) -> FastSet<usize> {
    let mut groups = FastSet::default();
    let mut start = 0;
    for end in 1..=tags.len() {
        let continues = tags
            .get(end)
            .zip(end.checked_sub(1).and_then(|prev| tags.get(prev)))
            .is_some_and(|(tag, prev)| {
                tag.ordinal != 0
                    && tag.entity_kind == prev.entity_kind
                    && tag.entity_ref == prev.entity_ref
            });
        if continues {
            continue;
        }
        if (start..end).any(|idx| tags[idx].discriminator != 0) {
            groups.extend(start..end);
        }
        start = end;
    }
    groups
}

pub(super) struct RecipeTopologyIndex {
    tags: cadmpeg_f3d_native::history_records::SharedVec<
        cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag,
    >,
    by_reference: FastMap<i64, Vec<usize>>,
    discriminated: OnceLock<FastSet<usize>>,
}

impl RecipeTopologyIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let live_faces = FamilySlots::new(&topology.faces);
        let live_edges = FamilySlots::new(&topology.edges);
        let mut by_reference: FastMap<i64, Vec<usize>> = FastMap::default();
        for (index, tag) in topology.persistent_subentity_tags.iter().enumerate() {
            if tag.design_references.is_empty() {
                continue;
            }
            let live = match tag.entity_kind {
                AsmHistoricalEntityKind::Face => live_faces.contains(tag.entity_ref),
                AsmHistoricalEntityKind::Edge => live_edges.contains(tag.entity_ref),
                _ => false,
            };
            if !live {
                continue;
            }
            for &reference in tag.design_references.as_ref() {
                let rows = by_reference.entry(reference).or_default();
                if rows.last() != Some(&index) {
                    rows.push(index);
                }
            }
        }
        Self {
            tags: topology.persistent_subentity_tags.clone(),
            by_reference,
            discriminated: OnceLock::new(),
        }
    }

    pub(super) fn tags(
        &self,
    ) -> &cadmpeg_f3d_native::history_records::SharedVec<
        cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag,
    > {
        &self.tags
    }

    pub(super) fn is_discriminated(&self, tag_index: usize) -> bool {
        self.discriminated
            .get_or_init(|| discriminated_groups(&self.tags))
            .contains(&tag_index)
    }

    pub(super) fn matching_tags<'b>(
        &'b self,
        token: &'b str,
        words: NameWords,
        reference: i64,
    ) -> impl Iterator<Item = usize> + 'b {
        let tags = &self.tags;
        self.by_reference
            .get(&reference)
            .into_iter()
            .flat_map(move |rows| {
                rows.iter().copied().filter(move |&idx| {
                    let tag = &tags[idx];
                    tag.token_integer == words.0
                        && tag.discriminator == words.1
                        && tag.token.as_ref() == token
                })
            })
    }

    pub(super) fn has_matching_tag(&self, token: &str, words: NameWords, reference: i64) -> bool {
        self.matching_tags(token, words, reference).next().is_some()
    }

    pub(super) fn unique_alternate_face(
        &self,
        references: &[cadmpeg_f3d_native::records::dimensions::DesignRecipeReference],
        design_reference: i32,
        active_faces: &[cadmpeg_ir::ids::FaceId],
        history_source: Option<&str>,
    ) -> Option<i64> {
        let [active] = active_faces else {
            return None;
        };
        let source_matches = active.as_str().starts_with("f3d:brep:entity#")
            || history_source.is_some_and(|source| {
                super::brep_source::active_brep_face_matches_source(active, source)
            });
        if !source_matches {
            return None;
        }
        let slot = super::body_closures::stable_ref(active.as_str())?;
        let mut selected = false;
        for reference in references
            .iter()
            .filter(|reference| reference.design_reference == i64::from(design_reference))
        {
            for tag_index in self.matching_tags(
                &reference.token,
                (reference.token_integer, reference.discriminator),
                reference.design_reference,
            ) {
                let tag = &self.tags[tag_index];
                if tag.entity_kind == AsmHistoricalEntityKind::Face
                    && tag.selector != reference.selector
                {
                    if tag.entity_ref != slot {
                        return None;
                    }
                    selected = true;
                }
            }
        }
        selected.then_some(slot)
    }

    pub(super) fn face_tags(&self, reference: i64) -> impl Iterator<Item = usize> + '_ {
        let tags = &self.tags;
        self.by_reference
            .get(&reference)
            .into_iter()
            .flat_map(move |rows| {
                rows.iter()
                    .copied()
                    .filter(move |&idx| tags[idx].entity_kind == AsmHistoricalEntityKind::Face)
            })
    }
}

#[derive(Default)]
pub(super) struct RecipeTopologyCache<'a> {
    shared: Option<std::sync::Arc<super::state_index::StateIndex>>,
    entries: FastMap<*const AsmHistoricalTopology, std::sync::Arc<RecipeTopologyIndex>>,
    inputs: std::marker::PhantomData<&'a AsmHistoricalTopology>,
}

impl<'a> RecipeTopologyCache<'a> {
    pub(super) fn with_state(state: std::sync::Arc<super::state_index::StateIndex>) -> Self {
        Self {
            shared: Some(state),
            entries: FastMap::default(),
            inputs: std::marker::PhantomData,
        }
    }

    pub(super) fn get(&mut self, topology: &'a AsmHistoricalTopology) -> &RecipeTopologyIndex {
        if let Some(state) = &self.shared {
            return state.recipe_topology(topology);
        }
        self.entries
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| std::sync::Arc::new(RecipeTopologyIndex::new(topology)))
    }
}

#[cfg(test)]
mod tests {
    use crate::history::recipe_index::RecipeTopologyCache;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology,
    };
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    #[test]
    fn alternate_face_requires_one_matching_live_face_in_both_lanes() {
        use crate::test_support::history::recipe_operand_reference;
        use cadmpeg_ir::ids::FaceId;
        let face = |slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        let tag = |entity_ref, selector, token_integer, design_reference| {
            AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref,
                selector,
                token: "7".into(),
                token_integer,
                discriminator: 0,
                design_references: vec![design_reference].into(),
                ordinal: 0,
            }
        };
        let mut reference = recipe_operand_reference(0, "7", 300, &[]);
        reference.selector = 2;
        let base = AsmHistoricalTopology {
            faces: vec![10, 20].into(),
            persistent_subentity_tags: vec![
                tag(10, 1, 0, 300),
                tag(20, 2, 0, 300),
                tag(20, 1, 8, 300),
                tag(20, 1, 0, 301),
                tag(99, 1, 0, 300),
            ]
            .into(),
            ..Default::default()
        };
        let mut cache = RecipeTopologyCache::default();
        let index = cache.get(&base);
        assert_eq!(
            index.unique_alternate_face(std::slice::from_ref(&reference), 300, &[face(10)], None),
            Some(10)
        );
        for active in [vec![], vec![face(20)], vec![face(10), face(20)]] {
            assert_eq!(
                index.unique_alternate_face(std::slice::from_ref(&reference), 300, &active, None),
                None
            );
        }
        assert_eq!(
            index.unique_alternate_face(std::slice::from_ref(&reference), 301, &[face(10)], None),
            None
        );
        let mut other_token = reference.clone();
        other_token.token = "8".into();
        assert_eq!(
            index.unique_alternate_face(&[other_token], 300, &[face(10)], None),
            None
        );
        let qualified = FaceId::mint("f3d:brep/input.smbh/brep:entity#10").unwrap();
        assert_eq!(
            index.unique_alternate_face(
                std::slice::from_ref(&reference),
                300,
                std::slice::from_ref(&qualified),
                Some("input.smbh")
            ),
            Some(10)
        );
        for source in [None, Some("other.smbh")] {
            assert_eq!(
                index.unique_alternate_face(
                    std::slice::from_ref(&reference),
                    300,
                    std::slice::from_ref(&qualified),
                    source
                ),
                None
            );
        }
        let mut ambiguous = base.clone();
        ambiguous.persistent_subentity_tags.push(tag(20, 1, 0, 300));
        assert_eq!(
            cache.get(&ambiguous).unique_alternate_face(
                std::slice::from_ref(&reference),
                300,
                &[face(10)],
                None
            ),
            None
        );
        let mut absent = base.clone();
        absent.faces = vec![20].into();
        assert_eq!(
            cache
                .get(&absent)
                .unique_alternate_face(&[reference], 300, &[face(10)], None),
            None
        );
    }

    #[test]
    fn recipe_reference_aliases_union_references_and_intersect_live_names() {
        use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
        use cadmpeg_ir::ids::FaceId;
        let face = |slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        let reference = |selector_offset, design_reference, slots: &[i64]| DesignRecipeReference {
            selector: 1,
            selector_offset,
            token: "2".into(),
            token_integer: 0,
            discriminator: 0,
            token_offset: selector_offset + 8,
            design_reference,
            design_reference_offset: selector_offset + 17,
            candidate_faces: slots.iter().map(|slot| face(*slot)).collect(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: Some(0),
        };
        let lane = [
            reference(0, 301, &[10, 20]),
            reference(0, 302, &[30]),
            reference(40, 303, &[20, 30, 40]),
        ];
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces(&lane).faces,
            [face(20), face(30)]
        );
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces(&lane[..2]).faces,
            [face(10), face(20), face(30)]
        );
        let missing = [lane[0].clone(), reference(40, 303, &[])];
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces(&missing).faces,
            [face(10), face(20)]
        );
        let conflict = [lane[0].clone(), reference(40, 303, &[40])];
        let conflict = crate::history::recipe_index::reference_lane_faces(&conflict);
        assert_eq!(conflict.faces, [face(10), face(20), face(40)]);
        assert!(conflict.disjoint_names);
        assert!(!crate::history::recipe_index::reference_lane_faces(&lane).disjoint_names);
        assert!(crate::history::recipe_index::reference_lane_faces(&[])
            .faces
            .is_empty());
    }

    #[test]
    fn persistent_name_selects_faces_that_carry_every_design_reference() {
        use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
        use cadmpeg_ir::ids::FaceId;
        let face = |slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        let reference = |selector_offset, design_reference, slots: &[i64]| DesignRecipeReference {
            selector: 1,
            selector_offset,
            token: "1".into(),
            token_integer: 0,
            discriminator: 0,
            token_offset: selector_offset + 8,
            design_reference,
            design_reference_offset: selector_offset + 17,
            candidate_faces: slots.iter().map(|slot| face(*slot)).collect(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: Some(0),
        };
        let name = [reference(0, 920, &[10]), reference(0, 934, &[10, 20, 30])];
        let lane = crate::history::recipe_index::reference_lane_faces_by(
            &name,
            super::NameReferences::Common,
        );
        assert_eq!(lane.faces, [face(10)]);
        assert!(!lane.disjoint_names);
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces(&name).faces,
            [face(10), face(20), face(30)]
        );
        let operand = [
            name[0].clone(),
            name[1].clone(),
            reference(40, 922, &[10]),
            reference(40, 934, &[10, 20, 30]),
        ];
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces_by(
                &operand,
                super::NameReferences::Common
            )
            .faces,
            [face(10)]
        );
        let split = [reference(0, 920, &[10]), reference(0, 934, &[20, 30])];
        assert_eq!(
            crate::history::recipe_index::reference_lane_faces_by(
                &split,
                super::NameReferences::Common
            )
            .faces,
            [face(10), face(20), face(30)]
        );
    }

    #[test]
    fn a_join_by_reference_alone_takes_other_attributes_only_by_name() {
        use crate::history::face_operand_history::{historical_face_id, historical_recipe_faces};
        use crate::history::recipe_index::ReferenceJoin;
        let tag = |entity_ref, ordinal, discriminator| AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref,
            selector: 1,
            token: "2".into(),
            token_integer: 0,
            discriminator,
            design_references: vec![309].into(),
            ordinal,
        };
        let topology = AsmHistoricalTopology {
            faces: vec![10, 20, 30].into(),
            persistent_subentity_tags: vec![
                tag(10, 0, 0),
                tag(20, 0, 0),
                tag(20, 1, 0x0400_0200),
                tag(30, 0, 0x0400_0200),
                tag(30, 0, 0),
            ]
            .into(),
            ..Default::default()
        };
        let mut cache = RecipeTopologyCache::default();
        let mut slots = |join| {
            historical_recipe_faces(309, &topology, &mut cache, join)
                .unwrap()
                .iter()
                .filter_map(|face| crate::history::body_closures::stable_ref(face.as_str()))
                .collect::<Vec<_>>()
        };
        let mut name = crate::test_support::history::recipe_operand_reference(0, "2", 309, &[]);
        assert_eq!(slots(ReferenceJoin::Every), [10, 20, 30]);
        assert_eq!(slots(ReferenceJoin::Plain), [10, 30]);
        let unbound = [name.clone()];
        assert_eq!(slots(ReferenceJoin::Named(&unbound)), [10, 30]);
        name.candidate_faces = vec![historical_face_id(20).unwrap()];
        let bound = [name];
        assert_eq!(slots(ReferenceJoin::Named(&bound)), [10, 20, 30]);
    }

    #[test]
    fn flat_recipe_topology_index_matches_linear_scan_in_sorted_and_unsorted_topologies() {
        let tag = |kind, entity_ref, token: &str, words: (u32, u32), refs: &[i64], ordinal| {
            AsmHistoricalPersistentSubentityTag {
                entity_kind: kind,
                entity_ref,
                selector: 1,
                token: token.into(),
                token_integer: words.0,
                discriminator: words.1,
                design_references: refs.to_vec().into(),
                ordinal,
            }
        };
        let mut topology = AsmHistoricalTopology {
            faces: vec![10, 20, 30].into(),
            edges: vec![100, 200].into(),
            persistent_subentity_tags: vec![
                tag(
                    AsmHistoricalEntityKind::Face,
                    10,
                    "a",
                    (1, 0),
                    &[500, 500, 501],
                    0,
                ),
                tag(AsmHistoricalEntityKind::Face, 99, "a", (1, 0), &[500], 0), // dead face
                tag(AsmHistoricalEntityKind::Edge, 100, "a", (1, 0), &[500], 0),
                tag(AsmHistoricalEntityKind::Edge, 999, "a", (1, 0), &[500], 0), // dead edge
                tag(
                    AsmHistoricalEntityKind::Face,
                    20,
                    "b",
                    (2, 7),
                    &[500, 502],
                    0,
                ),
                tag(AsmHistoricalEntityKind::Face, 20, "a", (1, 0), &[501], 1),
                tag(AsmHistoricalEntityKind::Face, 30, "a", (1, 0), &[], 0), // empty refs
            ]
            .into(),
            ..Default::default()
        };
        let mut unsorted = topology.clone();
        unsorted.faces.reverse();
        unsorted.edges.reverse();

        for topo in [&mut topology, &mut unsorted] {
            let mut cache = RecipeTopologyCache::default();
            let index = cache.get(topo);
            assert_eq!(
                index.matching_tags("a", (1, 0), 500).collect::<Vec<_>>(),
                vec![0, 2]
            );
            assert_eq!(
                index.matching_tags("b", (2, 7), 500).collect::<Vec<_>>(),
                vec![4]
            );
            assert_eq!(
                index.matching_tags("a", (1, 0), 501).collect::<Vec<_>>(),
                vec![0, 5]
            );
            assert!(!index.has_matching_tag("a", (9, 0), 500));
            assert!(index.has_matching_tag("b", (2, 7), 502));
            assert_eq!(index.face_tags(500).collect::<Vec<_>>(), vec![0, 4]);
            assert_eq!(index.face_tags(501).collect::<Vec<_>>(), vec![0, 5]);
            assert!(!index.is_discriminated(0));
            assert!(index.is_discriminated(4));
            assert!(index.is_discriminated(5));
        }
    }
}
