// SPDX-License-Identifier: Apache-2.0
//! The `ComponentPattern` of each `Draft` array whose numbers give the
//! placement of its copies (§6.7). The first copy, which no feature creates,
//! is the seed, and the other copies are the instances. The feature names the
//! definition of the array as its component, so the layout is in the frame of
//! the copies.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, InputReference, InputRole,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::{ComponentInstance, ComponentPattern};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, PatternLayout,
    PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::selection::{Anchor, Members, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, IdentityKey, OccurrenceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::super::stored::{StoredParameter, StoredValue};
use super::super::{design_identity_text, feature_id};
use super::operations::{dimension, Parameters};
use super::{joints, Source};
use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};
use crate::product::array_layout::{CopyLayout, CopyPattern, CopyRun};

const AXES: [&str; 3] = ["x", "y", "z"];

/// One parameter for each number of an array of `patterns` that its
/// `ExpressionEngine` binds, named by the path of the number below the object
/// (`NumberX`, `IntervalX.x`) and holding the expression and the stored value.
/// An expression that binds no one number is reported to `losses`.
///
/// # Errors
///
/// An identity that the object's name does not form.
pub(super) fn parameters(
    patterns: &[CopyPattern],
    objects: &[ObjectRecord],
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<StoredParameter>, CodecError> {
    let mut parameters = Vec::new();
    if patterns.is_empty() {
        return Ok(parameters);
    }
    let by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    for pattern in patterns {
        let (Some(&object), Some(engine)) = (
            by_id.get(pattern.object.as_str()),
            source.property(&pattern.object, "ExpressionEngine"),
        ) else {
            continue;
        };
        let owner = feature_id(object)?;
        let mut stated = BTreeSet::new();
        let bindings = engine
            .values()
            .iter()
            .filter(|value| value.tag == "Expression");
        for (position, binding) in (0_u32..).zip(bindings) {
            let (Some(path), Some(expression)) = (
                binding.attributes.get("path"),
                binding.attributes.get("expression"),
            ) else {
                continue;
            };
            let path = path.strip_prefix('.').unwrap_or(path);
            let (name, component) = path
                .split_once('.')
                .map_or((path, None), |(name, component)| (name, Some(component)));
            let Some(property) = source
                .property(&pattern.object, name)
                .filter(|_| pattern.layout.reads(name))
            else {
                continue;
            };
            let Some(value) = value(property, component) else {
                losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                    "array {} binds {path}, which is no one number; the pattern states its stored value",
                    pattern.object
                )));
                continue;
            };
            if !stated.insert(path) {
                continue;
            }
            parameters.push(StoredParameter {
                id: ParameterId::mint(design_identity_text(
                    "parameter",
                    object,
                    format_args!(":{}", IdentityKey::encode_segment(path)),
                ))
                .map_err(CodecError::malformed)?,
                owner: Some(owner.clone()),
                position,
                name: path.to_owned(),
                expression: expression.clone(),
                value: Some(value),
                properties: BTreeMap::from([(
                    cadmpeg_core::nonblank_literal!("expression_native_ref"),
                    engine.id.clone(),
                )]),
                native_ref: Some(property.id.clone()),
            });
        }
    }
    Ok(parameters)
}

/// The number that `property`, or its component `component`, stores.
fn value(property: &PropertyRecord, component: Option<&str>) -> Option<StoredValue> {
    let stored = property.values().first()?;
    let number = |name: &str| stored.attributes.get(name)?.parse::<f64>().ok();
    match (property.type_name.as_str(), component) {
        ("App::PropertyInteger", None) => stored
            .attributes
            .get("value")?
            .parse::<i64>()
            .ok()
            .map(StoredValue::Integer),
        ("App::PropertyAngle", None) => {
            Angle::new(number("value")?.to_radians()).map(StoredValue::Angle)
        }
        (kind, Some(component)) => {
            let number = number(match component {
                "x" => "valueX",
                "y" => "valueY",
                "z" => "valueZ",
                _ => return None,
            })?;
            match kind {
                "App::PropertyVectorDistance" => Length::new(number).map(StoredValue::Length),
                "App::PropertyVector" => FiniteReal::new(number).map(StoredValue::Real),
                _ => None,
            }
        }
        _ => None,
    }
}

impl CopyLayout {
    /// Whether an array of this type takes its layout from property `name`.
    fn reads(&self, name: &str) -> bool {
        match self {
            Self::Ortho(_) => ["Number", "Interval"].iter().any(|stem| {
                name.strip_prefix(stem)
                    .is_some_and(|end| matches!(end, "X" | "Y" | "Z"))
            }),
            Self::Polar { .. } => matches!(name, "NumberPolar" | "Angle" | "Axis" | "Center"),
        }
    }
}

/// Restates the `PlaceSet` of each array of `patterns` as its pattern, bound
/// to `parameters`. A bound number that the pattern does not follow is
/// reported to `losses`.
pub(super) fn project(
    ir: &CadIr,
    patterns: &[CopyPattern],
    features: &mut [Feature],
    parameters: &Parameters<'_>,
    losses: &mut Vec<LossNote>,
) {
    if patterns.is_empty() {
        return;
    }
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| Some((definition.native_ref.as_ref()?.as_str(), definition)))
        .collect::<HashMap<_, _>>();
    let patterns = patterns
        .iter()
        .map(|pattern| (pattern.object.as_str(), pattern))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let FeatureOperation::PlaceSet(set) = &feature.definition.operation else {
            continue;
        };
        let Some((object, pattern)) = feature
            .native_ref
            .as_ref()
            .map(Identity::as_str)
            .and_then(|object| Some((object, *patterns.get(object)?)))
        else {
            continue;
        };
        let Some(&definition) = definitions.get(object) else {
            continue;
        };
        let mut stating = Stating {
            feature: &feature.id,
            parameters,
            followed: BTreeSet::new(),
        };
        let Some(operation) = operation(pattern, definition, set.occurrences.len(), &mut stating)
        else {
            continue;
        };
        for (_, name) in parameters
            .keys()
            .filter(|(owner, name)| **owner == feature.id && !stating.followed.contains(*name))
        {
            losses.push(
                FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                    "array {object} states {name} by its stored value; the pattern does not follow its expression"
                )),
            );
        }
        feature.definition.operation = operation;
        feature.component = Some(definition.id.clone());
    }
}

fn operation(
    pattern: &CopyPattern,
    definition: &ProductDefinition,
    copies: usize,
    stating: &mut Stating<'_>,
) -> Option<FeatureOperation> {
    let placed = definition.occurrences.iter().collect::<BTreeSet<_>>();
    let mut instances = Vec::new();
    let mut seed = None;
    for position in 0..copies {
        let copy = OccurrenceId::mint(crate::native::model_id(
            "occurrence",
            &pattern.object,
            &position.to_string(),
        ))
        .ok()
        .filter(|copy| placed.contains(copy))?;
        if position == 0 {
            seed = Some(copy);
        } else {
            instances.push(ComponentInstance {
                index: InstanceIndex(pattern.layout.index(position)?),
                occurrences: vec![copy],
            });
        }
    }
    let seed = joints::pick(vec![seed?], String::new());
    Some(FeatureOperation::ComponentPattern(Box::new(
        ComponentPattern {
            seeds: Selection {
                at: Anchor::Current,
                picks: Picks::Named(Members::new(vec![seed]).ok()?),
                native: None,
            },
            layout: stating.layout(&pattern.layout)?,
            instances,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
    )))
}

/// The feature that a layout is stated for, and its bound numbers that the
/// layout follows.
struct Stating<'a> {
    feature: &'a FeatureId,
    parameters: &'a Parameters<'a>,
    followed: BTreeSet<String>,
}

impl Stating<'_> {
    fn dimension<T>(&mut self, name: &str, value: T, number: f64) -> Dimension<T> {
        let stated = dimension(self.feature, self.parameters, name, value, number);
        if !matches!(stated, Dimension::Literal(_)) {
            self.followed.insert(name.to_owned());
        }
        stated
    }

    fn layout(&mut self, layout: &CopyLayout) -> Option<PatternLayout> {
        let runs = match layout {
            CopyLayout::Ortho(runs) => runs,
            CopyLayout::Polar {
                count,
                degrees,
                axis,
                center,
            } => {
                let angle = Angle::new(degrees.to_radians())?;
                return Some(PatternLayout::Circular(CircularLayout {
                    axis: self.axis(*axis, *center)?,
                    angular: run(Spacing::Span {
                        count: Some(self.dimension("NumberPolar", *count, f64::from(*count))),
                        span: Some(self.dimension("Angle", angle, angle.get())),
                    }),
                    radial: None,
                    orientation: Some(InstanceOrientation::Follow),
                }));
            }
        };
        Some(match runs.as_slice() {
            [] => return None,
            [first] => PatternLayout::Linear(self.linear(first, None)?),
            [first, second] => PatternLayout::Linear(self.linear(first, Some(second))?),
            [first, second, rest @ ..] => {
                let mut stages = vec![CompositeStage::Linear(self.linear(first, Some(second))?)];
                for run in rest {
                    stages.push(CompositeStage::Linear(self.linear(run, None)?));
                }
                PatternLayout::Composite(stages)
            }
        })
    }

    fn linear(&mut self, first: &CopyRun, second: Option<&CopyRun>) -> Option<LinearLayout> {
        Some(LinearLayout {
            first: self.linear_run(first)?,
            second: match second {
                Some(second) => Some(self.linear_run(second)?),
                None => None,
            },
            seed_only: second.map(|_| Dimension::Literal(false)),
        })
    }

    /// The pitch follows an expression only along an axis: the length of
    /// another interval is no one number of the array.
    fn linear_run(&mut self, read: &CopyRun) -> Option<LinearRun> {
        let interval = read.interval;
        let components = [interval.x, interval.y, interval.z];
        let mut along = AXES
            .iter()
            .zip(components)
            .filter(|(_, component)| *component != 0.0);
        let pitch = match (along.next(), along.next()) {
            (Some((axis, component)), None) => {
                let pitch = component.abs();
                let name = format!("Interval{}.{axis}", read.name);
                self.dimension(&name, Length::new(pitch)?, pitch)
            }
            _ => Dimension::Literal(Length::new(interval.norm())?),
        };
        Some(LinearRun {
            direction: Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(UnitVector3::normalized(interval)?),
                resolved_in: BTreeMap::new(),
            },
            run: run(Spacing::Pitch {
                count: Some(self.dimension(
                    &format!("Number{}", read.name),
                    read.count,
                    f64::from(read.count),
                )),
                pitch: Some(pitch),
            }),
        })
    }

    /// The axis along `axis` through `center`, by their components where an
    /// expression binds one.
    fn axis(&mut self, axis: Vector3, center: Vector3) -> Option<Construction<kinds::Axis>> {
        let origin = FinitePoint3::new(Point3::new(center.x, center.y, center.z))?;
        let followed = self.followed.len();
        let mut lengths = Vec::new();
        let mut reals = Vec::new();
        for (name, (at, along)) in
            AXES.iter()
                .zip([(center.x, axis.x), (center.y, axis.y), (center.z, axis.z)])
        {
            lengths.push(self.dimension(&format!("Center.{name}"), Length::new(at)?, at));
            reals.push(self.dimension(&format!("Axis.{name}"), FiniteReal::new(along)?, along));
        }
        let [x, y, z] = <[_; 3]>::try_from(lengths).ok()?;
        let position = ScalarDimension::Position { x, y, z };
        let [x, y, z] = <[_; 3]>::try_from(reals).ok()?;
        let components = ScalarDimension::Components { x, y, z };
        let input = |relation, reference, value| ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference,
            value,
            reversed: None,
        };
        let inputs = if self.followed.len() == followed {
            Vec::new()
        } else {
            let point = Construction {
                inputs: vec![input(Relation::Coordinates, None, Some(position))],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(origin),
                resolved_in: BTreeMap::new(),
            };
            let point = InputReference::Built(Box::new(AnyConstruction::Point(point)));
            vec![
                input(Relation::Coincident, Some(point), None),
                input(Relation::Coordinates, None, Some(components)),
            ]
        };
        Some(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(AxisValue {
                origin,
                direction: UnitVector3::normalized(axis)?,
            }),
            resolved_in: BTreeMap::new(),
        })
    }
}

fn run<Q>(spacing: Spacing<Q>) -> PatternRun<Q> {
    PatternRun {
        spacing,
        sides: Some(RunSides::One),
        seed: None,
        increments: Vec::new(),
    }
}
