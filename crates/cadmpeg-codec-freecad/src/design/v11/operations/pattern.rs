// SPDX-License-Identifier: Apache-2.0
//! Patterns stated from the records their properties stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    AnyConstruction, InputRole, PlaneValue, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, Locus,
    MirrorLayout, PatternLayout, PatternRun, ScaleLayout, Spacing,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::OrderedSelection;

use crate::design::operand::ReadSelection;
use crate::design::pattern::{
    ReadLayout, ReadLinear, ReadMember, ReadPattern, ReadPolar, ReadReference, ReadSeeds,
    ReadSpacing, ReadStage,
};

use super::{
    across, kinds, pick, unread, Angle, AxisValue, Construction, ConstructionInput,
    DesignParameter, Dimension, FeatureId, FeatureOperation, FinitePoint3, FreecadLossCode,
    InputReference, Length, LossNote, Members, NativeOption, NativeOptions, PickTarget, Picks,
    Selection, Stating,
};

/// Slack on a stored full turn, for an angle a unit conversion rounds.
const FULL_TURN_TOLERANCE_DEGREES: f64 = 1.0e-9;

/// The design pattern of `read`, and whether a stored operand is not in it.
/// `None` where its seeds or its layout have no statement.
pub(super) fn state(
    read: &ReadPattern,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let mut dropped = Vec::new();
    let (seeds, center) = match &read.seeds {
        ReadSeeds::Features(seeds) => {
            let (features, first) = features(seeds, stating, losses)?;
            let seeds = PatternSeeds::Features {
                features,
                method: None,
            };
            (seeds, Center::Centroid(first))
        }
        ReadSeeds::WholeShape { base, .. } => {
            let held = base.as_ref().and_then(|base| stating.result(base));
            if held.is_none() {
                dropped.push("pattern seed");
            }
            let at = stating.place(&stating.anchor, base);
            let mut bodies = unread(None, &at);
            if let (Some(base), Some(target)) = (base, held) {
                let whole = if stating.is_unheld(&at, base) {
                    stating.name_of(base)?
                } else {
                    pick(target, None)
                };
                bodies.picks = Picks::Named(Members::new(vec![whole]).ok()?);
            }
            let seeds = PatternSeeds::Bodies {
                bodies,
                join: Some(true),
            };
            (seeds, Center::Placement(base.clone()))
        }
    };
    let mut layout = Layout {
        stating,
        member: None,
        center,
        dropped: &mut dropped,
        unstated: !read.mode_is_read,
        native_options: NativeOptions::new(),
    };
    let stated = match &read.layout {
        ReadLayout::Single(stage) => widened(layout.stage(stage)?),
        ReadLayout::Stages(members) => {
            let mut stages = Vec::new();
            for member in members {
                layout.member = Some(member);
                stages.push(layout.stage(&member.stage)?);
            }
            match stages.len() {
                1 => widened(stages.remove(0)),
                _ => PatternLayout::Composite(stages),
            }
        }
    };
    let Layout {
        unstated,
        native_options,
        ..
    } = layout;
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout: stated,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    Some((operation, unstated))
}

/// The picks of the seed features `seeds`, and of the first. `None` where a seed
/// has no statement.
fn features(
    seeds: &[FeatureId],
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(OrderedSelection, OrderedSelection)> {
    let at = stating.place(&stating.anchor, seeds);
    let mut seen = BTreeSet::new();
    let mut picks = Vec::new();
    for seed in seeds {
        if !stating.context.stated_features.contains(seed) || !seen.insert(seed) {
            stating.note(&["pattern seed"], losses);
            return None;
        }
        picks.push(if stating.is_unheld(&at, seed) {
            stating.name_of(seed)?
        } else {
            pick(PickTarget::FeatureResult(seed.clone()), None)
        });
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
            at: at.clone(),
            picks: Picks::Named(Members::new(picks).ok()?),
            native: None,
        })
    };
    Some((selection(picks)?, selection(vec![first])?))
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

/// What a scale leaves in place.
enum Center {
    /// The centroid of the first seed.
    Centroid(OrderedSelection),
    /// The placement of the feature whose whole shape the pattern repeats.
    Placement(Option<FeatureId>),
}

/// A layout, and what its statement drops.
struct Layout<'a> {
    stating: &'a Stating<'a>,
    /// The transformation of a multi-transform whose properties hold the
    /// values. `None` where they are properties of the pattern.
    member: Option<&'a ReadMember>,
    center: Center,
    dropped: &'a mut Vec<&'static str>,
    /// An operand that the pattern needs is stated nowhere.
    unstated: bool,
    /// The values that decide the layout and have no field in it.
    native_options: NativeOptions,
}

impl Layout<'_> {
    fn stage(&mut self, stage: &ReadStage) -> Option<CompositeStage> {
        Some(match stage {
            ReadStage::Linear(read) => CompositeStage::Linear(self.linear(read, None)?),
            ReadStage::Grid(grid) => {
                let [first, second] = &**grid;
                CompositeStage::Linear(self.linear(first, Some(second))?)
            }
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
                center: Locus::Point(Box::new(self.scale_center())),
            }),
        })
    }

    fn scale_center(&mut self) -> Construction<kinds::Point> {
        let point = |inputs, resolved| Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved,
            resolved_in: BTreeMap::new(),
        };
        let input = |relation, reference, value| ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(reference),
            value,
            reversed: None,
        };
        let base = match &self.center {
            Center::Centroid(first) => {
                let first = InputReference::Picks(first.clone());
                return point(vec![input(Relation::Centroid, first, None)], None);
            }
            Center::Placement(base) => base.as_ref().and_then(|base| {
                let read = self.stating.context.features.get(base)?;
                let source = self.stating.context.source;
                let readable = source
                    .property(&read.object, "Placement")
                    .is_none_or(|stored| {
                        crate::placement::placement_matrix_unreported(stored).is_some()
                    });
                readable.then(|| source.placement(&read.object))
            }),
        };
        let Some(frame) = base else {
            self.dropped.push("pattern scale center");
            return point(vec![self.input(None)], None);
        };
        let Some(frame) = frame else {
            return point(Vec::new(), Some(FinitePoint3::ZERO));
        };
        let resolved = frame.resolved.as_ref().map(|frame| frame.origin);
        let frame = InputReference::Built(Box::new(AnyConstruction::Frame(*frame)));
        let zero = || Dimension::Literal(Length::ZERO);
        let origin = ScalarDimension::Position {
            x: zero(),
            y: zero(),
            z: zero(),
        };
        point(
            vec![input(Relation::Coordinates, frame, Some(origin))],
            resolved,
        )
    }

    /// The layout of one run, or of one in each of two directions.
    fn linear(&mut self, first: &ReadLinear, second: Option<&ReadLinear>) -> Option<LinearLayout> {
        Some(LinearLayout {
            first: self.linear_run(first, "")?,
            second: match second {
                Some(second) => Some(self.linear_run(second, "2")?),
                None => None,
            },
            seed_only: second.map(|_| Dimension::Literal(false)),
        })
    }

    /// The properties of `read` end with `suffix`.
    fn linear_run(&mut self, read: &ReadLinear, suffix: &str) -> Option<LinearRun> {
        if read.direction.is_none() {
            self.dropped.push("pattern direction");
        }
        Some(LinearRun {
            direction: Construction {
                inputs: self.reference(&read.reference),
                after: self.after(read.reversed, suffix),
                solution: None,
                mode: None,
                resolved: read.direction,
                resolved_in: BTreeMap::new(),
            },
            run: run(self.spacing(
                read.spacing.as_ref(),
                read.count,
                ("Length", suffix),
                Length::new,
            )?),
        })
    }

    fn polar(&mut self, read: &ReadPolar) -> Option<CircularLayout> {
        let angle = |degrees: f64| Angle::new(degrees.to_radians());
        let spacing = match &read.spacing {
            // A whole turn has one gap per instance: the last instance is not
            // on the first, so the angle is not the first-to-last span.
            Some(ReadSpacing::Extent(stored))
                if read.count > 1
                    && (stored.get() - 360.0).abs() <= FULL_TURN_TOLERANCE_DEGREES =>
            {
                // The fit has no field for the angle that makes it a whole
                // turn. The option keeps the parameter bound to the pattern.
                let turn = self.held("Angle", angle(stored.get())?);
                let key = match self.member {
                    None => cadmpeg_ir::codec_name!("fcstd:Angle"),
                    Some(member) => CodecName::new(
                        &cadmpeg_ir::codec_id!("fcstd"),
                        &format!("{}.Angle", member.name),
                    )?,
                };
                self.native_options.insert(key, NativeOption::Angle(turn));
                Spacing::Fit {
                    count: Some(self.dimension("Occurrences", read.count, f64::from(read.count))),
                }
            }
            spacing => self.spacing(spacing.as_ref(), read.count, ("Angle", ""), angle)?,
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

    /// The spacing of a run whose properties end with `suffix`. `extent` names
    /// the one that holds the whole extent.
    fn spacing<Q: Clone>(
        &mut self,
        read: Option<&ReadSpacing>,
        count: u32,
        (extent, suffix): (&str, &str),
        value: impl Fn(f64) -> Option<Q>,
    ) -> Option<Spacing<Q>> {
        let stated = |layout: &Self| {
            let name = format!("Occurrences{suffix}");
            Some(layout.dimension(&name, count, f64::from(count)))
        };
        let gap = |layout: &Self, stored: f64| {
            Some(layout.held(&format!("Offset{suffix}"), value(stored)?))
        };
        Some(match read {
            None => {
                self.unstated = true;
                Spacing::Span {
                    count: stated(self),
                    span: None,
                }
            }
            Some(ReadSpacing::Extent(stored)) => Spacing::Span {
                count: stated(self),
                span: Some(self.held(&format!("{extent}{suffix}"), value(stored.get())?)),
            },
            Some(ReadSpacing::Gaps(gaps)) if gaps.is_even() => Spacing::Pitch {
                count: stated(self),
                pitch: Some(gap(self, gaps.offset.get())?),
            },
            Some(ReadSpacing::Gaps(gaps)) => {
                let offset = gap(self, gaps.offset.get())?;
                Spacing::List(
                    (0..usize::try_from(count).ok()?.checked_sub(1)?)
                        .map(|index| {
                            Some(Some(match gaps.stored(index) {
                                Some(stored) => Dimension::Literal(value(stored.get())?),
                                None => offset.clone(),
                            }))
                        })
                        .collect::<Option<Vec<_>>>()?,
                )
            }
        })
    }

    /// The object whose properties hold the values, as its parameters are
    /// indexed.
    fn holder(&self) -> &FeatureId {
        self.member
            .map_or(self.stating.feature, |member| &member.feature)
    }

    /// The parameter `name` of the object, where it holds a number.
    fn parameter(&self, name: &str) -> Option<&DesignParameter> {
        self.stating
            .context
            .parameters
            .get(&(self.holder(), name))?
            .first()
            .copied()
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
        let parameters = self.stating.context.parameters;
        super::dimension(self.holder(), parameters, name, value, number)
    }

    fn after(&self, reversed: bool, suffix: &str) -> Vec<PostStep> {
        if !reversed {
            return Vec::new();
        }
        let name = format!("Reversed{suffix}");
        let parameters = self.stating.context.parameters;
        let flag = super::flag(self.holder(), parameters, &name, true);
        vec![PostStep::Flip(flag)]
    }

    fn reference(&self, reference: &ReadReference) -> Vec<ConstructionInput> {
        match reference {
            ReadReference::Vector => Vec::new(),
            ReadReference::Link(selection) => vec![self.input(selection.as_ref())],
        }
    }

    fn input(&self, selection: Option<&ReadSelection>) -> ConstructionInput {
        let mut selection = match selection {
            Some(read) => self.stating.ordered_selection(read),
            None => unread(None, &self.stating.anchor),
        };
        if self.member.is_some() {
            selection.native = None;
        }
        ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        }
    }
}
