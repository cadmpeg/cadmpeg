// SPDX-License-Identifier: Apache-2.0
//! Symbol rows of `LargeText`.

use super::fields::{Token, Walker};
use cadmpeg_core::decode::View;
use std::collections::BTreeSet;

/// One symbol row with the identity of the set that holds it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Parameter<'a> {
    pub(super) owner: Option<i64>,
    pub(super) kind: Option<i64>,
    /// The ordinal of the set in the section.
    pub(super) set: usize,
    /// The ordinal of the row in its table, null slots included.
    pub(super) slot: usize,
    pub(super) alternate: bool,
    pub(super) name: &'a [u8],
    pub(super) class: Option<i64>,
    pub(super) attributes: Option<i64>,
    pub(super) value: Token<'a>,
    pub(super) value_kind: Option<i64>,
    pub(super) unit: Option<i64>,
    pub(super) description: &'a [u8],
    /// Whether the code tree of the set's relations names the row.
    pub(super) in_relation: bool,
}

#[derive(Default, Clone, Copy)]
struct Set {
    field: usize,
    owner: Option<i64>,
    kind: Option<i64>,
    ordinal: usize,
}

pub(super) fn holds_symbols(section: &View<'_>) -> bool {
    [&b"\xe0\x00rsd_main_tbl\0"[..], b"\xe0\x00relsym_set_arr\0"]
        .iter()
        .any(|label| cadmpeg_core::bytes::contains(section.window(), label))
}

/// The rows of every symbol set, or `None` where the stored counts do not
/// close at a field that follows the sets.
pub(super) fn read(section: View<'_>) -> Option<Vec<Parameter<'_>>> {
    let mut walker = Walker::new(section)?;
    let mut set = None::<Set>;
    let (mut declared, mut sets, mut remaining, mut slot) = (None, 0_usize, 0_usize, 0_usize);
    let (mut row_base, mut in_row, mut current_value) = (None, false, false);
    let (mut description, mut unit, mut restricted) = (None, None, false);
    let (mut in_tree, mut tree_owner, mut tree_kind) = (false, None, None);
    let mut in_relation = BTreeSet::new();
    let mut parameters: Vec<Parameter<'_>> = Vec::new();
    loop {
        let (field, token) = walker.event()?;
        let name = walker.name(field)?;
        match (name, token) {
            (b"rsd_shared_tbl" | b"rsd_nosync_tbl" | b"restrict_table", _) => {
                (remaining == 0 && declared == Some(sets)).then_some(())?;
                for row in &mut parameters {
                    row.in_relation = !row.alternate && in_relation.contains(&(row.set, row.slot));
                }
                return Some(parameters);
            }
            (b"size", Token::Integer(Some(count))) if set.is_none() => {
                declared.get_or_insert(usize::try_from(count).ok()?);
            }
            (b"relsym_set_arr", Token::Array(count)) => declared = Some(count),
            (b"relsym_set_arr", Token::Null) => {
                (remaining == 0).then_some(())?;
                sets = sets.checked_add(1)?;
                in_row = false;
            }
            (b"p_set" | b"relsym_set_arr", Token::Open) => {
                (remaining == 0).then_some(())?;
                set = Some(Set {
                    field,
                    ordinal: sets,
                    ..Set::default()
                });
                sets = sets.checked_add(1)?;
                (in_row, in_tree) = (false, false);
            }
            (b"symtbl" | b"alt_symtbl", _) => {
                in_row = false;
                current_value = false;
                match token {
                    Token::Array(count) => {
                        (remaining == 0).then_some(())?;
                        remaining = count;
                        slot = 0;
                    }
                    Token::Null if remaining == 0 => {}
                    Token::Null => {
                        remaining = remaining.checked_sub(1)?;
                        slot = slot.checked_add(1)?;
                    }
                    Token::Open => {
                        let set = set?;
                        remaining = remaining.checked_sub(1)?;
                        in_row = true;
                        row_base.get_or_insert(field);
                        parameters.push(Parameter {
                            owner: set.owner,
                            kind: set.kind,
                            set: set.ordinal,
                            slot,
                            alternate: name == b"alt_symtbl",
                            name: &[],
                            class: None,
                            attributes: None,
                            value: Token::Null,
                            value_kind: None,
                            unit: None,
                            description: &[],
                            in_relation: false,
                        });
                        slot = slot.checked_add(1)?;
                    }
                    _ => return None,
                }
                continue;
            }
            (b"relset_code_tree", _) => in_tree = token == Token::Open,
            (b"relset_bak_code_tree", _) => in_tree = false,
            (b"own_id", Token::Integer(value)) if in_tree => tree_owner = value,
            (b"own_type", Token::Integer(value)) if in_tree => tree_kind = value,
            (b"sym_id", Token::Integer(Some(named))) if in_tree => {
                let set = set?;
                if (tree_owner, tree_kind) == (set.owner, set.kind) {
                    if let Ok(named) = usize::try_from(named) {
                        in_relation.insert((set.ordinal, named));
                    }
                }
            }
            _ => {}
        }
        if let Some(set) = &mut set {
            match (field.checked_sub(set.field), token) {
                (Some(1), Token::Integer(value)) => set.owner = value,
                (Some(2), Token::Integer(value)) => set.kind = value,
                _ => {}
            }
        }
        let Some(parameter) = parameters.last_mut().filter(|_| in_row) else {
            continue;
        };
        match (field.checked_sub(row_base?), name, token) {
            (Some(1), b"name", Token::Text(value)) => parameter.name = value,
            (Some(2), b"sym_class", Token::Integer(value)) => parameter.class = value,
            (Some(3), b"attr", Token::Integer(value)) => parameter.attributes = value,
            (Some(4), b"value", Token::Open) => current_value = true,
            (_, b"bak_val", _) => current_value = false,
            (_, b"type", Token::Integer(value)) if current_value => parameter.value_kind = value,
            (_, value_name, value) if current_value && value_name.starts_with(b"value(") => {
                parameter.value = value;
            }
            (_, b"description", Token::Text(value))
                if *description.get_or_insert(field) == field =>
            {
                parameter.description = value;
            }
            (_, b"sym_rstr", token) => restricted = token == Token::Open,
            (_, b"sym_bak_rstr", _) => restricted = false,
            (_, b"unit_id", Token::Integer(value))
                if restricted && *unit.get_or_insert(field) == field =>
            {
                parameter.unit = value;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
