// SPDX-License-Identifier: Apache-2.0
//! The direction and the members of a draft (`moDraft_c`).

use super::framedfeature;
use crate::carchive::reader::{Reader, Res, WalkedDraft, V};

/// `moDraft_c`: a framed feature. After its direction (`moDirectionSpec_c`) its block holds a
/// little-endian u16 count and that many faces or edges: the drafted faces, or the parting edges.
pub(crate) fn draft(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let n = framedfeature(r)?;
    let Some(feature) = n
        .get("oid")
        .as_int()
        .and_then(|oid| u32::try_from(oid).ok())
    else {
        return Ok(n);
    };
    let read = r.trace.iter().rev().take_while(|object| object.at > start);
    let specs = read.filter(|object| &*object.class == "moDirectionSpec_c");
    let specs = specs.map(|object| object.at).collect::<Vec<_>>();
    let [spec] = specs[..] else {
        return Ok(n);
    };
    let entities = r.entities_from(spec);
    let components = r
        .trace
        .iter()
        .filter(|object| object.at > spec && DRAFT_COMPONENTS.contains(&&*object.class));
    let Some(first) = components.map(|object| object.at).nth(1) else {
        return Ok(n);
    };
    if r.entities_from(first).len() + 1 != entities.len() {
        // A member before `first` is a pointer to an earlier component.
        return Ok(n);
    }
    let count = usize::from(r.pu16(first - 2)?);
    if let [direction, members @ ..] = &entities[..] {
        if let Some(members) = members.get(..count).filter(|members| !members.is_empty()) {
            let draft = WalkedDraft {
                feature,
                direction: direction.clone(),
                members: members.to_vec(),
            };
            r.drafts.push(draft);
        }
    }
    Ok(n)
}

/// The classes of the components of a draft: its direction, its faces and its edges.
const DRAFT_COMPONENTS: &[&str] = &["moCompRefPlane_c", "moCompFace_c", "moCompEdge_c"];
