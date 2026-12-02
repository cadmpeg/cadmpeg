// SPDX-License-Identifier: Apache-2.0
//! The fields a design parameter leaves out of the model parameter of its
//! identity, found by comparing the two records.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::design::dimension::Dimension;
use crate::design::expr::{Expression, ExpressionToken, Node, UnaryOp};
use crate::design::ops::sketch::{RadialMeasure, SketchConstraint, SketchRelation, SketchSpace};
use crate::design::options::NativeOption;
use crate::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use crate::design::units::{Quantity, UnitSymbol, ValueKind};
use crate::document::CadIr;
use crate::features::parameters::{
    DesignParameter as ModelParameter, DimensionDisplay as ModelDisplay,
    ParameterValue as ModelValue,
};
use crate::features::tree::FeatureTreeNodeRole;
use crate::features::FeatureOperation as ModelOperation;
use crate::ids::{Identity, ProductDefinitionId};
use crate::scalar::FiniteReal;
use crate::schema::ArenaRecord;

use super::super::fields::{Field, ModelParameterField};
use super::{json_strings, Restater};

/// The property spellings of a model parameter's driven flag, each with the
/// value that marks the parameter driven and the one that marks it driving.
const DRIVEN_FLAGS: [(&str, &str, &str); 2] =
    [("is_driving", "0", "1"), ("driven", "true", "false")];

/// The model property that keeps the name a source stores for a parameter
/// whose model name the decoder generated.
const SOURCE_NAME: &str = "source_name";

/// The fields each model parameter of `ir` that `compared` accepts leaves
/// out of the design parameter of its identity.
pub(super) fn parameter_cuts<'ir>(
    ir: &'ir CadIr,
    written: &HashSet<&str>,
    compared: &dyn Fn(&str) -> bool,
) -> Vec<(&'ir str, BTreeSet<&'static str>)> {
    let design = ir
        .design
        .parameters
        .iter()
        .map(|parameter| (parameter.id.as_str(), parameter))
        .collect::<HashMap<_, _>>();
    let components = ir
        .design
        .features
        .iter()
        .filter(|feature| written.contains(feature.id.as_str()))
        .filter_map(|feature| Some((feature.id.as_str(), feature.component.as_ref()?)))
        .collect::<HashMap<_, _>>();
    let pairs = ir
        .model
        .parameters
        .iter()
        .filter(|model| compared(model.id.as_str()))
        .filter_map(|model| Some((model, *design.get(model.id.as_str())?)))
        .collect::<Vec<_>>();
    let mut places = design
        .values()
        .filter(|parameter| written.contains(parameter.id.as_str()))
        .filter_map(|parameter| {
            Some((
                parameter.id.as_str(),
                Place {
                    list: List::Owner(&parameter.scope, parameter.owner.as_ref()),
                    index: usize::try_from(parameter.position?).ok()?,
                },
            ))
        })
        .collect::<HashMap<_, _>>();
    places.extend(
        ir.design
            .spreadsheets
            .iter()
            .filter(|sheet| written.contains(sheet.id.as_str()))
            .flat_map(|sheet| {
                sheet.cells().iter().enumerate().map(move |(index, cell)| {
                    (
                        cell.parameter.as_str(),
                        Place {
                            list: List::Sheet(sheet.id.as_str()),
                            index,
                        },
                    )
                })
            }),
    );
    let misplaced = misplaced(&ir.model.parameters, &places);
    let tables = user_tables(ir);
    let measured = measured(ir, written);
    let evaluated = if pairs.iter().any(|(model, design)| {
        model.value.is_some()
            && design.value.is_none()
            && matches!(
                design.definition,
                ParameterDefinition::Expression(Expression::Neutral(_))
            )
    }) {
        ir.uncached_values(written)
    } else {
        BTreeMap::new()
    };
    pairs
        .into_iter()
        .map(|(model, design)| {
            let id = model.id.as_str();
            let component = match &design.owner {
                Some(ParameterOwner::Feature(feature)) => components.get(feature.as_str()).copied(),
                Some(ParameterOwner::Container(_) | ParameterOwner::Attribute(_)) | None => None,
            };
            let owner = model
                .owner
                .as_ref()
                .is_some_and(|owner| match &design.owner {
                    Some(ParameterOwner::Feature(feature)) => feature == owner,
                    Some(ParameterOwner::Container(container)) => {
                        if !written.contains(container.as_str()) {
                            return false;
                        }
                        ir.model
                            .restated
                            .get(owner.as_str())
                            .is_some_and(|restating| {
                                restating.restaters().any(|(by, _)| {
                                matches!(by, Restater::Record(id) if id == container.as_str())
                            })
                            })
                    }
                    Some(ParameterOwner::Attribute(_)) => false,
                    None => tables.contains(owner.as_str()),
                });
            let held = Held {
                component,
                misplaced: misplaced.contains(id),
                owner,
                evaluated: evaluated.get(&model.id),
                measured: model.display.as_ref().is_some_and(|display| {
                    measured
                        .get(id)
                        .is_some_and(|displays| displays.contains(&design_display(*display)))
                }),
            };
            (id, parameter_cut(model, design, &held))
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Place<'ir> {
    list: List<'ir>,
    index: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum List<'ir> {
    Sheet(&'ir str),
    Owner(&'ir ProductDefinitionId, Option<&'ir ParameterOwner>),
}

/// What the design holds of a model parameter besides its design parameter.
#[derive(Default)]
pub(super) struct Held<'ir> {
    /// The definition the design states for the feature that owns the
    /// design parameter.
    pub(super) component: Option<&'ir ProductDefinitionId>,
    /// The design does not hold the record's position.
    pub(super) misplaced: bool,
    /// The written design states the model owner.
    pub(super) owner: bool,
    /// The value the design parameter's definition evaluates to, where it
    /// states no value.
    pub(super) evaluated: Option<&'ir ParameterValue>,
    /// A radial dimension of the record's display binds the parameter.
    pub(super) measured: bool,
}

/// The model features that list the user parameters of a scope (an
/// equations node) and that no design record states: a design parameter
/// with no owner is a user parameter of its scope (§5.12).
fn user_tables(ir: &CadIr) -> HashSet<&str> {
    let stated = ir
        .design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect::<HashSet<_>>();
    ir.model
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.evaluation.definition().operation(),
                ModelOperation::TreeNode {
                    role: FeatureTreeNodeRole::Equations,
                    ..
                }
            )
        })
        .map(|feature| feature.id.as_str())
        .filter(|id| !stated.contains(id) && ir.model.restated.get(id).is_none())
        .collect()
}

/// Each parameter that a diameter or radius dimension of a sketch binds,
/// with the display the dimension measures (D7).
fn measured<'ir>(
    ir: &'ir CadIr,
    written: &HashSet<&str>,
) -> HashMap<&'ir str, Vec<DimensionDisplay>> {
    fn bound<'ir, S: SketchSpace>(
        constraint: &'ir SketchConstraint<S>,
        written: &HashSet<&str>,
    ) -> Option<(&'ir str, DimensionDisplay)>
    where
        SketchConstraint<S>: ArenaRecord,
    {
        if !written.contains(constraint.record_identity()) {
            return None;
        }
        let SketchRelation::Radial {
            measure,
            value: Dimension::Parameter(parameter) | Dimension::Negated(parameter),
            ..
        } = &constraint.relation
        else {
            return None;
        };
        let display = match measure {
            RadialMeasure::Diameter => DimensionDisplay::Diameter,
            RadialMeasure::Radius => DimensionDisplay::Radius,
            RadialMeasure::MajorRadius | RadialMeasure::MinorRadius => return None,
        };
        Some((parameter.as_str(), display))
    }
    let planar = ir
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| bound(constraint, written));
    let spatial = ir
        .design
        .spatial_sketch_constraints
        .iter()
        .filter_map(|constraint| bound(constraint, written));
    let mut measured = HashMap::<_, Vec<_>>::new();
    for (parameter, display) in planar.chain(spatial) {
        measured.entry(parameter).or_default().push(display);
    }
    measured
}

fn design_display(display: ModelDisplay) -> DimensionDisplay {
    match display {
        ModelDisplay::Diameter => DimensionDisplay::Diameter,
        ModelDisplay::Radius => DimensionDisplay::Radius,
    }
}

/// The parameters of `models` whose position by `ordinal` among the
/// parameters of their definition and owner the design does not hold.
/// `places` holds the place of each design parameter the design orders. A
/// group of one parameter holds its position; a larger group holds it where
/// every member has a distinct place in the same list and its order by
/// `ordinal` is its order in that list.
fn misplaced<'ir>(
    models: &'ir [ModelParameter],
    places: &HashMap<&str, Place<'_>>,
) -> HashSet<&'ir str> {
    let mut groups = BTreeMap::<_, Vec<&ModelParameter>>::new();
    for model in models {
        let key = (
            model
                .product_definition
                .as_ref()
                .map(crate::ids::ProductDefinitionId::as_str),
            model.owner.as_ref().map(crate::features::FeatureId::as_str),
        );
        groups.entry(key).or_default().push(model);
    }
    let mut misplaced = HashSet::new();
    for members in groups.into_values().filter(|members| members.len() > 1) {
        let Some(placed) = members
            .iter()
            .map(|model| Some((*model, *places.get(model.id.as_str())?)))
            .collect::<Option<Vec<_>>>()
            .filter(|placed| {
                placed
                    .iter()
                    .all(|(_, place)| place.list == placed[0].1.list)
            })
        else {
            misplaced.extend(members.iter().map(|model| model.id.as_str()));
            continue;
        };
        let mut in_design = placed
            .iter()
            .map(|(model, place)| (place.index, model.id.as_str()))
            .collect::<Vec<_>>();
        in_design.sort_unstable();
        if in_design.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            misplaced.extend(members.iter().map(|model| model.id.as_str()));
            continue;
        }
        let mut by_ordinal = placed
            .iter()
            .map(|(model, place)| (model.ordinal, place.index, model.id.as_str()))
            .collect::<Vec<_>>();
        by_ordinal.sort_unstable();
        for ((_, _, at_ordinal), (_, at_design)) in by_ordinal.iter().zip(&in_design) {
            if at_ordinal != at_design {
                misplaced.insert(*at_ordinal);
            }
        }
    }
    misplaced
}

/// The fields `design` leaves out of `model`, where the rest of the design
/// holds `held`.
pub(super) fn parameter_cut(
    model: &ModelParameter,
    design: &DesignParameter,
    held: &Held<'_>,
) -> BTreeSet<&'static str> {
    let mut cut = BTreeSet::new();
    let mut leave = |field: ModelParameterField, carried: bool| {
        if !carried {
            cut.insert(field.key());
        }
    };
    leave(
        ModelParameterField::ProductDefinition,
        model.product_definition.as_ref().is_none_or(|definition| {
            *definition == design.scope || Some(definition) == held.component
        }),
    );
    leave(
        ModelParameterField::Owner,
        model.owner.is_none() || held.owner,
    );
    leave(ModelParameterField::Ordinal, !held.misplaced);
    let source_name = model
        .properties
        .iter()
        .find(|(key, _)| key.as_str() == SOURCE_NAME)
        .map(|(_, name)| name.as_str());
    leave(
        ModelParameterField::Name,
        model.name.trim().is_empty()
            || (model
                .properties
                .get("generated_name")
                .is_some_and(|value| value == "1")
                && design.name.is_none())
            || design.name.as_ref().is_some_and(|name| {
                name.as_str() == model.name || Some(name.as_str()) == source_name
            }),
    );
    leave(
        ModelParameterField::Display,
        model
            .display
            .as_ref()
            .is_none_or(|display| match design.display {
                Some(stated) => stated == design_display(*display),
                None => held.measured,
            }),
    );
    leave(
        ModelParameterField::Value,
        model.value.as_ref().is_none_or(|value| {
            design
                .value
                .as_ref()
                .or(held.evaluated)
                .is_some_and(|stated| value_carried(value, design.kind.as_ref(), stated))
                || scalar_carried(model, value, design)
                || driven_literal(design)
                    .is_some_and(|stated| value_carried(value, design.kind.as_ref(), &stated))
        }),
    );
    let expression = expression_carried(model, design);
    leave(ModelParameterField::ExpressionText, expression);
    leave(
        ModelParameterField::Dependencies,
        expression || model.dependencies.is_empty(),
    );
    leave(
        ModelParameterField::Properties,
        properties_carried(model, design),
    );
    leave(ModelParameterField::Pmi, model.pmi.is_none());
    leave(
        ModelParameterField::NativeRef,
        model.native_ref.is_none()
            || model.native_ref.as_deref() == design.native_ref.as_ref().map(Identity::as_str),
    );
    cut
}

/// Whether two reals are equal to 15 significant digits (§5.12).
fn same_number(left: f64, right: f64) -> bool {
    format!("{left:.14e}") == format!("{right:.14e}")
}

/// Whether `stated`, of the kind `kind`, is the value `value` in the
/// quantity it implies. A number of no stated kind is a real.
fn value_carried(value: &ModelValue, kind: Option<&ValueKind>, stated: &ParameterValue) -> bool {
    let quantity = |quantity: Quantity, number: f64| {
        *kind.unwrap_or(&ValueKind::Quantity(Quantity::REAL)) == ValueKind::Quantity(quantity)
            && matches!(stated, ParameterValue::Number(stated) if same_number(stated.get(), number))
    };
    match value {
        ModelValue::Length(length) => quantity(Quantity::LENGTH, length.get()),
        ModelValue::Angle(angle) => quantity(Quantity::ANGLE, angle.get()),
        ModelValue::Real(real) => quantity(Quantity::REAL, real.get()),
        ModelValue::Integer(integer) => {
            matches!(stated, ParameterValue::Integer(stated) if stated == integer)
        }
        ModelValue::Boolean(flag) => {
            matches!(stated, ParameterValue::Boolean(stated) if stated == flag)
        }
        ModelValue::String(text) => {
            matches!(stated, ParameterValue::Text(stated) if stated == text)
        }
    }
}

fn scalar_carried(model: &ModelParameter, value: &ModelValue, design: &DesignParameter) -> bool {
    let (Some(native), ModelValue::Real(raw), Some(ParameterValue::Number(stated))) =
        (&model.native_ref, value, &design.value)
    else {
        return false;
    };
    if !native.starts_with("sldprt:feature-input:scalar#")
        || design.native_ref.as_ref().map(Identity::as_str) != Some(native)
    {
        return false;
    }
    match design.kind {
        Some(ValueKind::Quantity(Quantity::LENGTH)) => {
            same_number(raw.get() * 1000.0, stated.get())
        }
        Some(ValueKind::Quantity(Quantity::ANGLE)) => same_number(raw.get(), stated.get()),
        _ => false,
    }
}

fn driven_literal(design: &DesignParameter) -> Option<ParameterValue> {
    if !matches!(design.definition, ParameterDefinition::Driven) {
        return None;
    }
    let NativeOption::Text(Dimension::Literal(text)) = design.source_settings.get("f3d:literal")?
    else {
        return None;
    };
    let text = text.as_str().trim();
    let number = text.trim_end_matches(|character: char| character.is_ascii_alphabetic());
    let suffix = &text[number.len()..];
    let (factor, quantity) = if suffix.is_empty() {
        (1.0, Quantity::REAL)
    } else {
        UnitSymbol::ALL
            .into_iter()
            .find(|symbol| symbol.name() == suffix)?
            .canonical()
    };
    if design.kind != Some(ValueKind::Quantity(quantity)) {
        return None;
    }
    let number = number.trim_end().parse::<f64>().ok()?;
    FiniteReal::new(number * factor).map(ParameterValue::Number)
}

/// Whether `design` states `model`'s expression text and every parameter
/// it references.
fn expression_carried(model: &ModelParameter, design: &DesignParameter) -> bool {
    let text = model.expression.trim();
    let references = json_strings(&design.definition);
    if !model
        .dependencies
        .iter()
        .all(|dependency| references.contains(dependency.as_str()))
    {
        return false;
    }
    if text.is_empty() {
        return true;
    }
    match &design.definition {
        ParameterDefinition::Expression(Expression::Source { tokens, .. }) => spells(tokens, text),
        ParameterDefinition::Expression(Expression::Neutral(neutral)) => {
            let number_text = match (&model.display, design.display) {
                (Some(ModelDisplay::Diameter), Some(DimensionDisplay::Diameter)) => text
                    .strip_prefix("<MOD-DIAM>")
                    .or_else(|| text.strip_prefix("&lt;MOD-DIAM&gt;")),
                (Some(ModelDisplay::Radius), Some(DimensionDisplay::Radius)) => text
                    .strip_prefix("<MOD-RHO>")
                    .or_else(|| text.strip_prefix("&lt;MOD-RHO&gt;")),
                _ => None,
            };
            if let Some(operand) = text
                .strip_prefix("-(")
                .and_then(|text| text.strip_suffix(')'))
            {
                return negated_literal_carried(operand, &neutral.0);
            }
            let literal = literal(&neutral.0);
            if let (Some(number), Some(Literal::Number(stated))) = (number_text, &literal) {
                return number
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(|number| number.is_finite() && same_number(*stated, number));
            }
            match (literal, literal_number(text)) {
                (Some(Literal::Number(stated)), Some(number)) => same_number(stated, number),
                (Some(Literal::Flag(stated)), _) => text.eq_ignore_ascii_case(&stated.to_string()),
                (Some(Literal::Text(stated)), _) => {
                    stated == text
                        || text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) == Some(stated)
                }
                (Some(Literal::Number(_)), None) => false,
                (None, number) => number.is_none(),
            }
        }
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => {
            let held = json_strings(&design.native_options)
                .into_iter()
                .chain(json_strings(&design.source_settings))
                .any(|held| held.trim() == text);
            held || bare_value(text, model.value.as_ref())
        }
    }
}

/// Whether `text` is a bare number that equals the value `value` holds.
fn bare_value(text: &str, value: Option<&ModelValue>) -> bool {
    let number = |stated: f64| {
        text.parse::<f64>()
            .is_ok_and(|number| same_number(stated, number))
    };
    match value {
        Some(ModelValue::Length(length)) => number(length.get()),
        Some(ModelValue::Angle(angle)) => number(angle.get()),
        Some(ModelValue::Real(real)) => number(real.get()),
        Some(ModelValue::Integer(integer)) => text.parse::<i64>() == Ok(*integer),
        Some(ModelValue::Boolean(_) | ModelValue::String(_)) | None => false,
    }
}

/// A one-literal neutral tree.
enum Literal<'a> {
    Number(f64),
    Flag(bool),
    Text(&'a str),
}

fn literal<R>(node: &Node<R>) -> Option<Literal<'_>> {
    match node {
        Node::Number { value, .. } => Some(Literal::Number(value.get())),
        Node::Unary {
            op: UnaryOp::Negate,
            operand,
        } => match operand.as_ref() {
            Node::Number { value, .. } => Some(Literal::Number(-value.get())),
            _ => None,
        },
        Node::Boolean(flag) => Some(Literal::Flag(*flag)),
        Node::Text(text) => Some(Literal::Text(text)),
        _ => None,
    }
}

fn negated_literal_carried<R>(text: &str, tree: &Node<R>) -> bool {
    let Node::Unary {
        op: UnaryOp::Negate,
        operand,
    } = tree
    else {
        return false;
    };
    let Node::Number { value, unit } = operand.as_ref() else {
        return false;
    };
    let mut words = text.split_whitespace();
    let Some(number) = words.next().and_then(|word| word.parse::<f64>().ok()) else {
        return false;
    };
    let symbol = words.next().unwrap_or("");
    let unit_matches = match unit.0.as_slice() {
        [] => matches!(symbol, "" | "ul"),
        [factor] => factor.power.get() == 1 && factor.symbol.name() == symbol,
        _ => false,
    };
    number.is_finite() && same_number(number, value.get()) && unit_matches && words.next().is_none()
}

/// The number of a literal's text: a number with an optional unit after
/// it.
fn literal_number(text: &str) -> Option<f64> {
    let (number, unit) = text
        .char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .rev()
        .find_map(|at| {
            let number = text[..at]
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())?;
            Some((number, &text[at..]))
        })?;
    unit.trim()
        .chars()
        .all(|unit| {
            unit.is_alphanumeric() || matches!(unit, '°' | '"' | '\'' | '[' | ']' | '^' | '/')
        })
        .then_some(number)
}

/// Whether the source tokens `tokens` spell `text`, white space aside: each
/// text token in turn, with at least one character for each reference
/// before the next text token or the end.
fn spells<R>(tokens: &[ExpressionToken<R>], text: &str) -> bool {
    fn squeeze(text: &str) -> String {
        text.chars().filter(|unit| !unit.is_whitespace()).collect()
    }
    if tokens.is_empty() {
        return false;
    }
    let text = squeeze(text);
    let mut rest = text.as_str();
    let mut references = 0;
    for token in tokens {
        match token {
            ExpressionToken::Reference(_) => references += 1,
            ExpressionToken::Text(part) => {
                let part = squeeze(part);
                if part.is_empty() {
                    continue;
                }
                let Some(skip) = rest
                    .char_indices()
                    .map(|(at, _)| at)
                    .chain(std::iter::once(rest.len()))
                    .nth(references)
                else {
                    return false;
                };
                let Some(at) = rest[skip..].find(&part) else {
                    return false;
                };
                if references == 0 && at != 0 {
                    return false;
                }
                rest = &rest[skip + at + part.len()..];
                references = 0;
            }
        }
    }
    if references == 0 {
        rest.is_empty()
    } else {
        rest.chars().count() >= references
    }
}

/// Whether `design` holds the properties of `model`: a native record either
/// names holds them, and `design` states the driven flag they hold.
fn properties_carried(model: &ModelParameter, design: &DesignParameter) -> bool {
    let driven = DRIVEN_FLAGS.iter().find_map(|(key, driven, driving)| {
        let value = model
            .properties
            .iter()
            .find(|(name, _)| name.as_str() == *key)
            .map(|(_, value)| value.as_str())?;
        if value == *driven {
            Some(true)
        } else if value == *driving {
            Some(false)
        } else {
            None
        }
    });
    let flag = driven
        .is_none_or(|driven| driven == matches!(design.definition, ParameterDefinition::Driven));
    flag && (model.properties.is_empty()
        || model.native_ref.is_some()
        || design.native_ref.is_some())
}

#[cfg(test)]
mod tests;
