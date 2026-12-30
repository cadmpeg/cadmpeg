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
}
