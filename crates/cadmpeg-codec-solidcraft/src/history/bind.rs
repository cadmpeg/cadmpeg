// SPDX-License-Identifier: Apache-2.0
//! Bind a dimension to a parameter when the whole expression is that parameter.
//!
//! A compound expression stays a literal: a dimension holds one parameter, not
//! an expression tree. A count parameter is an integer only when a count
//! dimension binds it and no real dimension does.

use cadmpeg_core::text::is_decimal_digits;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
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

/// The parameter an expression names as its whole text. A sign may stand
/// before the name or before parentheses round it.
fn bare(scope: &Scope, value: &Value) -> Option<Bare> {
    let mut name = value.as_str()?.trim();
    let mut negated = false;
    loop {
        if let Some(rest) = name.strip_prefix('-') {
            negated = !negated;
            name = rest.trim_start();
        } else if let Some(inner) = name
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            name = inner.trim();
        } else {
            break;
        }
    }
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
pub(super) fn length_link<T>(scope: &Scope, expr: &Value, stored: f64) -> Option<Dimension<T>> {
    let bare = bare(scope, expr)?;
    if bare.negated || bare.kind != Kind::Length || (bare.value - stored).abs() > BIND_TOLERANCE {
        return None;
    }
    Some(Dimension::Parameter(bare.id))
}

/// The positive length of an expression: its length link, or its value.
pub(super) fn positive_length(scope: &Scope, expr: &Value) -> Option<Dimension<PositiveLength>> {
    let stored = scope.eval_json(expr, Kind::Length)?;
    let literal = make::positive(stored)?;
    Some(length_link(scope, expr, stored).unwrap_or(literal))
}

/// The signed length of an expression: its signed link, or its value.
pub(super) fn signed_length(scope: &Scope, expr: &Value) -> Option<Dimension<Length>> {
    let literal = make::length(scope.eval_json(expr, Kind::Length)?)?;
    Some(signed_link(scope, expr, Kind::Length).unwrap_or(literal))
}

/// The signed angle of an expression: its signed link, or its value.
pub(super) fn signed_angle(scope: &Scope, expr: &Value) -> Option<Dimension<Angle>> {
    let literal = make::angle(scope.eval_json(expr, Kind::Angle)?)?;
    Some(signed_link(scope, expr, Kind::Angle).unwrap_or(literal))
}

/// The link of a signed expression of `kind`: the parameter, or its negation.
pub(super) fn signed_link<T>(scope: &Scope, expr: &Value, kind: Kind) -> Option<Dimension<T>> {
    let bare = bare(scope, expr)?;
    if bare.kind != kind {
        return None;
    }
    let evaluated = scope.eval_json(expr, kind)?;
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
pub(super) fn angle_link<T>(scope: &Scope, expr: &Value) -> Option<Dimension<T>> {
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
            Some("coil") => {
                if let Some(name) = unitless_name(scope, feature.get("turns")) {
                    reals.insert(name);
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

/// The feature that makes each named body, as far as the timeline was read.
///
/// A suppressed feature is not executed. An explicit `body_names` entry is
/// used as stored and does not consume the next `BodyN`, except that a
/// counted `BodyN` raises the counter to `N`. An import with no stored names
/// has an unknown body count, and so has a feature that copies or splits
/// bodies, so later features are not given implicit `BodyN` names.
#[derive(Debug, Default)]
pub(super) struct BodyNames {
    makers: BTreeMap<String, u64>,
    /// The names of split bodies. Each stands for one piece after the split.
    split: BTreeSet<String>,
    /// The number of the last `BodyN`.
    last: u64,
    /// Whether the number of the next body is unknown.
    uncounted: bool,
}

impl BodyNames {
    /// The feature whose whole result is the body `name`.
    pub(super) fn maker(&self, name: &str) -> Option<u64> {
        let id = *self.makers.get(name)?;
        let alone = self.makers.values().filter(|maker| **maker == id).count() == 1;
        (alone && !self.split.contains(name)).then_some(id)
    }

    /// Takes the feature `record`, the next one of the timeline.
    pub(super) fn read(&mut self, record: &Value) {
        const MAKERS: &[&str] = &[
            "extrude", "revolve", "box", "cylinder", "cone", "sphere", "torus", "sweep", "loft",
            "coil", "import",
        ];
        if record.get("suppressed").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
        if !MAKERS.contains(&kind) {
            self.uncounted |= adds_bodies(kind, record, &self.makers);
            if kind == "split_body" {
                let body = record.get("body").and_then(Value::as_str);
                self.split.extend(body.map(str::to_owned));
            }
            return;
        }
        let import = kind == "import";
        if !import
            && record
                .get("operation")
                .and_then(Value::as_str)
                .unwrap_or("new_body")
                != "new_body"
        {
            return;
        }
        let Some(id) = record.get("id").and_then(Value::as_u64) else {
            return;
        };
        let names = explicit_body_names(record);
        if import {
            self.uncounted |= names.is_empty();
            for name in names {
                self.register(name, id);
            }
            return;
        }
        let named = names.into_iter().next();
        if !named.is_some_and(|name| self.register(name, id)) && !self.uncounted {
            let name = self.next_implicit();
            self.makers.insert(name, id);
        }
    }

    /// Gives the stored `name` to the feature `id`, unless another body has it.
    fn register(&mut self, name: String, id: u64) -> bool {
        if self.makers.contains_key(&name) {
            return false;
        }
        if let Some(number) = counted_body_number(&name) {
            self.last = self.last.max(number);
        }
        self.makers.insert(name, id);
        true
    }

    fn next_implicit(&mut self) -> String {
        loop {
            self.last += 1;
            let name = format!("Body{}", self.last);
            if !self.makers.contains_key(&name) {
                return name;
            }
        }
    }
}

/// Whether a feature that is no maker can add bodies: a split, a copy, or a
/// repetition of bodies or of a feature that makes one.
fn adds_bodies(kind: &str, record: &Value, makers: &BTreeMap<String, u64>) -> bool {
    let list = |key: &str| {
        let items = record.get(key).and_then(Value::as_array);
        items.map_or(&[][..], Vec::as_slice)
    };
    match kind {
        "split_body" => true,
        "move" => record.get("copy").and_then(Value::as_bool) == Some(true),
        "pattern" | "mirror" => {
            !list("bodies").is_empty()
                || list("features")
                    .iter()
                    .filter_map(Value::as_u64)
                    .any(|seed| makers.values().any(|maker| *maker == seed))
        }
        _ => false,
    }
}

fn explicit_body_names(record: &Value) -> Vec<String> {
    record
        .get("body_names")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn counted_body_number(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("Body")?;
    if !is_decimal_digits(rest) {
        return None;
    }
    rest.parse().ok()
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

    /// The body names after `features`.
    fn body_names(features: &[Value]) -> BodyNames {
        let mut names = BodyNames::default();
        for record in features {
            names.read(record);
        }
        names
    }

    fn cut_target(features: &Value, index: usize) -> Option<String> {
        use cadmpeg_ir::design::options::{Boolean, Targets};
        use cadmpeg_ir::design::selection::{PickTarget, Picks};
        let names = body_names(&features.as_array().unwrap()[..index]);
        let output = super::super::make::output(&features[index], &names);
        let Boolean::Apply {
            targets: Some(Targets::Selected(selection)),
            ..
        } = output.boolean?
        else {
            return None;
        };
        let Picks::Named(picks) = &selection.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        let PickTarget::FeatureResult(id) = &pick.target else {
            return None;
        };
        Some(id.as_str().to_owned())
    }

    #[test]
    fn body_names_follow_the_counter_solidcraft_hands_out() {
        let suppressed = json!([
            {"id": 1, "type": "box", "name": "Box1", "suppressed": true, "operation": "new_body"},
            {"id": 2, "type": "box", "name": "Box2", "operation": "new_body"},
            {"id": 3, "type": "extrude", "name": "Cut1", "operation": "cut", "targets": ["Body1"]}
        ]);
        assert_eq!(
            cut_target(&suppressed, 2).as_deref(),
            Some("solidcraft:design:feature#2")
        );

        let named = json!([
            {"id": 1, "type": "box", "name": "Box1", "operation": "new_body", "body_names": ["Plate"]},
            {"id": 2, "type": "box", "name": "Box2", "operation": "new_body"},
            {"id": 3, "type": "extrude", "name": "Cut1", "operation": "cut", "targets": ["Body1"]}
        ]);
        let creators = body_names(named.as_array().unwrap()).makers;
        assert_eq!(creators.get("Plate").copied(), Some(1));
        assert_eq!(
            cut_target(&named, 2).as_deref(),
            Some("solidcraft:design:feature#2")
        );

        let pinned = json!([
            {"id": 1, "type": "box", "body_names": ["Body5"]},
            {"id": 2, "type": "box"}
        ]);
        let creators = body_names(pinned.as_array().unwrap()).makers;
        assert_eq!(creators.get("Body5").copied(), Some(1));
        assert_eq!(creators.get("Body6").copied(), Some(2));

        let imported = json!([
            {"id": 1, "type": "import", "name": "Import1"},
            {"id": 2, "type": "box", "name": "Box2", "operation": "new_body"},
            {"id": 3, "type": "extrude", "name": "Cut1", "operation": "cut", "targets": ["Body1"]}
        ]);
        assert!(body_names(imported.as_array().unwrap()).makers.is_empty());
        assert!(cut_target(&imported, 2).is_none());

        let named_import = json!([
            {"id": 1, "type": "import", "body_names": ["Plate", "Body3"]},
            {"id": 2, "type": "box", "operation": "new_body"}
        ]);
        let creators = body_names(named_import.as_array().unwrap()).makers;
        assert_eq!(creators.get("Plate").copied(), Some(1));
        assert_eq!(creators.get("Body3").copied(), Some(1));
        assert_eq!(creators.get("Body4").copied(), Some(2));
        let mut cut = named_import;
        cut.as_array_mut()
            .unwrap()
            .push(json!({"id": 3, "type": "extrude", "operation": "cut", "targets": ["Plate"]}));
        assert!(
            cut_target(&cut, 2).is_none(),
            "the import makes two bodies and the name is of one"
        );
    }

    #[test]
    fn a_copy_or_a_split_of_a_body_takes_names_that_are_not_counted() {
        let after = |record: Value| {
            let features = json!([
                {"id": 1, "type": "box"},
                {"id": 2, "type": "extrude", "operation": "join"},
                record,
                {"id": 4, "type": "box"}
            ]);
            body_names(features.as_array().unwrap())
        };
        for record in [
            json!({"id": 3, "type": "mirror", "features": [1]}),
            json!({"id": 3, "type": "pattern", "bodies": ["Body1"]}),
            json!({"id": 3, "type": "move", "bodies": ["Body1"], "copy": true}),
        ] {
            let names = after(record.clone());
            assert_eq!(names.maker("Body1"), Some(1), "{record}");
            assert_eq!(names.maker("Body2"), None, "{record}");
        }
        for record in [
            json!({"id": 3, "type": "pattern", "features": [2]}),
            json!({"id": 3, "type": "move", "bodies": ["Body1"]}),
        ] {
            assert_eq!(after(record.clone()).maker("Body2"), Some(4), "{record}");
        }
    }

    #[test]
    fn a_body_name_has_the_maker_that_stands_before_it_until_a_split() {
        let cut = json!({"id": 9, "type": "extrude", "operation": "cut", "targets": ["Body1"]});
        let split = |suppressed: bool| json!({"id": 3, "type": "split_body", "body": "Body1", "suppressed": suppressed});
        let base = Some("solidcraft:design:feature#1");
        let target = |before: &[Value]| {
            let index = before.len();
            let after = [cut.clone(), split(false), json!({"id": 1, "type": "box"})];
            let features = before.iter().cloned().chain(after).collect();
            cut_target(&Value::Array(features), index)
        };
        let made = json!({"id": 1, "type": "box"});
        assert_eq!(target(&[]), None, "the maker stands after the cut");
        assert_eq!(target(std::slice::from_ref(&made)).as_deref(), base);
        assert_eq!(target(&[made.clone(), split(true)]).as_deref(), base);
        assert_eq!(target(&[made, split(false)]), None);
    }

    #[test]
    fn a_negative_length_parameter_stays_literal() {
        let params = json!([{"name": "depth", "expr": "-4 mm", "unit": "mm"}]);
        let scope = scope(&params);
        assert!(length_link::<Length>(&scope, &json!("depth"), 4.0).is_none());
        assert!(matches!(
            signed_length(&scope, &json!("-depth")).unwrap(),
            Dimension::Negated(_)
        ));
    }

    #[test]
    fn a_sign_outside_parentheses_belongs_to_the_link() {
        let params = json!([{"name": "depth", "expr": "4 mm", "unit": "mm"}]);
        let scope = scope(&params);
        let link = |text: &str| signed_length(&scope, &json!(text)).unwrap();
        for text in ["-depth", "-(depth)", "-( depth )"] {
            assert!(matches!(link(text), Dimension::Negated(_)), "{text}");
        }
        for text in ["depth", "(depth)", "-(-depth)"] {
            assert!(matches!(link(text), Dimension::Parameter(_)), "{text}");
        }
        for text in ["-(depth) - (depth)", "2 depth"] {
            assert!(matches!(link(text), Dimension::Literal(_)), "{text}");
        }
    }
}
