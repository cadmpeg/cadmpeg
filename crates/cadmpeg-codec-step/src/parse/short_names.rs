// SPDX-License-Identifier: Apache-2.0
//! Short entity names.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]
//!
//! ISO 10303-21 lets an exchange structure name an entity by the short
//! name its schema assigns. `short-names.txt` is the ISO 10303 short-name
//! list as ISO publishes it at
//! <https://standards.iso.org/iso/10303/tech/short_names/short-names.txt>:
//! one entity name and its short name per line.

use std::sync::OnceLock;

const LIST: &str = include_str!("short_names/short-names.txt");

fn table() -> &'static [(&'static str, &'static str)] {
    static TABLE: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut pairs: Vec<(&str, &str)> = LIST
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let entity = fields.next()?;
                let short = fields.next()?;
                (fields.next().is_none() && short != entity).then_some((short, entity))
            })
            .collect();
        pairs.sort_unstable();
        pairs
    })
}

pub(super) fn entity_name(name: &str) -> Option<&'static str> {
    let table = table();
    table
        .binary_search_by(|(short, _)| (*short).cmp(name))
        .ok()
        .and_then(|index| table.get(index))
        .map(|entry| entry.1)
}
