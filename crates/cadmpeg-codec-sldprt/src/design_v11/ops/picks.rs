// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores, as picks.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, PickTarget, Picked, Picks, Selection, SetSelection,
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
        &self,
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
        Some(Selection {
            at: Anchor::Input,
            picks: named(picks)?,
            native: vec![text.to_owned()].try_into().ok(),
        })
    }

    /// The picks of `faces`: each by its name, else by its path in the result
    /// that holds it.
    pub(super) fn faces<'f>(
        &self,
        faces: impl IntoIterator<Item = &'f Stored<'f>>,
    ) -> Option<SetSelection> {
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
        Some(Selection {
            at: Anchor::Input,
            picks: named(picks)?,
            native: None,
        })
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
        let mut picked = pick(PickTarget::Native {
            within: within.cloned().map(NativeOwner::Feature),
        });
        picked.native = Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Text(NonBlankString::new(stored.path.as_str())?),
        });
        Some(picked)
    }
}

/// The distinct picks of `picks`, in order.
fn named<O: MemberOrder>(picks: impl Iterator<Item = Option<Picked>>) -> Option<Picks<O>> {
    let mut distinct = Vec::new();
    for picked in picks {
        let picked = picked?;
        if !distinct.contains(&picked) {
            distinct.push(picked);
        }
    }
    Some(Picks::Named(Members::new(distinct).ok()?))
}
