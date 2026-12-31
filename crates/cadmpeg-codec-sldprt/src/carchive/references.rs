// SPDX-License-Identifier: Apache-2.0
//! The counted lists of references that the feature objects of a stream hold.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::reader::{Reader, WalkedEntity};

pub(super) const WRAPPER_SUFFIX: &str = "Ref_w";
const LIST_ENDS: &[&str] = &["moNodeName_c", "moPMarkRecord_c", "moPerBodyChooserData_c"];

/// A little-endian u16 count and that many `*Ref_w` objects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceList {
    pub(crate) at: usize,
    pub(crate) items: Option<Vec<Option<WalkedEntity>>>,
}

/// The lists that the walk of `reader` read, in stream order. A u16 count
/// stands before the first object of a list, and u16 `0` before each other
/// one.
pub(super) fn lists(reader: &Reader<'_>) -> Vec<ReferenceList> {
    let mut lists = Vec::new();
    let mut open: Option<(ReferenceList, usize)> = None;
    let mut trace = reader.trace.iter().peekable();
    let mut inside = 0;
    while let Some(object) = trace.next() {
        if object.at < inside {
            continue;
        }
        let wrapper = object.class.ends_with(WRAPPER_SUFFIX);
        if !wrapper && !LIST_ENDS.contains(&&*object.class) {
            continue;
        }
        let lead = object.at.checked_sub(2).filter(|_| wrapper);
        let count = lead.and_then(|at| reader.pu16(at).ok());
        if count != Some(0) {
            lists.extend(open.take().map(|(list, _)| cut(&list)));
        }
        if let Some(count) = count.filter(|count| *count > 0) {
            let list = ReferenceList {
                at: object.at,
                items: Some(Vec::new()),
            };
            open = Some((list, usize::from(count)));
        }
        let Some((list, left)) = &mut open else {
            continue;
        };
        inside = reader.ends.get(&object.at).copied().unwrap_or(inside);
        let component = trace.peek().filter(|component| component.at == object.body);
        let entity = component.and_then(|component| reader.component(component.at));
        if let Some(items) = &mut list.items {
            items.push(entity);
        }
        let Some(next) = left.checked_sub(1_usize) else {
            break;
        };
        *left = next;
        if *left == 0 {
            lists.extend(open.take().map(|(list, _)| list));
        }
    }
    lists.extend(open.map(|(list, _)| cut(&list)));
    lists
}

/// What the components of a counted list name.
pub(crate) type Named = Vec<Option<WalkedEntity>>;

/// The sides of a weld bead and the edges that it follows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedBead {
    pub(crate) sides: Vec<BeadSide>,
    pub(crate) path: Named,
}

/// One side of a weld bead (`weldBeadSideData_c`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BeadSide {
    /// The faces of the first and of the second set.
    pub(crate) faces: [Named; 2],
    /// The edges that start the path.
    pub(crate) starts: Named,
    /// The two u32 after these edges and the f64 after them.
    pub(crate) words: [u32; 2],
    pub(crate) value: f64,
}

const SIDE_CLASS: &str = "weldBeadSideData_c";
const LIST_CLASS: &str = "suObList";
/// The zero bytes between the last edge that starts the path and the words of a side.
const EDGE_TAIL: usize = 62;

/// The weld beads of the stream, each with the place of its first side. `None` stands for a bead
/// whose lists do not follow each other.
pub(super) fn weld_beads(reader: &Reader<'_>) -> Vec<(usize, Option<WalkedBead>)> {
    let mut beads = Vec::new();
    let mut inside = 0;
    let sides = reader.trace.iter();
    for side in sides.filter(|object| &*object.class == SIDE_CLASS) {
        if side.at < inside {
            continue;
        }
        let bead = weld_bead(reader, side.at);
        inside = bead.as_ref().map_or(inside, |(_, end)| *end);
        beads.push((side.at, bead.map(|(bead, _)| bead)));
    }
    beads
}

fn weld_bead(reader: &Reader<'_>, at: usize) -> Option<(WalkedBead, usize)> {
    let (first, next) = bead_side(reader, at)?;
    let mut sides = vec![first];
    let next = if reader.pu16(next).ok()? == 0 {
        next.checked_add(size_of::<u16>())?
    } else {
        let (second, next) = bead_side(reader, next)?;
        sides.push(second);
        next
    };
    let (path, end) = component_list(reader, next)?;
    Some((WalkedBead { sides, path }, end))
}

fn bead_side(reader: &Reader<'_>, at: usize) -> Option<(BeadSide, usize)> {
    let next = object(reader, at, SIDE_CLASS)?;
    let (first, next) = component_list(reader, next)?;
    let (second, next) = component_list(reader, next)?;
    let (starts, end) = component_list(reader, next)?;
    if !reader.zeros(end, EDGE_TAIL) {
        return None;
    }
    let next = end.checked_add(EDGE_TAIL)?;
    let second_word = next.checked_add(size_of::<u32>())?;
    let value = second_word.checked_add(size_of::<u32>())?;
    let side = BeadSide {
        faces: [first, second],
        starts,
        words: [reader.pu32(next).ok()?, reader.pu32(second_word).ok()?],
        value: reader.pf64(value).ok()?,
    };
    Some((side, value.checked_add(size_of::<f64>())?))
}

/// Where the body of the object at `at` starts, when it has the class `class`.
fn object(reader: &Reader<'_>, at: usize, class: &str) -> Option<usize> {
    let index = reader.trace.partition_point(|object| object.at < at);
    let object = reader.trace.get(index)?;
    (object.at == at && &*object.class == class).then_some(object.body)
}

/// The components of the `suObList` object at `at`, which stand one after another, and where the
/// last one ends.
fn component_list(reader: &Reader<'_>, at: usize) -> Option<(Named, usize)> {
    let body = object(reader, at, LIST_CLASS)?;
    let count = reader.pu16(body).ok()?;
    let mut next = body.checked_add(size_of::<u16>())?;
    let mut items = Vec::new();
    for _ in 0..count {
        let end = *reader.ends.get(&next)?;
        items.push(reader.component(next));
        next = end;
    }
    Some((items, next))
}

fn cut(list: &ReferenceList) -> ReferenceList {
    ReferenceList {
        at: list.at,
        items: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{lists, ReferenceList};
    use crate::carchive::reader::WalkedEntity;
    use crate::test_support::carchive::{declaration, read_with};

    /// The body of a component's `moUnitComponent_c`, which `tag` opens.
    fn unit(tag: &[u8]) -> Vec<u8> {
        let mut bytes = tag.to_vec();
        bytes.extend([2, 0, 0, 0]);
        bytes.extend([0; 39]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes
    }

    /// A curve reference on the profile component of the feature `7`, whose
    /// classes `tags` open.
    fn curve(tags: [Vec<u8>; 3]) -> Vec<u8> {
        let [reference, profile, component] = tags;
        let mut bytes = [reference, profile, unit(&component)].concat();
        bytes.extend([7, 0, 0, 0, 1, 2, 3, 4]);
        bytes.extend([0xc7, 0xcf, 0xff, 0xff].repeat(3));
        bytes.extend([0; 4]);
        bytes.extend(19000_u32.to_le_bytes());
        bytes.extend([0; 12]);
        bytes.extend([0xff; 4]);
        bytes.extend(7_u32.to_le_bytes());
        bytes
    }

    fn walked(bytes: &[u8]) -> Vec<ReferenceList> {
        read_with(bytes, Some(19000), |reader| {
            reader.p = 2;
            reader.ptr(None).expect("curve reference");
            lists(reader)
        })
    }

    #[test]
    fn a_reference_to_a_group_names_the_members_and_opens_no_list_for_them() {
        let mut bytes = vec![1, 0];
        for class in ["moGeneralCurveRef_w", "moCompEntGroup_c"] {
            bytes.extend(declaration(class));
        }
        bytes.extend(unit(&declaration("moUnitComponent_c")));
        bytes.extend([0, 0, 0, 0, 1, 0]);
        // Each declared class and its object take two indices, from zero.
        let [reference, component] = [0x8000_u16, 0x8004].map(|tag| tag.to_le_bytes().to_vec());
        bytes.extend(curve([
            reference,
            declaration("moCompProfile_c"),
            component,
        ]));
        bytes.extend(declaration("moCompEdge_c"));
        let list = ReferenceList {
            at: 2,
            items: Some(vec![Some(WalkedEntity::Group(vec![WalkedEntity::Curve(
                7,
            )]))]),
        };
        assert_eq!(walked(&bytes), [list]);
    }

    /// Lays the objects of a weld bead out from the start of a stream, and reads it. `tail` zero
    /// bytes follow the edge that starts the path of a side.
    fn read_bead(sides: usize, tail: usize) -> Vec<(usize, Option<super::WalkedBead>)> {
        use crate::carchive::reader::Trace;

        let mut bytes = Vec::new();
        let mut trace = Vec::new();
        let mut items = Vec::new();
        let mut open = |bytes: &mut Vec<u8>, class: &str| {
            trace.push(Trace {
                class: class.into(),
                at: bytes.len(),
                body: bytes.len() + 2,
            });
            bytes.extend([0x01, 0x80]);
        };
        let mut list = |bytes: &mut Vec<u8>, count: u16| {
            open(bytes, "suObList");
            bytes.extend(count.to_le_bytes());
            for _ in 0..count {
                items.push(bytes.len());
                bytes.extend([0x02, 0x80, 7, 7]);
            }
        };
        let mut starts = Vec::new();
        for _ in 0..sides {
            starts.push(bytes.len());
            bytes.extend([0x03, 0x80]);
            for count in [1, 2, 1] {
                list(&mut bytes, count);
            }
            bytes.extend(vec![0; tail]);
            bytes.extend([1, 0, 0, 0, 2, 0, 0, 0]);
            bytes.extend(0.003_f64.to_le_bytes());
        }
        if sides == 1 {
            bytes.extend([0; 2]);
        }
        list(&mut bytes, 3);
        bytes.extend([0; 8]);
        trace.extend(starts.iter().map(|&at| Trace {
            class: "weldBeadSideData_c".into(),
            at,
            body: at + 2,
        }));
        trace.sort_by_key(|object| object.at);
        read_with(&bytes, None, |reader| {
            reader.trace = trace;
            for (number, at) in (1..).zip(items) {
                reader.ends.insert(at, at + 4);
                let face = WalkedEntity::Face(vec![number]);
                reader.entities.insert(at, Some(face));
            }
            super::weld_beads(reader)
        })
    }

    #[test]
    fn a_weld_bead_holds_its_sides_and_then_its_path() {
        let faces = |numbers: std::ops::Range<u32>| {
            let faces = numbers.map(|number| Some(WalkedEntity::Face(vec![number])));
            faces.collect::<Vec<_>>()
        };
        for (count, sides) in [(1_u32, 1_usize), (2, 2)] {
            let beads = read_bead(sides, super::EDGE_TAIL);
            let [(0, Some(bead))] = &beads[..] else {
                panic!("one bead")
            };
            assert_eq!(bead.sides.len(), sides);
            for (first, side) in (1..).step_by(4).zip(&bead.sides) {
                assert_eq!(
                    side.faces,
                    [faces(first..first + 1), faces(first + 1..first + 3)]
                );
                assert_eq!(side.starts, faces(first + 3..first + 4));
                assert_eq!((side.words, side.value), ([1, 2], 0.003));
            }
            let last = 4 * count + 1;
            assert_eq!(bead.path, faces(last..last + 3));
        }
        assert_eq!(read_bead(1, super::EDGE_TAIL - 4), [(0, None)]);
    }

    #[test]
    fn a_member_of_a_group_follows_the_tail_of_a_multiple_edge() {
        let read = |zeros: usize| {
            let mut bytes = vec![1, 0];
            for class in ["moGeneralCurveRef_w", "moCompEntGroup_c"] {
                bytes.extend(declaration(class));
            }
            bytes.extend(unit(&declaration("moUnitComponent_c")));
            bytes.extend([0, 0, 0, 0, 2, 0]);
            // Each declared class and its object take two indices, from zero.
            let [reference, component] = [0x8000_u16, 0x8004].map(|tag| tag.to_le_bytes().to_vec());
            bytes.extend(declaration("moCompMultiEdge_c"));
            bytes.extend(unit(&component));
            bytes.extend([0; 4]);
            bytes.extend([0; 66]);
            bytes.extend([2, 0, 0, 0, 2]);
            bytes.extend(vec![0; zeros]);
            bytes.extend(curve([
                reference,
                declaration("moCompProfile_c"),
                component,
            ]));
            bytes.extend(declaration("moCompEdge_c"));
            walked(&bytes)
        };
        let group = |members| ReferenceList {
            at: 2,
            items: Some(vec![Some(WalkedEntity::Group(members))]),
        };
        assert_eq!(read(71), [group(vec![WalkedEntity::Curve(7)])]);
        assert_ne!(read(70), [group(vec![WalkedEntity::Curve(7)])]);
    }
}
