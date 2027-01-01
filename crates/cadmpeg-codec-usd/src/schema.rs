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

use crate::color::ColorSpace;
use std::collections::BTreeSet;

use cadmpeg_ir::unknown::part::Cause;

use crate::stage::{Prim, Resolved};
use crate::text::value::{typed, Typed};

#[derive(Debug, Default, Clone)]
pub(crate) struct Issues {
    pub(crate) malformed: Vec<(String, String)>,
    pub(crate) animated: BTreeSet<String>,
    pub(crate) color_spaces: BTreeSet<String>,
    pub(crate) clamped: BTreeSet<String>,
}

impl Issues {
    pub(crate) fn extend(&mut self, other: Self) {
        self.malformed.extend(other.malformed);
        self.animated.extend(other.animated);
        self.color_spaces.extend(other.color_spaces);
        self.clamped.extend(other.clamped);
    }

    /// Records `place` when a colour or opacity there lies outside 0 to 1 and
    /// is clamped to the range.
    pub(crate) fn note_clamped(&mut self, place: &str, values: &[f64]) {
        if values.iter().any(|value| *value < 0.0 || *value > 1.0) {
            self.clamped.insert(place.to_owned());
        }
    }

    pub(crate) fn malformed(&mut self, prim: &Prim<'_>, name: &str, reason: impl Into<String>) {
        self.malformed
            .push((format!("{}.{name}", prim.path), reason.into()));
    }

    pub(crate) fn cause_since(&self, since: usize) -> Cause {
        if self.malformed.len() > since {
            Cause::Unreadable
        } else {
            Cause::Undecoded
        }
    }
}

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

/// The one value of `value`, which is no array.
pub(crate) fn one<T: Clone>(value: &Typed, components: fn(&Typed) -> Option<&[T]>) -> Option<T> {
    match components(value) {
        Some([one]) if !value.array => Some(one.clone()),
        _ => None,
    }
}

fn scalar<T: Clone>(
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
    expected: &str,
    components: fn(&Typed) -> Option<&[T]>,
) -> Option<T> {
    read_attribute(prim, name, issues, expected, |value| one(value, components))
}

pub(crate) fn token(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<String> {
    scalar(prim, name, issues, "expected one token", Typed::texts)
}

/// Matches `stated` against `choices`, and names one that is not allowed.
pub(crate) fn choose<T: Copy>(
    stated: &str,
    name: &str,
    choices: &[(&str, T)],
    unread: &mut Vec<String>,
) -> Option<T> {
    let found = choices.iter().find(|(token, _)| *token == stated);
    if found.is_none() {
        unread.push(format!("{name} ({stated})"));
    }
    found.map(|(_, value)| *value)
}

/// Reads a token that must be one of `choices`, and names one that is not.
pub(crate) fn choice<T: Copy>(
    prim: &Prim<'_>,
    name: &str,
    choices: &[(&str, T)],
    issues: &mut Issues,
    unread: &mut Vec<String>,
) -> Option<T> {
    let stated = token(prim, name, issues)?;
    choose(&stated, name, choices, unread)
}

pub(crate) fn tokens(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<String>> {
    read_attribute(prim, name, issues, "expected a token array", |value| {
        value.texts().filter(|_| value.array).map(<[_]>::to_vec)
    })
}

fn read_slice<T: Clone>(
    prim: &Prim<'_>,
    name: &str,
    issues: &mut Issues,
    array: bool,
    width: usize,
    expected: impl std::fmt::Display,
    slice: impl FnOnce(&Typed) -> Option<&[T]>,
) -> Option<Vec<T>> {
    read_attribute(prim, name, issues, expected, |value| {
        slice(value)
            .filter(|_| value.array == array && value.width() == width)
            .map(<[_]>::to_vec)
    })
}

pub(crate) fn integer(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<i128> {
    scalar(prim, name, issues, "expected one integer", Typed::integers)
}

pub(crate) fn integers(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<i128>> {
    read_slice(
        prim,
        name,
        issues,
        true,
        1,
        "expected an integer array",
        Typed::integers,
    )
}

pub(crate) fn integer_tuples(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<i128>> {
    let expected = format_args!("expected an array of {width}-component integers");
    read_slice(prim, name, issues, true, width, expected, Typed::integers)
}

pub(crate) fn boolean(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<bool> {
    scalar(prim, name, issues, "expected one bool", Typed::bools)
}

pub(crate) fn real(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<f64> {
    scalar(prim, name, issues, "expected one real", Typed::reals)
}

pub(crate) fn reals(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<f64>> {
    let expected = format_args!("expected an array of {width}-component reals");
    read_slice(prim, name, issues, true, width, expected, Typed::reals)
}

pub(crate) fn vector(
    prim: &Prim<'_>,
    name: &str,
    width: usize,
    issues: &mut Issues,
) -> Option<Vec<f64>> {
    let expected = format_args!("expected a {width}-component tuple");
    read_slice(prim, name, issues, false, width, expected, Typed::reals)
}

pub(crate) fn vectors3(prim: &Prim<'_>, name: &str, issues: &mut Issues) -> Option<Vec<[f64; 3]>> {
    let values = reals(prim, name, 3, issues)?;
    Some(
        values
            .chunks_exact(3)
            .map(|chunk| [chunk[0], chunk[1], chunk[2]])
            .collect(),
    )
}

pub(crate) fn index(value: i128) -> Option<usize> {
    usize::try_from(value).ok()
}

pub(crate) fn color_space(
    stage: &crate::stage::Stage<'_>,
    prim: &crate::stage::Prim<'_>,
    attribute: &str,
    issues: &mut crate::schema::Issues,
) -> ColorSpace {
    let authored = if prim.attribute_metadata(attribute, "colorSpace").is_some() {
        prim.attribute_metadata_text(attribute, "colorSpace")
            .map(str::to_owned)
            .or_else(|| Some("unknown".to_owned()))
    } else {
        None
    };
    let space = authored.or_else(|| {
        let mut current = Some(prim);
        while let Some(owner) = current {
            if owner.api_schemas().contains("ColorSpaceAPI") {
                if let Some(name) = crate::schema::token(owner, "colorSpace:name", issues)
                    .filter(|name| !name.is_empty())
                {
                    return Some(name);
                }
            }
            current = owner.parent.and_then(|parent| stage.prims.get(parent));
        }
        None
    });
    let space = match space.as_deref().unwrap_or("") {
        "" | "lin_rec709_scene" | "lin_rec709" | "lin_srgb" | "raw" | "data" | "identity" => {
            ColorSpace::Linear
        }
        "srgb_rec709_scene" | "srgb_rec709_display" | "srgb_texture" | "sRGB" => ColorSpace::Srgb,
        _ => ColorSpace::Unsupported,
    };
    if space == ColorSpace::Unsupported {
        issues
            .color_spaces
            .insert(format!("{}.{attribute}", prim.path));
    }
    space
}

#[cfg(test)]
mod tests;
