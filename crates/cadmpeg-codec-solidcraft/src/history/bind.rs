// SPDX-License-Identifier: Apache-2.0
//! Bind a dimension to the parameter that its expression names. A dimension
//! holds one parameter, so a compound expression over the parameters is a
//! parameter that the feature owns. A count parameter is an integer only when
//! a count dimension binds it and no real dimension does.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Selection};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use serde_json::Value;

use super::expr::{expression_text, Formula, Kind, Scope};
use super::make;
use super::{pattern_keys, RUN_FIELDS};

const BIND_TOLERANCE: f64 = 1.0e-9;

/// The parameter that an expression states, with the sign and the value of the
/// expression.
struct Link {
    source: Source,
    negated: bool,
    value: f64,
}

enum Source {
    Named { name: String, kind: Kind },
    Compound(Formula),
}

impl Link {
    fn dimension<T>(self, scope: &Scope) -> Dimension<T> {
        let id = match self.source {
            Source::Named { name, .. } => make::parameter_id(&name),
            Source::Compound(formula) => scope.mint(formula),
        };
        if self.negated {
            Dimension::Negated(id)
        } else {
            Dimension::Parameter(id)
        }
    }
}

/// The parameter that `value` names, with or without signs and parentheses.
fn bare(scope: &Scope, value: &Value) -> Option<Link> {
    let mut name = expression_text(value.as_str()?).trim();
    let mut negated = false;
    loop {
        if let Some(rest) = name.strip_prefix('-') {
            negated = !negated;
            name = rest.trim_start();
        } else if let Some(rest) = name.strip_prefix('+') {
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
    Some(Link {
        negated,
        source: Source::Named {
            name: name.to_owned(),
            kind,
        },
        value: if negated { -value } else { value },
    })
}

/// The parameter that states `expr`, a value of `kind`: the one that it names,
/// or one that holds the compound expression. `None` where it reads no
/// parameter.
fn link(scope: &Scope, expr: &Value, kind: Kind) -> Option<Link> {
    if let Some(bare) = bare(scope, expr) {
        return matches!(bare.source, Source::Named { kind: found, .. } if found == kind)
            .then_some(bare);
    }
    let text = expr.as_str()?;
    if scope.references(text).is_empty() {
        return None;
    }
    let formula = scope.formula(text, kind)?;
    Some(Link {
        negated: false,
        value: formula.value,
        source: Source::Compound(formula),
    })
}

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

/// The link of a dimension that holds `stored`, which is the value of `expr` or
/// its opposite.
pub(super) fn magnitude_link<T>(
    scope: &Scope,
    expr: &Value,
    kind: Kind,
    stored: f64,
) -> Option<Dimension<T>> {
    let mut link = link(scope, expr, kind)?;
    let holds = |value: f64| (value - stored).abs() <= BIND_TOLERANCE;
    if !holds(link.value) {
        if !holds(-link.value) {
            return None;
        }
        link.negated = !link.negated;
    }
    Some(link.dimension(scope))
}

pub(super) fn positive_length(scope: &Scope, expr: &Value) -> Option<Dimension<PositiveLength>> {
    let literal = make::positive(scope.eval_json(expr, Kind::Length)?)?;
    Some(signed_link(scope, expr, Kind::Length).unwrap_or(literal))
}

pub(super) fn signed_length(scope: &Scope, expr: &Value) -> Option<Dimension<Length>> {
    let literal = make::length(scope.eval_json(expr, Kind::Length)?)?;
    Some(signed_link(scope, expr, Kind::Length).unwrap_or(literal))
}

pub(super) fn signed_angle(scope: &Scope, expr: &Value) -> Option<Dimension<Angle>> {
    let literal = make::angle(scope.eval_json(expr, Kind::Angle)?)?;
    Some(signed_link(scope, expr, Kind::Angle).unwrap_or(literal))
}

pub(super) fn signed_link<T>(scope: &Scope, expr: &Value, kind: Kind) -> Option<Dimension<T>> {
    Some(link(scope, expr, kind)?.dimension(scope))
}

pub(super) fn count_dimension(
    scope: &Scope,
    value: &Value,
    integers: &BTreeSet<String>,
) -> Option<Dimension<u32>> {
    let raw = scope.eval_json(value, Kind::Unitless)?;
    let number = raw.round();
    if !raw.is_finite() || !(1.0..=f64::from(u32::MAX)).contains(&number) {
        return None;
    }
    if (raw - number).abs() > BIND_TOLERANCE {
        scope.note_rounded_count();
    }
    let count = format!("{number:.0}").parse::<u32>().ok()?;
    let link = link(scope, value, Kind::Unitless)
        .filter(|link| !link.negated && (link.value - number).abs() <= BIND_TOLERANCE);
    Some(match link {
        Some(link) if matches!(&link.source, Source::Named { name, .. } if !integers.contains(name)) => {
            Dimension::Literal(count)
        }
        Some(mut link) => {
            if let Source::Compound(formula) = &mut link.source {
                formula.count = true;
            }
            link.dimension(scope)
        }
        None => Dimension::Literal(count),
    })
}

pub(super) fn integer_names(scope: &Scope, features: &[Value]) -> BTreeSet<String> {
    let mut counts = BTreeSet::new();
    let mut reals = BTreeSet::new();
    for feature in features {
        match feature.get("type").and_then(Value::as_str) {
            Some("pattern") => {
                if let Some(pattern) = feature.get("pattern") {
                    for key in RUN_FIELDS
                        .iter()
                        .map(|run| run.count)
                        .chain([pattern_keys::COUNT])
                    {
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
            Some("cell_grid") => {
                if let Some(name) = count_name(scope, feature.get("sides")) {
                    counts.insert(name);
                }
                for key in ["stagger", "snap_inset", "seed", "irregularity"] {
                    if let Some(name) = unitless_name(scope, feature.get(key)) {
                        reals.insert(name);
                    }
                }
            }
            Some("tab_slot") => {
                if let Some(name) = count_name(scope, feature.get("count")) {
                    counts.insert(name);
                }
                if let Some(name) = unitless_name(scope, feature.get("seed")) {
                    reals.insert(name);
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
    let value = value?;
    let name = unitless_name(scope, Some(value))?;
    whole_count(bare(scope, value)?.value).map(|_| name)
}

fn unitless_name(scope: &Scope, value: Option<&Value>) -> Option<String> {
    match bare(scope, value?)? {
        Link {
            negated: false,
            source:
                Source::Named {
                    name,
                    kind: Kind::Unitless,
                },
            ..
        } => Some(name),
        _ => None,
    }
}

/// The feature that makes each named body, as far as the timeline was read.
///
/// A suppressed feature is not executed. An explicit `body_names` entry is
/// used as stored and does not consume the next `BodyN`, except that a
/// counted `BodyN` raises the counter to `N`. An import with no stored names
/// has an unknown body count, and so has a feature that copies or splits
/// bodies and a maker without an id, so later features are not given implicit
/// `BodyN` names.
#[derive(Debug, Default)]
pub(super) struct BodyNames {
    counter: crate::body_counter::BodyCounter<u64>,
    /// The names of split bodies. Each stands for one piece after the split.
    split: BTreeSet<String>,
    /// The count of the selections that are only native text.
    unread: Cell<usize>,
}

impl BodyNames {
    /// Reserves body names from implicit `BodyN` allocation without
    /// registering a maker or blocking explicit `body_names`.
    pub(super) fn reserve_names(&mut self, names: impl IntoIterator<Item = String>) {
        self.counter.reserve_names(names);
    }

    /// The selection of the bodies `names` lists, each as the result of the
    /// feature that makes it. It keeps the names as native text where one does
    /// not say one feature with one body.
    pub(super) fn selection<O: MemberOrder>(&self, names: &[Value]) -> Option<Selection<O>> {
        let targets = names.iter().map(|name| {
            let id = self.maker(name.as_str()?)?;
            Some(PickTarget::FeatureResult(make::feature_id(&id.to_string())))
        });
        let named = targets.collect::<Option<_>>().and_then(make::named);
        named.or_else(|| {
            if let Some(next) = self.unread.get().checked_add(1) {
                self.unread.set(next);
            }
            make::unread(Value::from(names).to_string())
        })
    }

    /// Records one unread body selection.
    pub(super) fn note_unread(&self) {
        if let Some(next) = self.unread.get().checked_add(1) {
            self.unread.set(next);
        }
    }

    /// The count of the unread selections since the last call.
    pub(super) fn take_unread(&self) -> usize {
        self.unread.take()
    }

    /// The feature whose whole result is the body `name`.
    pub(super) fn maker(&self, name: &str) -> Option<u64> {
        let id = *self.counter.sole_maker(name)?;
        (!self.split.contains(name)).then_some(id)
    }

    /// Takes the feature `record` with the id `id`, the next one of the
    /// timeline.
    pub(super) fn read(&mut self, id: Option<u64>, record: &Value) {
        const MAKERS: &[&str] = &[
            "extrude", "revolve", "box", "cylinder", "cone", "sphere", "torus", "sweep", "loft",
            "coil", "import",
        ];
        let suppressed = record.get("suppressed").and_then(Value::as_bool) == Some(true);
        if suppressed {
            return;
        }
        let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
        if !MAKERS.contains(&kind) {
            match kind {
                "split_body" => {
                    self.counter.step_untracked(true);
                    let body = record.get("body").and_then(Value::as_str);
                    self.split.extend(body.map(str::to_owned));
                }
                "move" => {
                    let copy = record.get("copy").and_then(Value::as_bool) == Some(true);
                    self.counter.step_untracked(copy);
                    if copy {
                        self.counter.step_explicit(id, explicit_body_names(record));
                    }
                }
                "pattern" | "mirror" => {
                    let list = |key: &str| {
                        record
                            .get(key)
                            .and_then(Value::as_array)
                            .map_or(&[][..], Vec::as_slice)
                    };
                    let seeds: Vec<u64> =
                        list("features").iter().filter_map(Value::as_u64).collect();
                    self.counter
                        .step_pattern(!list("bodies").is_empty(), &seeds);
                    self.counter.step_explicit(id, explicit_body_names(record));
                }
                _ => {}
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
        let names = explicit_body_names(record);
        self.counter.step_maker(id, names, import);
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
            names.read(record["id"].as_u64(), record);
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
        let names = body_names(named.as_array().unwrap());
        let creators = names.counter.makers();
        assert_eq!(creators.get("Plate").copied(), Some(1));
        assert_eq!(
            cut_target(&named, 2).as_deref(),
            Some("solidcraft:design:feature#2")
        );

        let pinned = json!([
            {"id": 1, "type": "box", "body_names": ["Body5"]},
            {"id": 2, "type": "box"}
        ]);
        let names = body_names(pinned.as_array().unwrap());
        let creators = names.counter.makers();
        assert_eq!(creators.get("Body5").copied(), Some(1));
        assert_eq!(creators.get("Body6").copied(), Some(2));

        let imported = json!([
            {"id": 1, "type": "import", "name": "Import1"},
            {"id": 2, "type": "box", "name": "Box2", "operation": "new_body"},
            {"id": 3, "type": "extrude", "name": "Cut1", "operation": "cut", "targets": ["Body1"]}
        ]);
        assert!(body_names(imported.as_array().unwrap())
            .counter
            .makers()
            .is_empty());
        assert!(cut_target(&imported, 2).is_none());

        let named_import = json!([
            {"id": 1, "type": "import", "body_names": ["Plate", "Body3"]},
            {"id": 2, "type": "box", "operation": "new_body"}
        ]);
        let names = body_names(named_import.as_array().unwrap());
        let creators = names.counter.makers();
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
    fn explicit_body_names_on_copies_resolve_without_resuming_counter() {
        let after = |record: Value| {
            let features = json!([
                {"id": 1, "type": "box", "operation": "new_body"},
                record,
                {"id": 4, "type": "box", "operation": "new_body"}
            ]);
            body_names(features.as_array().unwrap())
        };
        for (record, expected_name) in [
            (
                json!({"id": 3, "type": "pattern", "bodies": ["Body1"], "body_names": ["Copy1"]}),
                "Copy1",
            ),
            (
                json!({"id": 3, "type": "mirror", "bodies": ["Body1"], "body_names": ["Mirrored"]}),
                "Mirrored",
            ),
            (
                json!({"id": 3, "type": "move", "bodies": ["Body1"], "copy": true, "body_names": ["Moved"]}),
                "Moved",
            ),
        ] {
            let names = after(record.clone());
            assert_eq!(names.maker(expected_name), Some(3), "{record}");
            assert_eq!(names.maker("Body2"), None, "{record}");
        }
        // Multiple explicit copy names on one feature are not a sole maker.
        let multi = after(json!({
            "id": 3,
            "type": "pattern",
            "bodies": ["Body1"],
            "body_names": ["CopyA", "CopyB"]
        }));
        assert_eq!(multi.maker("CopyA"), None);
        assert_eq!(multi.maker("CopyB"), None);
        // Move without copy ignores body_names.
        let non_copy = after(json!({
            "id": 3,
            "type": "move",
            "bodies": ["Body1"],
            "body_names": ["Ignored"]
        }));
        assert_eq!(non_copy.maker("Ignored"), None);
        assert_eq!(non_copy.maker("Body2"), Some(4));
    }

    #[test]
    fn a_maker_without_an_id_ends_the_counted_names() {
        let features = json!([
            {"id": 1, "type": "box"},
            {"type": "box"},
            {"id": 3, "type": "box"},
            {"id": 4, "type": "box", "body_names": ["Plate"]}
        ]);
        let names = body_names(features.as_array().unwrap());
        assert_eq!(names.maker("Body1"), Some(1));
        assert_eq!(names.maker("Body2"), None);
        assert_eq!(names.maker("Plate"), Some(4));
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
    fn a_negative_length_parameter_is_the_negated_link_of_its_magnitude() {
        let params = json!([{"name": "depth", "expr": "-4 mm", "unit": "mm"}]);
        let scope = scope(&params);
        let depth = json!("depth");
        assert!(matches!(
            magnitude_link::<Length>(&scope, &depth, Kind::Length, 4.0).unwrap(),
            Dimension::Negated(_)
        ));
        assert!(magnitude_link::<Length>(&scope, &depth, Kind::Length, 5.0).is_none());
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
        assert!(scope.take_formulas().is_empty());
        for (text, value) in [("-(depth) - (depth)", -8.0), ("2 depth", 8.0)] {
            assert!(matches!(link(text), Dimension::Parameter(_)), "{text}");
            let formulas: Vec<_> = scope.take_formulas().into_values().collect();
            assert_eq!(formulas.len(), 1, "{text}");
            assert_eq!(
                (formulas[0].text.as_str(), formulas[0].value),
                (text, value)
            );
        }
        assert!(matches!(link("2 * 4 mm"), Dimension::Literal(_)));
    }
}
