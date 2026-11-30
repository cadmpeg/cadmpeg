// SPDX-License-Identifier: Apache-2.0
//! Patterns stated from the records their properties stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{InputRole, PlaneValue, PostStep, Relation, Subject};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, Locus,
    MirrorLayout, PatternLayout, PatternRun, ScaleLayout, Spacing,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::OrderedSelection;

use crate::design::pattern::{
    ReadLayout, ReadLinear, ReadLocations, ReadPattern, ReadPolar, ReadReference, ReadStage,
};

use super::{
    across, kinds, pick, unread, Angle, AxisValue, Construction, ConstructionInput,
    DesignParameter, Dimension, FeatureOperation, FreecadLossCode, InputReference, Length,
    LossNote, Members, PickTarget, Picks, Selection, Stating,
};

const OFFSET_MATCH_TOLERANCE: f64 = f64::EPSILON * 8.0;

/// The design pattern of `read`, and whether a stored operand is not in it.
/// `None` where its seeds or its layout have no statement.
pub(super) fn state(
    read: &ReadPattern,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let mut seen = BTreeSet::new();
    let mut picks = Vec::new();
    for seed in &read.seeds {
        if !stating.context.stated_features.contains(seed) || !seen.insert(seed) {
            stating.note(&["pattern seed"], losses);
            return None;
        }
        picks.push(pick(PickTarget::FeatureResult(seed.clone()), None));
    }
    let Some(first) = picks.first().cloned() else {
        losses.push(
            FreecadLossCode::FeatureOperandNotTransferred
                .note(format!("{}: pattern seeds are unresolved", stating.feature)),
        );
        return None;
    };
    let selection = |picks| -> Option<OrderedSelection> {
        Some(Selection {
            at: stating.anchor.clone(),
            picks: Picks::Named(Members::new(picks).ok()?),
            native: None,
        })
    };
    let mut dropped = Vec::new();
    let features = selection(picks)?;
    let mut layout = Layout {
        stating,
        bind: !matches!(read.layout, ReadLayout::Stages(_)),
        first: selection(vec![first])?,
        dropped: &mut dropped,
    };
    let layout = match &read.layout {
        ReadLayout::Single(stage) => widened(layout.stage(stage)?),
        ReadLayout::Grid(grid) => PatternLayout::Composite(vec![
            CompositeStage::Linear(layout.linear(&grid[0], "")?),
            CompositeStage::Linear(layout.linear(&grid[1], "2")?),
        ]),
        ReadLayout::Stages(stages) => {
            layout
                .dropped
                .push("composite stage parameter relationships");
            let mut stages = stages
                .iter()
                .map(|stage| layout.stage(stage))
                .collect::<Option<Vec<_>>>()?;
            match stages.len() {
                1 => widened(stages.remove(0)),
                _ => PatternLayout::Composite(stages),
            }
        }
    };
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Pattern(Box::new(Pattern {
        seeds: PatternSeeds::Features {
            features,
            method: None,
        },
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    Some((operation, false))
}

fn widened(stage: CompositeStage) -> PatternLayout {
    match stage {
        CompositeStage::Linear(layout) => PatternLayout::Linear(layout),
        CompositeStage::Circular(layout) => PatternLayout::Circular(layout),
        CompositeStage::Mirror(layout) => PatternLayout::Mirror(layout),
        CompositeStage::Scale(layout) => PatternLayout::Scale(layout),
        CompositeStage::Native(name) => PatternLayout::Native(name),
    }
}

fn run<Q>(spacing: Spacing<Q>) -> PatternRun<Q> {
    PatternRun {
        spacing,
        sides: None,
        seed: None,
        increments: Vec::new(),
    }
}

/// A layout, and what its statement drops.
struct Layout<'a> {
    stating: &'a Stating<'a>,
    /// Its values are properties of the pattern. Those of a multi-transform
    /// are properties of its stages, which are no features.
    bind: bool,
    /// The first seed.
    first: OrderedSelection,
    dropped: &'a mut Vec<&'static str>,
}

impl Layout<'_> {
    fn stage(&mut self, stage: &ReadStage) -> Option<CompositeStage> {
        Some(match stage {
            ReadStage::Linear(read) => CompositeStage::Linear(self.linear(read, "")?),
            ReadStage::Polar(read) => CompositeStage::Circular(self.polar(read)?),
            ReadStage::Mirror { reference, plane } => {
                let resolved = plane.and_then(|(origin, normal)| {
                    Some(PlaneValue {
                        origin,
                        normal,
                        x_axis: across(normal)?,
                    })
                });
                if plane.is_some() && resolved.is_none() {
                    self.dropped.push("mirror plane frame");
                }
                CompositeStage::Mirror(MirrorLayout {
                    plane: Construction {
                        inputs: vec![self.input(Some(reference))],
                        after: Vec::new(),
                        solution: None,
                        mode: None,
                        resolved,
                        resolved_in: BTreeMap::new(),
                    },
                    stitch_tolerance: None,
                })
            }
            ReadStage::Scale { factor, count } => CompositeStage::Scale(ScaleLayout {
                factor: Some(self.dimension("Factor", *factor, factor.get())),
                count: Some(self.dimension("Occurrences", *count, f64::from(*count))),
                center: Locus::Point(Box::new(Construction::<kinds::Point> {
                    inputs: vec![ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Whole,
                            relation: Relation::Centroid,
                        }),
                        reference: Some(InputReference::Picks(self.first.clone())),
                        value: None,
                        reversed: None,
                    }],
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: None,
                    resolved_in: BTreeMap::new(),
                })),
            }),
        })
    }

    /// The properties of `read` end with `suffix`.
    fn linear(&mut self, read: &ReadLinear, suffix: &str) -> Option<LinearLayout> {
        if read.direction.is_none() {
            self.dropped.push("pattern direction");
        }
        let count = self.dimension(
            &format!("Occurrences{suffix}"),
            read.count,
            f64::from(read.count),
        );
        let spacing = match read.offsets.step() {
            Some(step) => {
                let pitch = Length::from_assigned_real(step);
                let total = Length::new(pitch.get() * f64::from(read.count.checked_sub(1)?))?;
                self.spacing(&read.offsets, count, (total, "Length"), pitch, suffix)
            }
            None => self.list(&read.offsets, suffix, Length::new)?,
        };
        let direction = Construction::<kinds::Direction> {
            inputs: self.reference(&read.reference),
            after: self.after(read.reversed, suffix),
            solution: None,
            mode: None,
            resolved: read.direction,
            resolved_in: BTreeMap::new(),
        };
        Some(LinearLayout {
            first: LinearRun {
                direction,
                run: run(spacing),
            },
            second: None,
            seed_only: None,
        })
    }

    fn polar(&mut self, read: &ReadPolar) -> Option<CircularLayout> {
        let spacing = match read.angles.step() {
            Some(_) => {
                let total = Angle::from(read.angles.turn(read.count)?);
                let pitch = Angle::new(total.get() / f64::from(read.count.checked_sub(1)?))?;
                let count = self.dimension("Occurrences", read.count, f64::from(read.count));
                let offset_run = self.bind && read.angles.by_offset;
                if offset_run && read.angles.varied {
                    self.drop_relationship(pitch.get(), "");
                }
                if offset_run && !read.angles.varied {
                    Spacing::Pitch {
                        count: Some(count),
                        pitch: Some(self.held("Offset", pitch)),
                    }
                } else {
                    Spacing::Span {
                        count: Some(count),
                        span: Some(if read.angles.by_offset {
                            Dimension::Literal(total)
                        } else {
                            self.held("Angle", total)
                        }),
                    }
                }
            }
            None => self.list(&read.angles, "", |degrees| Angle::new(degrees.to_radians()))?,
        };
        Some(CircularLayout {
            axis: Construction {
                inputs: self.reference(&read.reference),
                after: self.after(read.reversed, ""),
                solution: None,
                mode: None,
                resolved: Some(AxisValue {
                    origin: read.origin,
                    direction: read.direction,
                }),
                resolved_in: BTreeMap::new(),
            },
            angular: run(spacing),
            radial: None,
            orientation: Some(InstanceOrientation::Follow),
        })
    }

    /// The spacing of evenly spaced locations.
    fn spacing(
        &mut self,
        read: &ReadLocations,
        count: Dimension<u32>,
        (total, extent): (Length, &str),
        pitch: Length,
        suffix: &str,
    ) -> Spacing<Length> {
        if self.bind && !read.by_offset {
            return Spacing::Span {
                count: Some(count),
                span: Some(self.held(&format!("{extent}{suffix}"), total)),
            };
        }
        let bound = self.bind && !read.varied;
        if self.bind && read.varied {
            self.drop_relationship(pitch.get(), suffix);
        }
        Spacing::Pitch {
            count: Some(count),
            pitch: Some(if bound {
                self.held(&format!("Offset{suffix}"), pitch)
            } else {
                Dimension::Literal(pitch)
            }),
        }
    }

    /// The intervals of locations with no one spacing.
    fn list<Q: Copy>(
        &mut self,
        read: &ReadLocations,
        suffix: &str,
        value: impl Fn(f64) -> Option<Q>,
    ) -> Option<Spacing<Q>>
    where
        f64: From<Q>,
    {
        let intervals = read
            .values
            .windows(2)
            .map(|pair| value(pair[1].get() - pair[0].get()))
            .collect::<Option<Vec<_>>>()?;
        if self.bind
            && intervals
                .iter()
                .any(|interval| self.uses_offset(f64::from(*interval), suffix))
        {
            self.dropped.push("pattern spacing parameter relationship");
        }
        Some(Spacing::List(
            intervals
                .into_iter()
                .map(|interval| Some(Dimension::Literal(interval)))
                .collect(),
        ))
    }

    fn drop_relationship(&mut self, pitch: f64, suffix: &str) {
        if self.uses_offset(pitch, suffix) {
            self.dropped.push("pattern spacing parameter relationship");
        }
    }

    /// Whether the parameter `Offset` holds the spacing `number`.
    fn uses_offset(&self, number: f64, suffix: &str) -> bool {
        let offset =
            self.parameter(&format!("Offset{suffix}"))
                .and_then(|parameter| match parameter.value {
                    Some(ParameterValue::Number(value)) => Some(value.get()),
                    _ => None,
                });
        offset.is_some_and(|offset| {
            (offset - number).abs()
                <= OFFSET_MATCH_TOLERANCE * offset.abs().max(number.abs()).max(1.0)
        })
    }

    /// The parameter `name` of the pattern, where it holds a number.
    fn parameter(&self, name: &str) -> Option<&DesignParameter> {
        self.stating
            .parameter(name)
            .filter(|parameter| matches!(parameter.value, Some(ParameterValue::Number(_))))
    }

    /// The value the parameter `name` holds, and `value` where there is none.
    fn held<Q>(&self, name: &str, value: Q) -> Dimension<Q> {
        self.parameter(name)
            .map_or(Dimension::Literal(value), |parameter| {
                Dimension::Parameter(parameter.id.clone())
            })
    }

    fn dimension<Q>(&self, name: &str, value: Q, number: f64) -> Dimension<Q> {
        if self.bind {
            self.stating.dimension(name, value, number)
        } else {
            Dimension::Literal(value)
        }
    }

    fn after(&self, reversed: bool, suffix: &str) -> Vec<PostStep> {
        if !reversed {
            Vec::new()
        } else if self.bind {
            let flag = self.stating.flag(&format!("Reversed{suffix}"), true);
            vec![PostStep::Flip(flag)]
        } else {
            vec![PostStep::Flip(Dimension::Literal(true))]
        }
    }

    fn reference(&self, reference: &ReadReference) -> Vec<ConstructionInput> {
        match reference {
            ReadReference::Vector => Vec::new(),
            ReadReference::Link(property) => vec![self.input(property.as_deref())],
        }
    }

    fn input(&self, property: Option<&str>) -> ConstructionInput {
        ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(unread(
                property.filter(|_| self.bind),
                &self.stating.anchor,
            ))),
            value: None,
            reversed: None,
        }
    }
}
