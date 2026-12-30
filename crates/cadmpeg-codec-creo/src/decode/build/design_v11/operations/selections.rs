// SPDX-License-Identifier: Apache-2.0
//! Operand selections, anchored at the state entering their feature.

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::ids::{EdgeId, FaceId};

use crate::decode::operation::{Edges, Faces, Operand};

use super::super::names;
use super::Stated;

pub(in super::super) fn named<O: MemberOrder>(picks: Vec<Picked>) -> Option<Selection<O>> {
    Selection::named(Anchor::Input, picks).ok()
}

pub(super) fn unread<O: MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Input, Picks::Unread)
}

fn unread_record<O: MemberOrder>(native: &str) -> Selection<O> {
    Selection {
        native: vec![native.to_owned()].try_into().ok(),
        ..unread()
    }
}

/// A construction input whose reference and role the decoder does not read
/// (§5.9).
pub(super) fn unread_input() -> ConstructionInput {
    ConstructionInput {
        reference: Some(InputReference::Picks(unread())),
        ..ConstructionInput::new()
    }
}

pub(super) fn unread_construction<K: ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction::new(vec![unread_input()], resolved)
}

pub(super) fn profile(
    value: &crate::decode::operation::Profile,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> OrderedSelection {
    use crate::decode::operation::Profile;
    let sketch = stated
        .owners
        .profile(holder)
        .filter(|sketch| {
            stated
                .owners
                .owner(sketch)
                .is_some_and(|owner| owner == holder || stated.names.precedes(owner, holder))
        })
        .and_then(|sketch| named(vec![Picked::new(PickTarget::Sketch(sketch.clone()))]));
    sketch.unwrap_or_else(|| match value {
        Profile::Sketch(sketch) => unread_record(sketch.as_str()),
        Profile::Native(native) => unread_record(native),
        Profile::Unread => unread(),
    })
}

fn by_ids<O: MemberOrder>(
    ids: impl Iterator<Item = Option<u32>>,
    kind: NameKind,
    native: &str,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Selection<O> {
    let record = unread_record(native);
    let picks = ids
        .map(|id| Some(stated.names.pick(kind, id?, holder)))
        .collect::<Option<Vec<_>>>()
        .and_then(named::<O>);
    match picks {
        Some(picks) => Selection {
            picks: picks.picks,
            ..record
        },
        None => record,
    }
}

/// An entity the model no longer names keeps the feature that made it.
fn input_pick(
    kind: NameKind,
    owner: &FeatureId,
    id: u32,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Picked {
    let pick = stated.names.pick(kind, id, holder);
    if !matches!(pick.target, PickTarget::Native { .. }) {
        return pick;
    }
    Picked {
        native: pick.native,
        ..Picked::new(PickTarget::Native {
            within: Some(NativeOwner::Feature(owner.clone())),
        })
    }
}

fn operand_selection<T, O: MemberOrder>(
    value: &Operand<T>,
    kind: NameKind,
    entity_id: impl Fn(&T) -> Option<u32>,
    native_prefix: Option<&str>,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<Selection<O>> {
    Some(match value {
        Operand::Current { entities, native } => {
            by_ids(entities.iter().map(entity_id), kind, native, holder, stated)
        }
        Operand::Generated { entities, native } => by_ids(
            entities.iter().map(|(_, id)| Some(*id)),
            kind,
            native.as_str(),
            holder,
            stated,
        ),
        Operand::Input { entities } => named(
            entities
                .iter()
                .map(|(owner, id)| input_pick(kind, owner, *id, holder, stated))
                .collect(),
        )
        .unwrap_or_else(unread),
        Operand::Partial { ids, native } => by_ids(
            ids.iter().map(|id| Some(*id)),
            kind,
            native.as_str(),
            holder,
            stated,
        ),
        Operand::Native(native) => match native_prefix {
            Some(prefix) => by_ids(
                std::iter::once(crate::identity::numbered_identity(native, prefix)),
                kind,
                native,
                holder,
                stated,
            ),
            None => unread_record(native),
        },
        Operand::Unread => return None,
    })
}

pub(super) fn edges<O: MemberOrder>(
    value: &Edges,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<Selection<O>> {
    operand_selection(
        value,
        NameKind::Edge,
        |edge: &EdgeId| crate::identity::numbered_identity(edge.as_str(), names::EDGE),
        None,
        holder,
        stated,
    )
}

pub(super) fn faces<O: MemberOrder>(
    value: &Faces,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<Selection<O>> {
    operand_selection(
        value,
        NameKind::Face,
        |face: &FaceId| crate::identity::numbered_identity(face.as_str(), names::FACE),
        Some(names::SURFACE),
        holder,
        stated,
    )
}
