// SPDX-License-Identifier: Apache-2.0
//! The number lists of a representation: millions of values in one text node,
//! separated by white space and commas in any mix.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

/// The values of a list, split at white space and commas.
pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', ',', '\n', '\r', '\t'])
        .filter(|token| !token.is_empty())
}

/// Exactly `N` finite numbers separated by white space.
pub(crate) fn array<const N: usize>(text: &str) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    let mut iter = text.split_whitespace();
    for slot in &mut values {
        *slot = iter
            .next()?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())?;
    }
    iter.next().is_none().then_some(values)
}

/// Reads a list of finite values in tuples of `N`, calling `charge(entry_count)`
/// before allocating or storing the output.
pub(crate) fn tuples<const N: usize, T>(
    text: &str,
    limit: usize,
    mut charge: impl FnMut(usize) -> Result<(), CodecError>,
    make: impl FnMut([f64; N]) -> Option<T>,
) -> Result<Result<Vec<T>, String>, CodecError> {
    let max_tokens = limit.checked_mul(N).and_then(|value| value.checked_add(1));
    let mut count = 0_usize;
    for _ in tokens(text) {
        let Some(next) = count.checked_add(1) else {
            return Ok(Err(format!("holds more than {limit} entries")));
        };
        count = next;
        if max_tokens.is_some_and(|cap| count >= cap) {
            return Ok(Err(format!("holds more than {limit} entries")));
        }
    }
    let Some(remainder) = count.checked_rem(N) else {
        return Ok(Err("tuple size is zero".to_owned()));
    };
    if remainder != 0 {
        return Ok(Err(format!("ends inside a group of {N} values")));
    }
    let Some(entries) = count.checked_div(N) else {
        return Ok(Err("tuple size is zero".to_owned()));
    };
    if entries > limit {
        return Ok(Err(format!("holds more than {limit} entries")));
    }
    parse_counted_tuples(text, entries, &mut charge, make)
}

/// Reads an exact number of finite tuples of `N`, returning the actual entry
/// count without charging or allocating when it differs from `expected`.
pub(crate) fn tuples_exact<const N: usize, T>(
    text: &str,
    expected: usize,
    mut charge: impl FnMut(usize) -> Result<(), CodecError>,
    make: impl FnMut([f64; N]) -> Option<T>,
) -> Result<Result<Vec<T>, TupleExactError>, CodecError> {
    let max_tokens = expected
        .checked_mul(N)
        .and_then(|value| value.checked_add(1));
    let mut count = 0_usize;
    for _ in tokens(text) {
        let Some(next) = count.checked_add(1) else {
            return Ok(Err(TupleExactError::MoreThan(expected)));
        };
        count = next;
        if max_tokens.is_some_and(|cap| count >= cap) {
            return Ok(Err(TupleExactError::MoreThan(expected)));
        }
    }
    let Some(remainder) = count.checked_rem(N) else {
        return Ok(Err(TupleExactError::Problem(
            "tuple size is zero".to_owned(),
        )));
    };
    if remainder != 0 {
        return Ok(Err(TupleExactError::Problem(format!(
            "ends inside a group of {N} values"
        ))));
    }
    let Some(entries) = count.checked_div(N) else {
        return Ok(Err(TupleExactError::Problem(
            "tuple size is zero".to_owned(),
        )));
    };
    if entries != expected {
        return Ok(Err(TupleExactError::WrongCount(entries)));
    }
    match parse_counted_tuples(text, entries, &mut charge, make)? {
        Ok(values) => Ok(Ok(values)),
        Err(problem) => Ok(Err(TupleExactError::Problem(problem))),
    }
}

pub(crate) enum TupleExactError {
    WrongCount(usize),
    MoreThan(usize),
    Problem(String),
}

fn parse_counted_tuples<const N: usize, T>(
    text: &str,
    entries: usize,
    charge: &mut impl FnMut(usize) -> Result<(), CodecError>,
    mut make: impl FnMut([f64; N]) -> Option<T>,
) -> Result<Result<Vec<T>, String>, CodecError> {
    if entries == 0 {
        return Ok(Ok(Vec::new()));
    }
    charge(entries)?;
    let mut out = Vec::with_capacity(entries);
    let mut tuple = [0.0_f64; N];
    let mut filled = 0_usize;
    for token in tokens(text) {
        let value = match token.parse::<f64>() {
            Ok(value) if value.is_finite() => value,
            _ => {
                return Ok(Err(format!(
                    "holds `{}`, which is not a finite number",
                    shorten(token)
                )));
            }
        };
        if let Some(slot) = tuple.get_mut(filled) {
            *slot = value;
        }
        filled = match filled.checked_add(1) {
            Some(next) => next,
            None => return Ok(Err("tuple counter overflow".to_owned())),
        };
        if filled == N {
            let Some(item) = make(tuple) else {
                return Ok(Err("holds a value that is not finite".to_owned()));
            };
            out.push(item);
            filled = 0;
        }
    }
    Ok(Ok(out))
}

/// A bounded form of a value for a message.
fn shorten(token: &str) -> String {
    token.chars().take(32).collect()
}
