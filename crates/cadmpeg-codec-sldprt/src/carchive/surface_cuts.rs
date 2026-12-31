// SPDX-License-Identifier: Apache-2.0
//! The operands of the cuts of solids by a surface (`moSurfCut_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::reader::{Reader, Trace, WalkedEntity};

pub(super) const SURFACE_CUT_CLASS: &str = "moSurfCut_c";
const MARK_CLASS: &str = "moPMarkRecord_c";
/// The class of the pieces that stand between the bodies and the mark record.
const PIECE_CLASS: &str = "moPerBodyChooserDataWithFileName_c";
const BODY_CLASS: &str = "moCompSolidBody_c";
/// The classes of the component that names the cutting surface.
const TOOL_CLASSES: &[&str] = &[
    "moCompSurfaceBody_c",
    "moCompRefSurface_c",
    "moCompRefPlane_c",
    "moCompFace_c",
];
/// The bytes after the i32 `-1` of the mark record up to the first tool: the u32 flag and a u16
/// `0`, or the flag and a u32 `0`.
const LEADS: [usize; 2] = [6, 8];

/// One cut by a surface.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceCut {
    /// Where its object ends.
    pub(crate) end: usize,
    /// What the component of each cut body names. `None` where the list holds fewer bodies than it
    /// counts.
    pub(crate) targets: Option<Vec<Option<WalkedEntity>>>,
    /// What the first component after the mark record names. Another one names the same surface.
    pub(crate) tool: Option<WalkedEntity>,
    /// Whether the cut keeps the other side of the surface.
    pub(crate) reversed: Option<bool>,
}

/// The cuts that the walk of `reader` read, in stream order.
pub(super) fn cuts(reader: &Reader<'_>) -> Vec<SurfaceCut> {
    let read = reader.trace.iter().enumerate();
    let cuts = read.filter(|(_, object)| &*object.class == SURFACE_CUT_CLASS);
    cuts.filter_map(|(index, object)| {
        let end = *reader.ends.get(&object.at)?;
        let nested = index
            .checked_add(1_usize)
            .and_then(|start| reader.trace.get(start..))
            .unwrap_or_default();
        let last = nested.partition_point(|object| object.at < end);
        cut(reader, nested.get(..last)?, end)
    })
    .collect()
}

/// The cut that holds the objects `nested` and ends at `end`.
fn cut(reader: &Reader<'_>, nested: &[Trace], end: usize) -> Option<SurfaceCut> {
    let mark = nested
        .iter()
        .position(|object| &*object.class == MARK_CLASS)?;
    let (before, after) = nested.split_at(mark);
    let scope = before
        .iter()
        .take_while(|object| &*object.class != PIECE_CLASS);
    let bodies = scope.filter(|object| &*object.class == BODY_CLASS);
    let bodies = bodies.collect::<Vec<_>>();
    let count = bodies
        .first()
        .and_then(|first| reader.pu16(first.at.checked_sub(2)?).ok());
    let counted = count.map(usize::from) == Some(bodies.len());
    let targets = bodies.iter().map(|body| reader.component(body.at));
    let tool = after
        .iter()
        .find(|object| TOOL_CLASSES.contains(&&*object.class));
    let flag = |lead: usize| {
        let first = after.get(1)?.at;
        let flag = first.checked_sub(lead)?;
        let stands = reader.pu32(flag.checked_sub(4)?).ok()? == u32::MAX;
        let word = reader.pu32(flag).ok().filter(|word| *word <= 1)?;
        stands.then_some(word == 1)
    };
    Some(SurfaceCut {
        end,
        targets: counted.then(|| targets.collect()),
        tool: tool.and_then(|object| reader.component(object.at)),
        reversed: LEADS.into_iter().find_map(flag),
    })
}

#[cfg(test)]
mod tests {
    use super::cuts;
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    /// Whether the cut whose list counts `count` bodies and holds two names its bodies, and
    /// whether it is reversed, where the bytes after `-1` are `flag`.
    fn read(count: u16, flag: &[u8]) -> Option<(bool, Option<bool>)> {
        let mut bytes = vec![0; 4];
        let mut trace = Vec::new();
        let mut put = |bytes: &mut Vec<u8>, class: &str| {
            trace.push(Trace {
                class: class.into(),
                at: bytes.len(),
                body: bytes.len() + 2,
            });
            bytes.extend([0; 2]);
        };
        put(&mut bytes, "moSurfCut_c");
        bytes.extend(count.to_le_bytes());
        put(&mut bytes, "moCompSolidBody_c");
        put(&mut bytes, "moCompSolidBody_c");
        put(&mut bytes, "moPerBodyChooserDataWithFileName_c");
        put(&mut bytes, "moPMarkRecord_c");
        bytes.extend([0xff; 4]);
        bytes.extend(flag);
        put(&mut bytes, "moPlaneRef_w");
        put(&mut bytes, "moCompRefPlane_c");
        read_with(&bytes, None, |reader| {
            reader.trace = trace.clone();
            reader.ends.insert(4, bytes.len());
            let cut = cuts(reader).pop()?;
            Some((cut.targets.is_some(), cut.reversed))
        })
    }

    #[test]
    fn a_surface_cut_holds_its_bodies_and_then_its_side_and_its_surface() {
        assert_eq!(read(2, &[1, 0, 0, 0, 0, 0]), Some((true, Some(true))));
        assert_eq!(read(2, &[0; 8]), Some((true, Some(false))));
        assert_eq!(read(3, &[2, 0, 0, 0, 0, 0]), Some((false, None)));
    }
}
