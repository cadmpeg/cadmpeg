// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores, as picks.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    Selection,
};
use cadmpeg_ir::sketches::SketchId;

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
        let picks = edges.into_iter().map(|edge| {
            let [first, second, ends @ ..] = edge.hops else {
                return self.native(edge);
            };
            let names = |lists: &[&Vec<u32>]| {
                let names = lists.iter().map(|list| self.name(list));
                names.collect::<Option<BTreeSet<_>>>()
            };
            let ends = ends.iter().collect::<Vec<_>>();
            match (names(&[first, second]), names(&ends)) {
                (Some(faces), Some(end_names)) if ends.len() == 2 => {
                    let mut picked = pick(PickTarget::Entity(TopoName::Bounded {
                        faces,
                        ends: end_names,
                        index: None,
                    }));
                    picked.native = Some(native(&edge.hops.concat()));
                    Some(picked)
                }
                _ => self.native(edge),
            }
        });
        let picks = named(picks)?;
        Some(Selection {
            native: vec![text.to_owned()].try_into().ok(),
            ..self.selection(picks)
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
        let sketch = context.sketch_of.get(feature)?;
        context
            .precedes(feature, &self.feature.id)
            .then(|| sketch.clone())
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
