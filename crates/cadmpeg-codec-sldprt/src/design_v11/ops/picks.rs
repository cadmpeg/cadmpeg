// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores, as picks.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    Selection,
};

use super::super::names::native;
use super::super::read::selections::Stored;
use super::super::sketch::pick;
use super::Reader;

impl Reader<'_> {
    /// The picks of `edges`: each by the names of the two faces beside it and
    /// the two at its ends, else by its path in the result that holds it.
    /// `text` is the record's own text of them.
    pub(super) fn edges<'e, O: MemberOrder>(
        &mut self,
        edges: impl IntoIterator<Item = &'e Stored<'e>>,
        text: &str,
    ) -> Option<Selection<O>> {
        let picks =
            edges.into_iter().map(
                |edge| match bounded_edge(edge.hops, |list| self.name(list)) {
                    Some(name) => {
                        let mut picked = pick(PickTarget::Entity(name));
                        picked.native = Some(native(&edge.hops.concat()));
                        Some(picked)
                    }
                    None => self.native(edge),
                },
            );
        let picks = named(picks)?;
        Some(Selection {
            native: vec![text.to_owned()].try_into().ok(),
            ..self.selection(picks)
        })
    }

    /// The picks of the [`distinct_edges`] of `edges`, each by the lists of its
    /// two bounding faces and of any faces at its ends; `None` where an edge
    /// lacks a list.
    pub(super) fn bounded_edges<O: MemberOrder>(
        &self,
        edges: &[Stored<'_>],
        text: &str,
    ) -> Option<Selection<O>> {
        let picks = distinct_edges(edges).into_iter().map(|edge| {
            if edge.hops.len() < 2 || edge.hops.iter().any(Vec::is_empty) {
                return None;
            }
            let target = bounded_edge(edge.hops, |list| self.name(list))
                .map_or(PickTarget::Native { within: None }, PickTarget::Entity);
            let mut picked = pick(target);
            picked.native = Some(native(&edge.hops.concat()));
            Some(picked)
        });
        Some(Selection {
            at: Anchor::Input,
            picks: named(picks)?,
            native: vec![text.to_owned()].try_into().ok(),
        })
    }

    /// The picks of `faces`: each by its name, else by its path in the result
    /// that holds it.
    pub(super) fn faces<'f, O: MemberOrder>(
        &mut self,
        faces: impl IntoIterator<Item = &'f Stored<'f>>,
    ) -> Option<Selection<O>> {
        let picks = faces.into_iter().map(|face| {
            let [list] = face.hops else {
                return self.native(face);
            };
            match self.name(list) {
                Some(name) => {
                    let mut picked = pick(PickTarget::Entity(name));
                    picked.native = Some(native(list));
                    Some(picked)
                }
                None => self.native(face),
            }
        });
        let picks = named(picks)?;
        Some(self.selection(picks))
    }

    /// The selection of `picks`.
    pub(super) fn selection<O: MemberOrder>(&mut self, picks: Picks<O>) -> Selection<O> {
        self.native_picks(&picks);
        Selection {
            at: Anchor::Input,
            picks,
            native: None,
        }
    }

    /// State that the decoder does not resolve a pick of `picks`, where one is
    /// native.
    pub(super) fn native_picks<O: MemberOrder>(&mut self, picks: &Picks<O>) {
        let Picks::Named(picks) = picks else {
            return;
        };
        let mut targets = picks.as_slice().iter().map(|pick| &pick.target);
        if targets.any(|target| matches!(target, PickTarget::Native { .. }))
            && self.out.native.last() != Some(&self.feature.id)
        {
            self.out.native.push(self.feature.id.clone());
        }
    }

    /// The faces the record stores, all of them in one operand, else `operand`
    /// unread.
    pub(super) fn stored_faces<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        let stored = self.context.read.faces(self.record);
        (!stored.is_empty())
            .then(|| self.faces(&stored))
            .flatten()
            .unwrap_or_else(|| self.unread_picks(operand))
    }

    /// The one pick of `target`.
    pub(super) fn picked<O: MemberOrder>(target: PickTarget) -> Selection<O> {
        Selection {
            at: Anchor::Input,
            picks: Members::new(vec![pick(target)]).map_or(Picks::Unread, Picks::Named),
            native: None,
        }
    }

    /// The sketch of the history record `record`, where it precedes the
    /// feature.
    pub(super) fn sketch_of(&self, record: &str) -> Option<SketchId> {
        let context = self.context;
        let feature = context.features.get(record)?;
        let owner = context.sketch_aliases.get(feature).unwrap_or(feature);
        let sketch = context.sketch_of.get(owner)?;
        if !context.precedes(feature, &self.feature.id) {
            return None;
        }
        if owner != feature && !context.precedes(owner, &self.feature.id) {
            return None;
        }
        Some(sketch.clone())
    }

    /// The record of this swept feature's profile, where one is known.
    pub(super) fn profile_record(&self) -> Option<&str> {
        use crate::design_read::nodes::Profile;
        match self.context.stated_profiles.get(&self.record.id) {
            Some(Profile::Record(record)) if self.context.features.contains_key(record) => {
                Some(record)
            }
            Some(Profile::Record(_)) => self.context.read.profile(self.record),
            Some(Profile::Sketch(_)) => None,
            Some(Profile::Unread) | None => self.context.read.profile(self.record),
        }
    }

    /// The profile sketch stated by its node or its history record.
    pub(super) fn profile_sketch(&self) -> Option<SketchId> {
        use crate::design_read::nodes::Profile;
        match self.context.stated_profiles.get(&self.record.id) {
            Some(Profile::Sketch(sketch)) => Some(sketch.clone()),
            _ => self
                .profile_record()
                .and_then(|record| self.sketch_of(record)),
        }
    }

    /// The source sketch feature when its profile geometry was not read.
    pub(super) fn profile_feature<O: MemberOrder>(&mut self) -> Option<Selection<O>> {
        let record = self.profile_record()?;
        let feature = self.context.features.get(record)?.clone();
        if feature == self.feature.id {
            return None;
        }
        let name = self.context.read.record_of_id(record)?.name.as_str();
        let pick = text(name, Some(NativeOwner::Feature(feature.clone())))?;
        let picks = named(std::iter::once(Some(pick)))?;
        self.context.name(&feature, &self.feature.id);
        Some(self.selection(picks))
    }

    /// The pick of [`Self::sketch_of`].
    pub(super) fn sketch<O: MemberOrder>(&self, record: &str) -> Option<Selection<O>> {
        let sketch = self.sketch_of(record)?;
        Some(Self::picked(PickTarget::Sketch(sketch)))
    }

    /// A construction of one reference that the decoder does not read, noted
    /// as the operand `operand`.
    pub(super) fn unread_construction<K: ConstructionKind>(
        &mut self,
        operand: &'static str,
    ) -> Construction<K> {
        through(None, self.unread_picks(operand))
    }

    /// A selection that the record holds and the decoder does not read, noted
    /// as the operand `operand`.
    pub(super) fn unread_picks<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        self.unread(operand);
        Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }
    }

    /// The name of the face of `list`, where an earlier feature made it.
    fn name(&self, list: &[u32]) -> Option<TopoName> {
        let context = self.context;
        context
            .names
            .face(list, |feature| context.precedes(feature, &self.feature.id))
    }

    fn native(&self, stored: &Stored<'_>) -> Option<Picked> {
        let within = stored
            .owner
            .and_then(|owner| self.context.features.get(owner))
            .filter(|owner| self.context.precedes(owner, &self.feature.id));
        text(&stored.path, within.cloned().map(NativeOwner::Feature))
    }
}

/// The pick whose native name is the text `name` in the result of `within`.
pub(super) fn text(name: &str, within: Option<NativeOwner>) -> Option<Picked> {
    let mut picked = pick(PickTarget::Native { within });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(name)?),
    });
    Some(picked)
}

/// The construction through `reference`, whose role is `role`.
fn through<K: ConstructionKind>(
    role: Option<InputRole>,
    reference: OrderedSelection,
) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role,
            reference: Some(InputReference::Picks(reference)),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    }
}

/// The construction that coincides with `reference`.
pub(super) fn coincident<K: ConstructionKind>(reference: OrderedSelection) -> Construction<K> {
    let role = InputRole {
        subject: Subject::Whole,
        relation: Relation::Coincident,
    };
    through(Some(role), reference)
}

/// The distinct picks of `picks`, in order.
pub(super) fn named<O: MemberOrder>(
    picks: impl Iterator<Item = Option<Picked>>,
) -> Option<Picks<O>> {
    let mut distinct = Vec::new();
    for picked in picks {
        let picked = picked?;
        if !distinct.contains(&picked) {
            distinct.push(picked);
        }
    }
    Some(Picks::Named(Members::new(distinct).ok()?))
}

/// `edges` without those whose two bounding faces an earlier one names: a
/// record repeats the first edge of its roster after the roster.
fn distinct_edges<'e, 's>(edges: &'e [Stored<'s>]) -> Vec<&'e Stored<'s>> {
    let mut seen = BTreeSet::new();
    edges
        .iter()
        .filter(|edge| match edge.hops {
            [first, second, ..] => seen.insert([first.min(second), first.max(second)]),
            _ => true,
        })
        .collect()
}

fn bounded_edge(
    hops: &[Vec<u32>],
    mut name: impl FnMut(&[u32]) -> Option<TopoName>,
) -> Option<TopoName> {
    let [first, second, ends @ ..] = hops else {
        return None;
    };
    if !matches!(ends.len(), 0 | 2) {
        return None;
    }
    let faces = [first, second]
        .into_iter()
        .map(|list| name(list))
        .collect::<Option<BTreeSet<_>>>()?;
    let ends = ends
        .iter()
        .map(|list| name(list))
        .collect::<Option<BTreeSet<_>>>()?;
    Some(TopoName::Bounded {
        faces,
        ends,
        index: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::names::NameKind;

    #[test]
    fn an_edge_that_a_record_repeats_is_one_edge() {
        let stored = |hops| Stored {
            hops,
            path: String::new(),
            owner: None,
            producers: &[],
        };
        let first = [vec![1], vec![2]];
        let second = [vec![1], vec![3]];
        let repeated = [vec![2], vec![1], vec![9]];
        let unread = [vec![1]];
        let edges = [&first[..], &second, &repeated, &unread, &unread].map(stored);
        let hops = distinct_edges(&edges).into_iter().map(|edge| edge.hops);
        assert_eq!(
            hops.collect::<Vec<_>>(),
            [&first[..], &second, &unread, &unread]
        );
    }

    fn name(list: &[u32]) -> Option<TopoName> {
        let [producer] = list else {
            return None;
        };
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: FeatureId::mint(format!("sldprt:model:feature#{producer}")).unwrap(),
            role: None,
            generator: None,
            index: None,
        })
    }

    #[test]
    fn edge_with_two_face_hops_keeps_bounding_faces() {
        let hops = vec![vec![1], vec![2]];
        let expected = TopoName::Bounded {
            faces: [name(&[1]).unwrap(), name(&[2]).unwrap()].into(),
            ends: BTreeSet::new(),
            index: None,
        };
        assert_eq!(bounded_edge(&hops, name), Some(expected));
    }

    #[test]
    fn edge_with_four_face_hops_keeps_end_faces() {
        let hops = vec![vec![1], vec![2], vec![3], vec![4]];
        let expected = TopoName::Bounded {
            faces: [name(&[1]).unwrap(), name(&[2]).unwrap()].into(),
            ends: [name(&[3]).unwrap(), name(&[4]).unwrap()].into(),
            index: None,
        };
        assert_eq!(bounded_edge(&hops, name), Some(expected));
    }

    #[test]
    fn incomplete_edge_hops_require_native_selection() {
        assert_eq!(bounded_edge(&[vec![1]], name), None);
        assert_eq!(bounded_edge(&[vec![1], vec![2], vec![3]], name), None);
        assert_eq!(bounded_edge(&[vec![1], vec![]], name), None);
    }
}
