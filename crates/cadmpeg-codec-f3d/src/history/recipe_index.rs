// SPDX-License-Identifier: Apache-2.0
//! Index persistent recipe selectors once per immutable history snapshot.

use crate::history_records::AsmHistoricalTopology;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

pub(super) struct ReferenceLaneFaces {
    pub(super) faces: Vec<cadmpeg_ir::ids::FaceId>,
    pub(super) disjoint_names: bool,
}

/// How the Design references of one persistent name combine into its faces.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NameReferences {
    /// Every face that one of the name's references joins.
    Union,
    /// The faces that every reference of the name joins; the union when no
    /// face carries all of them.
    Common,
}

/// The faces of one lane with the Design references of each name joined by
/// [`NameReferences::Union`].
pub(super) fn reference_lane_faces(
    lane: &[crate::records::dimensions::DesignRecipeReference],
) -> ReferenceLaneFaces {
    reference_lane_faces_by(lane, NameReferences::Union)
}

pub(super) fn reference_lane_faces_by(
    lane: &[crate::records::dimensions::DesignRecipeReference],
    combine: NameReferences,
) -> ReferenceLaneFaces {
    let mut references: std::collections::BTreeMap<_, Vec<_>> = std::collections::BTreeMap::new();
    for reference in lane {
        references
            .entry(reference.selector_offset)
            .or_default()
            .push(super::face_resolution::effective_faces(reference));
    }
    let mut names = references
        .into_values()
        .map(|references| name_faces(&references, combine))
        .filter(|faces| !faces.is_empty());
    let mut faces = names.next().unwrap_or_default();
    let mut union = faces.clone();
    for name in names {
        faces.retain(|face| name.contains(face));
        for face in name {
            if !union.contains(&face) {
                union.push(face);
            }
        }
    }
    let disjoint_names = faces.is_empty() && !union.is_empty();
    ReferenceLaneFaces {
        faces: if disjoint_names { union } else { faces },
        disjoint_names,
    }
}

/// The faces of one persistent name from the candidate faces of each of its
/// Design references.
fn name_faces(
    references: &[&[cadmpeg_ir::ids::FaceId]],
    combine: NameReferences,
) -> Vec<cadmpeg_ir::ids::FaceId> {
    let mut union: Vec<cadmpeg_ir::ids::FaceId> = Vec::new();
    for face in references.iter().copied().flatten() {
        if !union.contains(face) {
            union.push(face.clone());
        }
    }
    if combine == NameReferences::Union {
        return union;
    }
    let common: Vec<_> = union
        .iter()
        .filter(|face| references.iter().all(|faces| faces.contains(face)))
        .cloned()
        .collect();
    if common.is_empty() {
        union
    } else {
        common
    }
}

/// The token integer of a persistent name and its discriminator.
type NameWords = (u32, u32);
type TokenReferences<'a> = FastMap<&'a str, FastMap<NameWords, FastMap<i64, Vec<usize>>>>;

/// The faces that a join by a Design reference alone takes. It compares no
/// discriminator, so the groups of an attribute that holds a nonzero one count
/// apart.
#[derive(Clone, Copy)]
pub(super) enum ReferenceJoin<'r> {
    /// The faces of every group.
    Every,
    /// The faces of the attributes whose discriminators are all zero.
    Plain,
    /// The faces of `Plain`, and the faces of the other attributes that a name
    /// of this recipe prefix joins.
    Named(&'r [crate::records::dimensions::DesignRecipeReference]),
}

/// The positions in `tags` of the groups of each attribute that holds a
/// nonzero discriminator. The groups of one attribute follow each other, and
/// the first has the ordinal zero.
fn discriminated_groups(
    tags: &crate::history_records::SharedVec<
        crate::history_records::AsmHistoricalPersistentSubentityTag,
    >,
) -> FastSet<usize> {
    let mut groups = FastSet::default();
    let mut start = 0;
    for end in 1..=tags.len() {
        let continues = tags.get(end).is_some_and(|tag| {
            tag.ordinal != 0
                && tag.entity_kind == tags[end - 1].entity_kind
                && tag.entity_ref == tags[end - 1].entity_ref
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

pub(super) struct RecipeTopologyIndex<'a> {
    pub(super) topology: &'a AsmHistoricalTopology,
    tokens: TokenReferences<'a>,
    /// The groups of the attributes that hold a nonzero discriminator.
    pub(super) discriminated: FastSet<usize>,
    faces: Option<FastMap<i64, Vec<usize>>>,
}

impl<'a> RecipeTopologyIndex<'a> {
    fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let live_faces = topology.faces.iter().copied().collect::<FastSet<_>>();
        let live_edges = topology.edges.iter().copied().collect::<FastSet<_>>();
        let mut tokens = TokenReferences::default();
        for (index, tag) in topology.persistent_subentity_tags.iter().enumerate() {
            let live = match tag.entity_kind {
                AsmHistoricalEntityKind::Face => live_faces.contains(&tag.entity_ref),
                AsmHistoricalEntityKind::Edge => live_edges.contains(&tag.entity_ref),
                _ => false,
            };
            if !live || tag.design_references.is_empty() {
                continue;
            }
            let references = tokens
                .entry(tag.token.as_ref())
                .or_default()
                .entry((tag.token_integer, tag.discriminator))
                .or_default();
            for reference in tag.design_references.as_ref() {
                let rows = references.entry(*reference).or_default();
                // One tag can repeat its Design reference; the old membership query
                // selected that tag once, so retain one row in each reference group.
                if rows.last() != Some(&index) {
                    rows.push(index);
                }
            }
        }
        Self {
            topology,
            tokens,
            discriminated: discriminated_groups(&topology.persistent_subentity_tags),
            faces: None,
        }
    }

    pub(super) fn matching_tags(&self, token: &str, words: NameWords, reference: i64) -> &[usize] {
        self.tokens
            .get(token)
            .and_then(|names| names.get(&words))
            .and_then(|references| references.get(&reference))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn unique_alternate_face(
        &self,
        references: &[crate::records::dimensions::DesignRecipeReference],
        design_reference: i32,
        active_faces: &[cadmpeg_ir::ids::FaceId],
        history_source: Option<&str>,
    ) -> Option<i64> {
        let [active] = active_faces else {
            return None;
        };
        let source_matches = active.as_str().starts_with("f3d:brep:entity#")
            || history_source.is_some_and(|source| {
                super::face_resolution::active_brep_face_matches_source(active, source)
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
                let tag = &self.topology.persistent_subentity_tags[*tag_index];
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

    pub(super) fn face_tags(&mut self, reference: i64) -> &[usize] {
        let (topology, tokens) = (self.topology, &self.tokens);
        self.faces
            .get_or_insert_with(|| {
                let mut faces: FastMap<_, Vec<_>> = FastMap::default();
                for references in tokens.values().flat_map(|names| names.values()) {
                    for (reference, tags) in references {
                        for tag_index in tags {
                            if topology.persistent_subentity_tags[*tag_index].entity_kind
                                == AsmHistoricalEntityKind::Face
                            {
                                faces.entry(*reference).or_default().push(*tag_index);
                            }
                        }
                    }
                }
                for tags in faces.values_mut() {
                    tags.sort_unstable_by(Ord::cmp);
                }
                faces
            })
            .get(&reference)
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
pub(super) struct RecipeTopologyCache<'a> {
    entries: FastMap<*const AsmHistoricalTopology, RecipeTopologyIndex<'a>>,
}

impl<'a> RecipeTopologyCache<'a> {
    pub(super) fn get(
        &mut self,
        topology: &'a AsmHistoricalTopology,
    ) -> &mut RecipeTopologyIndex<'a> {
        self.entries
            .entry(std::ptr::from_ref(topology))
            .or_insert_with(|| RecipeTopologyIndex::new(topology))
    }
}

#[cfg(test)]
mod tests {
    use crate::history::recipe_index::RecipeTopologyCache;
    use crate::history_records::{AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology};
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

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
        use crate::records::dimensions::DesignRecipeReference;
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
        use crate::records::dimensions::DesignRecipeReference;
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
        // One name with two Design references: the reference that every
        // fragment of the token carries does not widen the name.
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
        // A second name of the same operand intersects the first name's faces.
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
        // No face carries both references: the name keeps their union.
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
    fn recipe_queries_reuse_indexes_and_keep_snapshots_separate() {
        let topology = |entity_ref| AsmHistoricalTopology {
            faces: vec![entity_ref].into(),
            persistent_subentity_tags: vec![AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref,
                selector: 0,
                token: "rim".into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![301, 301].into(),
                ordinal: 0,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let mut first = topology(10);
        let mut dead = first.persistent_subentity_tags[0].clone();
        dead.entity_ref = 999;
        dead.token = "dead".into();
        first.persistent_subentity_tags.push(dead);
        let mut other_integer = first.persistent_subentity_tags[0].clone();
        other_integer.token_integer = 4012;
        first.persistent_subentity_tags.push(other_integer);
        let second = topology(20);
        let mut cache = RecipeTopologyCache::default();
        for _ in 0..1_000 {
            for (topology, entity) in [(&first, 10), (&second, 20)] {
                let index = cache.get(topology);
                assert_eq!(index.matching_tags("rim", (0, 0), 301), &[0]);
                if entity == 10 {
                    assert_eq!(index.matching_tags("rim", (4012, 0), 301), &[2]);
                }
                assert!(index.matching_tags("rim", (4013, 0), 301).is_empty());
                assert_eq!(
                    index.face_tags(301),
                    if entity == 10 { &[0, 2][..] } else { &[0][..] }
                );
                assert_eq!(
                    index.topology.persistent_subentity_tags[0].entity_ref,
                    entity
                );
                assert!(index.matching_tags("rim", (0, 0), 302).is_empty());
                assert!(index.matching_tags("other", (0, 0), 301).is_empty());
                assert!(index.matching_tags("dead", (0, 0), 301).is_empty());
            }
        }
    }
    #[test]
    fn token_integer_recipe_queries_separate_entities_and_keep_fragments() {
        let tag = |entity_ref, token_integer| AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref,
            selector: 1,
            token: "10".into(),
            token_integer,
            discriminator: 0,
            design_references: vec![328].into(),
            ordinal: 0,
        };
        let topology = AsmHistoricalTopology {
            faces: vec![10, 20, 30].into(),
            persistent_subentity_tags: vec![tag(10, 0), tag(20, 4012), tag(30, 4012)].into(),
            ..Default::default()
        };
        let mut cache = RecipeTopologyCache::default();
        let index = cache.get(&topology);
        assert_eq!(index.matching_tags("10", (0, 0), 328), &[0]);
        assert_eq!(index.matching_tags("10", (4012, 0), 328), &[1, 2]);
        assert!(index.matching_tags("10", (4013, 0), 328).is_empty());
        assert_eq!(index.face_tags(328), &[0, 1, 2]);
    }

    #[test]
    fn discriminator_recipe_queries_separate_entities() {
        let tag = |entity_ref, discriminator| AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref,
            selector: 1,
            token: "2".into(),
            token_integer: 0,
            discriminator,
            design_references: vec![307, 309].into(),
            ordinal: 0,
        };
        let topology = AsmHistoricalTopology {
            faces: vec![10, 20].into(),
            persistent_subentity_tags: vec![tag(10, 0), tag(20, 67_109_376)].into(),
            ..Default::default()
        };
        let mut cache = RecipeTopologyCache::default();
        let index = cache.get(&topology);
        assert_eq!(index.matching_tags("2", (0, 0), 309), &[0]);
        assert_eq!(index.matching_tags("2", (0, 67_109_376), 309), &[1]);
        assert!(index.matching_tags("2", (0, 1), 309).is_empty());
        assert_eq!(index.face_tags(309), &[0, 1]);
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
        // Face 20 carries one attribute with a zero and a nonzero group, and
        // face 30 a nonzero attribute beside a zero one.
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
    fn token_only_recipe_queries_match_tags_without_a_face_index() {
        let topology = AsmHistoricalTopology {
            faces: vec![10].into(),
            persistent_subentity_tags: vec![AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: 10,
                selector: 0,
                token: "rim".into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![301].into(),
                ordinal: 0,
            }]
            .into(),
            ..Default::default()
        };
        let mut cache = RecipeTopologyCache::default();
        for _ in 0..1_000 {
            assert_eq!(cache.get(&topology).matching_tags("rim", (0, 0), 301), &[0]);
        }
    }
}
