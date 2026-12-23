// SPDX-License-Identifier: Apache-2.0
//! Schema readers over composed prims (spec §10 to §15).
//!
//! Each reader takes a stage prim and returns the schema's data in scene
//! units and the source's own conventions. [`Issues`] collects what the
//! readers could not read, for the loss notes.

pub(crate) mod curves;
pub(crate) mod intrinsic;
pub(crate) mod mesh;
pub(crate) mod patch;
pub(crate) mod physics;
pub(crate) mod physx;
pub(crate) mod shading;
pub(crate) mod texture;
pub(crate) mod xform;

use std::collections::BTreeSet;

use cadmpeg_ir::unknown::part::Cause;

use crate::stage::{Prim, Resolved};
use crate::text::value::{typed, Typed};

/// What the schema readers could not read, by attribute path.
#[derive(Debug, Default, Clone)]
pub(crate) struct Issues {
    /// Attributes whose value does not have its declared type, with the
    /// reason.
    pub(crate) malformed: Vec<(String, String)>,
    /// Attributes with time samples or a spline.
    pub(crate) animated: BTreeSet<String>,
    /// Color attributes whose source space is not converted.
    pub(crate) color_spaces: BTreeSet<String>,
}

impl Issues {
    pub(crate) fn malformed(&mut self, prim: &Prim<'_>, name: &str, reason: impl Into<String>) {
        self.malformed
            .push((format!("{}.{name}", prim.path), reason.into()));
    }

    /// Why reads that began when `since` values were malformed found no
    /// value that a record needs: unreadable where they recorded a malformed
    /// value, undecoded where the prim states none.
    pub(crate) fn cause_since(&self, since: usize) -> Cause {
        if self.malformed.len() > since {
            Cause::Unreadable
        } else {
            Cause::Undecoded
        }
    }
}

/// The typed value of attribute `name` at the default time, or `None` when
/// it has no value or its value is malformed.
pub(crate) fn attribute(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Typed> {
    if prim.is_animated(name) {
        issues.animated.insert(format!("{}.{name}", prim.path));
    }
    let (value, spec) = match prim.resolve(name)? {
        Resolved::Default(value, spec) | Resolved::FirstSample(value, spec) => (value, spec),
        Resolved::Blocked => return None,
    };
    match typed(value, &spec.type_name, spec.array) {
        Ok(typed) => Some(typed),
        Err(error) => {
            issues.malformed(prim, name, error.to_string());
            None
        }
    }
}

/// Attribute `name` as `read` takes it from the typed value. A value that
/// `read` refuses is malformed, and the reason is `expected`.
fn read_attribute<T>(
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
    expected: impl std::fmt::Display,
    read: impl FnOnce(&Typed) -> Option<T>,
) -> Option<T> {
    let value = attribute(prim, name, issues)?;
    let taken = read(&value);
    if taken.is_none() {
        issues.malformed(prim, name, expected.to_string());
    }
    taken
}

/// The token or string value of attribute `name`.
pub(crate) fn token(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<String> {
    read_attribute(
        prim,
        name,
        issues,
        "expected one token",
        |value| match value.texts() {
            Some([text]) if !value.array => Some(text.clone()),
            _ => None,
        },
    )
}

/// The token-array value of attribute `name`.
pub(crate) fn tokens(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<String>> {
    read_attribute(prim, name, issues, "expected a token array", |value| {
        value.texts().filter(|_| value.array).map(<[_]>::to_vec)
    })
}

/// The scalar integer value of attribute `name`.
pub(crate) fn integer(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<i128> {
    read_attribute(
        prim,
        name,
        issues,
        "expected one integer",
        |value| match value.integers() {
            Some([number]) if !value.array => Some(*number),
            _ => None,
        },
    )
}

/// The integer-array value of attribute `name`.
pub(crate) fn integers(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<i128>> {
    read_attribute(prim, name, issues, "expected an integer array", |value| {
        value
            .integers()
            .filter(|_| value.array && value.width() == 1)
            .map(<[_]>::to_vec)
    })
}

/// The integer-array value of attribute `name`, `width` components per
/// element.
pub(crate) fn integer_tuples(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<i128>> {
    let expected = format_args!("expected an array of {width}-component integers");
    read_attribute(prim, name, issues, expected, |value| {
        value
            .integers()
            .filter(|_| value.array && value.width() == width)
            .map(<[_]>::to_vec)
    })
}

/// The scalar bool value of attribute `name`.
pub(crate) fn boolean(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<bool> {
    read_attribute(
        prim,
        name,
        issues,
        "expected one bool",
        |value| match value.bools() {
            Some([flag]) if !value.array => Some(*flag),
            _ => None,
        },
    )
}

/// The real-array value of attribute `name`, `width` components per element.
pub(crate) fn reals(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<f64>> {
    let expected = format_args!("expected an array of {width}-component reals");
    read_attribute(prim, name, issues, expected, |value| {
        value
            .reals()
            .filter(|_| value.array && value.width() == width)
            .map(<[_]>::to_vec)
    })
}

/// The tuple value of attribute `name`, `width` real components.
pub(crate) fn vector(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<f64>> {
    let expected = format_args!("expected a {width}-component tuple");
    read_attribute(prim, name, issues, expected, |value| {
        value
            .reals()
            .filter(|_| !value.array && value.width() == width)
            .map(<[_]>::to_vec)
    })
}

/// The real-array value of attribute `name` as `[x, y, z]` triples.
pub(crate) fn vectors3(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<[f64; 3]>> {
    let values = reals(prim, name, 3, issues)?;
    Some(
        values
            .chunks_exact(3)
            .map(|chunk| [chunk[0], chunk[1], chunk[2]])
            .collect(),
    )
}

/// One `usize` index from a source integer.
pub(crate) fn index(value: i128) -> Option<usize> {
    usize::try_from(value).ok()
}

#[cfg(test)]
mod tests;
