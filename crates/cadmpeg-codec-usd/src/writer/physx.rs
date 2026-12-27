// SPDX-License-Identifier: Apache-2.0
//! Writes the settings of the carried solver schemas (spec §16.8, §16.9).
//!
//! A relationship target is written as a placeholder that names its record;
//! the placeholders are replaced by prim paths when the layer is complete,
//! since a target can be a prim written after the relationship.

use std::collections::BTreeMap;

use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};

use super::text::{api_schemas, float, quoted, real};
use crate::schema::physx::{attributes, holder, solver, split, Attribute, Holder, Value};

pub(super) const MARK: char = '\u{1}';

pub(super) fn placeholder(target: &SolverTarget) -> Option<String> {
    match target {
        SolverTarget::Occurrence { occurrence } => {
            Some(format!("{MARK}occurrence:{occurrence}{MARK}"))
        }
        SolverTarget::Joint { joint } => Some(joint_placeholder(joint.as_str())),
        _ => None,
    }
}

pub(super) fn joint_placeholder(joint: &str) -> String {
    format!("{MARK}joint:{joint}{MARK}")
}

pub(super) fn resolve(text: &str, paths: &BTreeMap<String, String>) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut dropped = 0;
    for line in text.split_inclusive('\n') {
        if !line.contains(MARK) {
            out.push_str(line);
            continue;
        }
        let mut resolved = String::with_capacity(line.len());
        let mut complete = true;
        let mut parts = line.split(MARK);
        if let Some(first) = parts.next() {
            resolved.push_str(first);
        }
        while let (Some(key), Some(rest)) = (parts.next(), parts.next()) {
            match paths.get(&format!("{MARK}{key}{MARK}")) {
                Some(path) => resolved.push_str(path),
                None => complete = false,
            }
            resolved.push_str(rest);
        }
        if complete {
            out.push_str(&resolved);
        } else {
            dropped += 1;
        }
    }
    (out, dropped)
}

pub(super) fn settings_holder(settings: &SolverSettings) -> Option<Holder> {
    let base = split(&settings.schema).0;
    (solver(base) == Some(settings.solver.as_str()))
        .then(|| holder(base))
        .flatten()
}

fn real_text(
    attribute: &Attribute,
    value: f64,
    dimension: cadmpeg_ir::design::units::Quantity,
    length: f64,
) -> Option<String> {
    let dim = attribute
        .unit
        .candidates()
        .into_iter()
        .find(|candidate| candidate.dimension() == dimension)?;
    let radians = if dim.degrees {
        std::f64::consts::PI / 180.0
    } else {
        1.0
    };
    let scene = value / dimension.factor(length, 1.0, radians, 1.0);
    if !scene.is_finite() {
        return None;
    }
    Some(if attribute.usd_type.starts_with("double") {
        real(scene)
    } else {
        float(scene)
    })
}

fn value_text(attribute: &Attribute, value: &SolverValue, length: f64) -> Option<String> {
    Some(match (attribute.value, value) {
        (Value::Bool, SolverValue::Bool { value }) => if *value { "1" } else { "0" }.to_owned(),
        (Value::Integer, SolverValue::Integer { value }) => value.to_string(),
        (Value::Real, SolverValue::Real { value, dimension }) => {
            real_text(attribute, value.get(), *dimension, length)?
        }
        (Value::Real, SolverValue::Unbounded { negative }) => {
            if *negative { "-inf" } else { "inf" }.to_owned()
        }
        (Value::Reals, SolverValue::Reals { values, dimension }) => {
            let texts = values
                .iter()
                .map(|value| real_text(attribute, value.get(), *dimension, length))
                .collect::<Option<Vec<_>>>()?;
            if attribute.usd_type.ends_with("[]") {
                format!("[{}]", texts.join(", "))
            } else {
                format!("({})", texts.join(", "))
            }
        }
        (Value::Token, SolverValue::Token { value }) => quoted(value),
        (Value::Tokens, SolverValue::Tokens { values }) => format!(
            "[{}]",
            values
                .iter()
                .map(|value| quoted(value))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        (Value::Targets, SolverValue::Targets { targets }) => format!(
            "[{}]",
            targets
                .iter()
                .map(|target| placeholder(&target.entity).map(|key| format!("<{key}>")))
                .collect::<Option<Vec<_>>>()?
                .join(", ")
        ),
        _ => return None,
    })
}

pub(super) fn lines(settings: &SolverSettings, length: f64) -> (String, Vec<String>, usize) {
    let (base, instance) = split(&settings.schema);
    let mut out = Vec::new();
    let mut unwritten = 0;
    for (name, value) in &settings.values {
        let found = attributes(base).find(|attribute| attribute.is_named(instance, name));
        let text = found.and_then(|attribute| {
            let text = value_text(attribute, value, length)?;
            Some(if attribute.value == Value::Targets {
                format!("rel {name} = {text}")
            } else {
                format!(
                    "{}{} {name} = {text}",
                    if attribute.uniform { "uniform " } else { "" },
                    attribute.usd_type
                )
            })
        });
        match text {
            Some(text) => out.push(text),
            None => unwritten += 1,
        }
    }
    (api_schemas(&[&settings.schema]), out, unwritten)
}

#[cfg(test)]
mod tests;
