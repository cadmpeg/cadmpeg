// SPDX-License-Identifier: Apache-2.0
//! The direction and the members of a draft (`moDraft_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::framedfeature;
use crate::carchive::reader::{Reader, Res, WalkedDraft, V};
use crate::sole::sole;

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
    if r.entities_from(first).len().checked_add(1) != Some(entities.len()) {
        // A member before `first` is a pointer to an earlier component.
        return Ok(n);
    }
    let count_at = first
        .checked_sub(2)
        .ok_or(crate::carchive::reader::Stop::End(first))?;
    let count = usize::from(r.pu16(count_at)?);
    if let [direction, members @ ..] = &entities[..] {
        if let Some(members) = members.get(..count).filter(|members| !members.is_empty()) {
            let draft = WalkedDraft {
                feature,
                direction: direction.clone(),
                members: members.to_vec(),
                sides: edge_sides(r, spec..first).unwrap_or_default(),
            };
            r.drafts.push(draft);
        }
    }
    Ok(n)
}

/// The words of the sole `su_CWordArray` in `span`: a u16 count and that many u16.
fn edge_sides(r: &Reader<'_>, span: std::ops::Range<usize>) -> Option<Vec<u16>> {
    let array = sole(
        r.trace
            .iter()
            .filter(|object| span.contains(&object.at) && &*object.class == "su_CWordArray"),
    )?;
    let count = usize::from(r.pu16(array.body).ok()?);
    let words = (1_usize..=count).map(|index| {
        let at = index
            .checked_mul(2)
            .and_then(|offset| array.body.checked_add(offset))?;
        r.pu16(at).ok()
    });
    words.collect()
}

/// The classes of the components of a draft: its direction, its faces and its edges.
const DRAFT_COMPONENTS: &[&str] = &["moCompRefPlane_c", "moCompFace_c", "moCompEdge_c"];

#[cfg(test)]
mod tests {
    use super::edge_sides;
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    #[test]
    fn the_words_before_the_parting_edges_give_one_for_each_edge() {
        let bytes = [0, 0, 1, 0x80, 2, 0, 1, 0, 0, 0, 7, 7];
        read_with(&bytes, None, |reader| {
            reader.trace.push(Trace {
                class: "su_CWordArray".into(),
                at: 2,
                body: 4,
            });
            assert_eq!(edge_sides(reader, 0..10), Some(vec![1, 0]));
            assert_eq!(edge_sides(reader, 3..10), None);
        });
    }
}
