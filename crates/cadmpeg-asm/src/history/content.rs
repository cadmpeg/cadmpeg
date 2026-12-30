// SPDX-License-Identifier: Apache-2.0
//! Compare two revisions of an entity by the content that is not framing or
//! attribute data (`docs/formats/asm.md` sections 3.2 and 5.1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::sab::{Record, Token};

/// The payload fields of `record`. The first retained snapshot record keeps
/// the entity name chain that the `End-of-ASM-History-Section` chain wraps
/// at the start of its tokens; its fields follow the terminal identifier.
pub fn payload(record: &Record) -> &[Token] {
    let mut rest = record.name.as_str();
    for (index, token) in record.tokens.iter().enumerate() {
        match token {
            Token::SubIdent(part) => {
                let Some(tail) = rest
                    .strip_prefix(part.as_str())
                    .and_then(|suffix| suffix.strip_prefix('-'))
                else {
                    break;
                };
                rest = tail;
            }
            Token::Ident(part) if rest == part => {
                if let Some(tokens) = index
                    .checked_add(1)
                    .and_then(|start| record.tokens.get(start..))
                {
                    return tokens;
                }
                break;
            }
            _ => break,
        }
    }
    &record.tokens
}

/// Whether two revisions of an entity have the same name and payload, without
/// the reference to the head of the attribute chain, the first payload field.
pub fn same_content(before: &Record, after: &Record) -> bool {
    if before.name != after.name {
        return false;
    }
    let (before, after) = (payload(before), payload(after));
    match (before.split_first(), after.split_first()) {
        (Some((Token::Ref(_), before)), Some((Token::Ref(_), after))) => before == after,
        _ => before == after,
    }
}

/// Whether the change of an entity from the revision `before` to the revision
/// `after` changes attribute data alone. `None` is an entity that a state does
/// not hold.
pub fn changes_attributes_only(before: Option<&Record>, after: Option<&Record>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => {
            (before.is_attribute() && after.is_attribute()) || same_content(before, after)
        }
        (before, after) => before.or(after).is_none_or(Record::is_attribute),
    }
}

#[cfg(test)]
mod tests;
