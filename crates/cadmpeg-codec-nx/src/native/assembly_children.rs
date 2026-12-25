// SPDX-License-Identifier: Apache-2.0
//! Ordered child parts that the placement part references select.

use std::collections::BTreeSet;

use crate::container::Container;

/// Reference code of the entries whose order the part references follow.
const ORDER_CODE: &str = "O";
/// Reference code of the entries that restrict the ordered children.
const RESTRICT_CODE: &str = "R";

/// Child-part names in the order of the ascending distinct part references.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::native) struct AssemblyChildren {
    pub(in crate::native) names: Vec<String>,
    /// `O` children without an `R` entry were removed from the order.
    pub(in crate::native) restricted: bool,
}

fn is_part_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("prt"))
}

/// Child names of the `O` entries in first serialized order, without the
/// owning part at string ordinal zero. When a child has an `R` entry, the
/// children without one leave the order.
fn ordered_children(strings: &[String], entries: &[[u32; 4]]) -> AssemblyChildren {
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    let mut restricting = BTreeSet::new();
    for [name, code, _, _] in entries {
        let (Ok(name), Ok(code)) = (usize::try_from(*name), usize::try_from(*code)) else {
            continue;
        };
        if name == 0 {
            continue;
        }
        let (Some(name), Some(code)) = (strings.get(name), strings.get(code)) else {
            continue;
        };
        if !is_part_name(name) {
            continue;
        }
        match code.as_str() {
            ORDER_CODE => {
                if seen.insert(name.as_str()) {
                    ordered.push(name.as_str());
                }
            }
            RESTRICT_CODE => {
                restricting.insert(name.as_str());
            }
            _ => {}
        }
    }
    let all = ordered.len();
    if !restricting.is_empty() {
        ordered.retain(|name| restricting.contains(name));
    }
    AssemblyChildren {
        restricted: ordered.len() != all,
        names: ordered.into_iter().map(str::to_owned).collect(),
    }
}

pub(in crate::native) fn assembly_children(container: &Container<'_>) -> AssemblyChildren {
    container
        .part_external_reference_entries()
        .map_or_else(AssemblyChildren::default, |(strings, entries)| {
            ordered_children(&strings, &entries)
        })
}
