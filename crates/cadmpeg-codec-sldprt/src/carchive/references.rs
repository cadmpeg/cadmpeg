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
