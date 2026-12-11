// SPDX-License-Identifier: Apache-2.0
//! Bind a dimension to a parameter when the whole expression is that parameter.
//!
//! A compound expression stays a literal: a dimension holds one parameter, not
//! an expression tree. A count parameter is an integer only when a count
//! dimension binds it and no real dimension does.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::make;

/// How close a stored number must lie to a parameter before the link replaces it.
const BIND_TOLERANCE: f64 = 1.0e-9;

/// A trimmed expression that is one parameter, or the negation of one.
struct Bare {
    negated: bool,
    name: String,
    id: ParameterId,
    value: f64,
    kind: Kind,
}

/// The parameter an expression names as its whole text.
fn bare(scope: &Scope, value: &Value) -> Option<Bare> {
    let text = value.as_str()?.trim();
    let (negated, name) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, text),
    };
    let mut chars = name.chars();
    let named = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !named || !scope.knows(name) {
        return None;
    }
    let (value, kind) = scope.parameter_value(name)?;
    Some(Bare {
        negated,
        name: name.to_owned(),
        id: make::parameter_id(name),
        value,
        kind,
    })
}

/// A positive whole number that can be a count, or `None`.
pub(super) fn whole_count(value: f64) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    let rounded = value.round();
    if (value - rounded).abs() > BIND_TOLERANCE || !(1.0..=f64::from(u32::MAX)).contains(&rounded) {
        return None;
    }
    format!("{rounded:.0}").parse().ok()
}

/// The length link of an expression whose value is `stored`.
///
/// The link is the parameter itself. A leading minus, a negative value, or a
/// stored amount that is not the parameter (a doubled symmetric total, an
/// absolute value of a negative parameter) stays a literal, so a later
/// direction flag is not combined with a second sign.
pub(super) fn length_link(scope: &Scope, expr: &Value, stored: f64) -> Option<Dimension<Length>> {
    let bare = bare(scope, expr)?;
    if bare.negated || bare.kind != Kind::Length || (bare.value - stored).abs() > BIND_TOLERANCE {
        return None;
    }
    Some(Dimension::Parameter(bare.id))
}

/// The length link of a signed expression: the parameter, or its negation.
pub(super) fn signed_length(scope: &Scope, expr: &Value) -> Option<Dimension<Length>> {
    let bare = bare(scope, expr)?;
    if bare.kind != Kind::Length {
        return None;
    }
    let evaluated = scope.eval_json(expr, Kind::Length)?;
    let target = if bare.negated {
        -bare.value
    } else {
        bare.value
    };
    if (target - evaluated).abs() > BIND_TOLERANCE {
        return None;
    }
    Some(if bare.negated {
        Dimension::Negated(bare.id)
    } else {
        Dimension::Parameter(bare.id)
    })
}

/// An angle link of a non-negative angle parameter.
pub(super) fn angle_link(scope: &Scope, expr: &Value) -> Option<Dimension<Angle>> {
    let bare = bare(scope, expr)?;
    if bare.negated || bare.kind != Kind::Angle || bare.value < 0.0 {
        return None;
    }
    Some(Dimension::Parameter(bare.id))
}

/// The count dimension of an expression. A bare integer count parameter is a
/// link; every other expression is its evaluated count.
pub(super) fn count_dimension(
    scope: &Scope,
    value: &Value,
    integers: &BTreeSet<String>,
) -> Option<Dimension<u32>> {
    let number = scope.eval_json(value, Kind::Unitless)?.round();
    if !(1.0..=f64::from(u32::MAX)).contains(&number) {
        return None;
    }
    let count = format!("{number:.0}").parse::<u32>().ok()?;
    if let Some(bare) = bare(scope, value) {
        if !bare.negated
            && integers.contains(&bare.name)
            && (bare.value - f64::from(count)).abs() <= BIND_TOLERANCE
        {
            return Some(Dimension::Parameter(bare.id));
        }
    }
    Some(Dimension::Literal(count))
}

/// Unitless parameters that a count field binds and a real factor does not.
pub(super) fn integer_names(scope: &Scope, features: &[Value]) -> BTreeSet<String> {
    let mut counts = BTreeSet::new();
    let mut reals = BTreeSet::new();
    for feature in features {
        match feature.get("type").and_then(Value::as_str) {
            Some("pattern") => {
                if let Some(pattern) = feature.get("pattern") {
                    for key in ["count", "count1", "count2"] {
                        if let Some(name) = count_name(scope, pattern.get(key)) {
                            counts.insert(name);
                        }
                    }
                }
            }
            Some("scale") => {
                if let Some(name) = unitless_name(scope, feature.get("factor")) {
                    reals.insert(name);
                }
                if let Some(factors) = feature.get("factors").and_then(Value::as_array) {
                    for factor in factors {
                        if let Some(name) = unitless_name(scope, Some(factor)) {
                            reals.insert(name);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    counts.retain(|name| !reals.contains(name));
    counts
}

fn count_name(scope: &Scope, value: Option<&Value>) -> Option<String> {
    let bare = bare(scope, value?)?;
    if bare.negated || bare.kind != Kind::Unitless || whole_count(bare.value).is_none() {
        return None;
    }
    Some(bare.name)
}

fn unitless_name(scope: &Scope, value: Option<&Value>) -> Option<String> {
    let bare = bare(scope, value?)?;
    (bare.kind == Kind::Unitless && !bare.negated).then_some(bare.name)
}

/// The feature that creates each body name, in the order a new body is made.
pub(super) fn body_creators(features: &[Value]) -> BTreeMap<String, u64> {
    const MAKERS: &[&str] = &[
        "extrude", "revolve", "box", "cylinder", "cone", "sphere", "torus", "sweep", "loft", "coil",
    ];
    let mut creators = BTreeMap::new();
    let mut next = 1_u64;
    for record in features {
        let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
        if !MAKERS.contains(&kind) {
            continue;
        }
        if record
            .get("operation")
            .and_then(Value::as_str)
            .unwrap_or("new_body")
            != "new_body"
        {
            continue;
        }
        let Some(id) = record.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let explicit = record
            .get("body_names")
            .and_then(Value::as_array)
            .and_then(|names| {
                names
                    .iter()
                    .find_map(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            });
        let name = explicit.unwrap_or_else(|| format!("Body{next}"));
        next += 1;
        creators.entry(name).or_insert(id);
    }
    creators
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::json;

    fn scope(params: &Value) -> Scope {
        Scope::of(params.as_array().unwrap())
    }

    #[test]
    fn only_count_parameters_become_integers() {
        let params = json!([
            {"name": "pat_count", "expr": "4", "unit": ""},
            {"name": "unused", "expr": "7", "unit": ""},
            {"name": "shared", "expr": "3", "unit": ""},
            {"name": "plate_h", "expr": "10 mm", "unit": "mm"}
        ]);
        let scope = scope(&params);
        let features = json!([
            {"type": "pattern", "pattern": {"count1": "pat_count", "count2": "plate_h"}},
            {"type": "scale", "factor": "shared"}
        ]);
        let names = integer_names(&scope, features.as_array().unwrap());
        assert!(names.contains("pat_count"));
        assert!(!names.contains("unused"));
        assert!(!names.contains("shared"));
        assert!(!names.contains("plate_h"));
        let count = count_dimension(&scope, &json!("pat_count"), &names).unwrap();
        assert!(matches!(count, Dimension::Parameter(_)));
        let shared = count_dimension(&scope, &json!("shared"), &names).unwrap();
        assert!(matches!(shared, Dimension::Literal(3)));
    }

    #[test]
    fn a_negative_length_parameter_stays_literal() {
        let params = json!([{"name": "depth", "expr": "-4 mm", "unit": "mm"}]);
        let scope = scope(&params);
        assert!(length_link(&scope, &json!("depth"), 4.0).is_none());
        assert!(matches!(
            signed_length(&scope, &json!("-depth")).unwrap(),
            Dimension::Negated(_)
        ));
    }
}
