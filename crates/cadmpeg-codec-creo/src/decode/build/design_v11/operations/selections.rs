// SPDX-License-Identifier: Apache-2.0
//! Operand selections, anchored at the state entering their feature.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, OrderedSelection, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::ids::{EdgeId, FaceId};

use crate::decode::operation::{Edges, Faces, Operand};

use super::super::names;
use super::Stated;

pub(in super::super) fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

pub(in super::super) fn named<O: MemberOrder>(picks: Vec<Picked>) -> Option<Selection<O>> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

/// A selection whose members the decoder does not read.
pub(super) fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

/// A selection the source holds whose members the decoder does not read,
/// with the source's record of it.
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
        role: None,
        reference: Some(InputReference::Picks(unread())),
        value: None,
        reversed: None,
    }
}

/// A construction whose inputs the decoder does not read.
pub(super) fn unread_construction<K: ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    built(vec![unread_input()], resolved)
}

pub(super) fn built<K: ConstructionKind>(
    inputs: Vec<ConstructionInput>,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs,
        resolved,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::new(),
    }
}

/// The section the operation of `holder` names: the whole sketch, or the
/// record of a section that is not held, or whose owner is neither the feature
/// nor one before it.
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
        .and_then(|sketch| named(vec![picked(PickTarget::Sketch(sketch.clone()))]));
    sketch.unwrap_or_else(|| match value {
        Profile::Sketch(sketch) => unread_record(sketch.as_str()),
        Profile::Native(native) => unread_record(native),
        Profile::Unread => unread(),
    })
}

/// Picks of entities by their geometry ids, with the source's record of the
/// selection; the record alone where a member has no geometry id.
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

/// The edges of an operand, each by its name; `None` where the operand is not
/// read.
pub(super) fn edges<O: MemberOrder>(
    value: &Edges,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<Selection<O>> {
    let id = |edge: &EdgeId| crate::identity::numbered_identity(edge.as_str(), names::EDGE);
    Some(match value {
        Operand::Current { entities, native } => by_ids(
            entities.iter().map(id),
            NameKind::Edge,
            native,
            holder,
            stated,
        ),
        Operand::Generated { entities, native } => by_ids(
            entities.iter().map(|(_, id)| Some(*id)),
            NameKind::Edge,
            native.as_str(),
            holder,
            stated,
        ),
        Operand::Partial { ids, native } => by_ids(
            ids.iter().map(|id| Some(*id)),
            NameKind::Edge,
            native.as_str(),
            holder,
            stated,
        ),
        Operand::Native(native) => unread_record(native),
        Operand::Unread => return None,
    })
}

/// The faces of an operand, each by its name; `None` where the operand is not
/// read. A record of the operand that is a surface of the file names its face.
pub(super) fn faces<O: MemberOrder>(
    value: &Faces,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<Selection<O>> {
    let id = |face: &FaceId| crate::identity::numbered_identity(face.as_str(), names::FACE);
    Some(match value {
        Operand::Current { entities, native } => by_ids(
            entities.iter().map(id),
            NameKind::Face,
            native,
            holder,
            stated,
        ),
        Operand::Generated { entities, native } => by_ids(
            entities.iter().map(|(_, id)| Some(*id)),
            NameKind::Face,
            native.as_str(),
            holder,
            stated,
        ),
        Operand::Partial { native, .. } => unread_record(native.as_str()),
        Operand::Native(native) => by_ids(
            std::iter::once(crate::identity::numbered_identity(native, names::SURFACE)),
            NameKind::Face,
            native,
            holder,
            stated,
        ),
        Operand::Unread => return None,
    })
}
