// SPDX-License-Identifier: Apache-2.0
//! The counted lists of references that the feature objects of a stream hold.

use super::reader::{Reader, WalkedEntity};

/// What the class of an object that wraps one referenced component ends with.
const WRAPPER_SUFFIX: &str = "Ref_w";
/// The classes that end a list of references that holds fewer objects than it
/// counts.
const LIST_ENDS: &[&str] = &["moNodeName_c", "moPMarkRecord_c", "moPerBodyChooserData_c"];

/// A little-endian u16 count and that many `*Ref_w` objects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReferenceList {
    /// Where the first object stands.
    pub(crate) at: usize,
    /// What each object names, in order. `None` where the walk read fewer
    /// objects than the list counts.
    pub(crate) items: Option<Vec<Option<WalkedEntity>>>,
}

/// The lists that the walk of `reader` read, in stream order. A u16 count
/// stands before the first object of a list, and u16 `0` before each other
/// one.
pub(super) fn lists(reader: &Reader<'_>) -> Vec<ReferenceList> {
    let mut lists = Vec::new();
    let mut open: Option<(ReferenceList, usize)> = None;
    let mut trace = reader.trace.iter().peekable();
    while let Some(object) = trace.next() {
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
        let component = trace.peek().filter(|component| component.at == object.body);
        let entity = component.and_then(|component| reader.component(component.at));
        if let Some(items) = &mut list.items {
            items.push(entity);
        }
        *left -= 1;
        if *left == 0 {
            lists.extend(open.take().map(|(list, _)| list));
        }
    }
    lists.extend(open.map(|(list, _)| cut(&list)));
    lists
}

/// `list` where the walk did not read all of its objects.
fn cut(list: &ReferenceList) -> ReferenceList {
    ReferenceList {
        at: list.at,
        items: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{lists, ReferenceList};
    use crate::carchive::reader::{Trace, WalkedEntity};
    use crate::test_support::carchive::{declaration, read_with};

    /// The lists of objects of the classes `objects`, each after its u16 lead
    /// and with a component at its body.
    fn listed(objects: &[(u16, &str)]) -> Vec<(usize, Option<usize>)> {
        let bytes: Vec<u8> = objects
            .iter()
            .flat_map(|(lead, _)| [lead.to_le_bytes(), [0; 2]].concat())
            .collect();
        read_with(&bytes, None, |reader| {
            for (index, (_, class)) in objects.iter().enumerate() {
                let at = 4 * index + 2;
                for (class, at) in [(*class, at), ("moCompFace_c", at + 1)] {
                    reader.trace.push(Trace {
                        class: class.into(),
                        body: at + 1,
                        at,
                    });
                }
            }
            let lists = lists(reader).into_iter();
            lists
                .map(|list| (list.at, list.items.map(|items| items.len())))
                .collect()
        })
    }

    #[test]
    fn a_count_stands_before_the_first_reference_of_a_list() {
        let read = listed(&[
            (2, "moPlaneRef_w"),
            (0, "moSingleFaceRef_w"),
            (0, "moPlaneRef_w"),
            (1, "moSolidRef_w"),
        ]);
        assert_eq!(read, [(2, Some(2)), (14, Some(1))]);
    }

    #[test]
    fn a_list_with_fewer_objects_than_it_counts_states_none_of_them() {
        let plane = (2, "moPlaneRef_w");
        assert_eq!(listed(&[plane]), [(2, None)]);
        for next in ["moSolidRef_w", "moPerBodyChooserData_c"] {
            let solid = next == "moSolidRef_w";
            let read = listed(&[plane, (1, next)]);
            let second = solid.then_some((6, Some(1)));
            assert_eq!(
                read,
                [Some((2, None)), second]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_curve_reference_names_the_sketch_of_its_profile_component() {
        let mut bytes = vec![1, 0];
        for class in [
            "moGeneralCurveRef_w",
            "moCompProfile_c",
            "moUnitComponent_c",
        ] {
            bytes.extend(declaration(class));
        }
        bytes.extend([2, 0, 0, 0]);
        bytes.extend([0; 39]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes.extend([7, 0, 0, 0, 1, 2, 3, 4]);
        bytes.extend([0xc7, 0xcf, 0xff, 0xff].repeat(3));
        bytes.extend([0; 4]);
        bytes.extend(19000_u32.to_le_bytes());
        bytes.extend([0; 12]);
        bytes.extend([0xff; 4]);
        bytes.extend(7_u32.to_le_bytes());
        bytes.extend(declaration("moCompEdge_c"));
        let read = read_with(&bytes, Some(19000), |reader| {
            reader.p = 2;
            reader.ptr(None).expect("curve reference");
            lists(reader)
        });
        let list = ReferenceList {
            at: 2,
            items: Some(vec![Some(WalkedEntity::Sketch(7))]),
        };
        assert_eq!(read, [list]);
    }
}
