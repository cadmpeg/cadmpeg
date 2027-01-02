// SPDX-License-Identifier: Apache-2.0
//! Patterns stated from the records their properties stored.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    AnyConstruction, InputRole, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, Locus,
    MirrorLayout, PatternLayout, PatternRun, RunSides, ScaleLayout, Spacing,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection};

use crate::design::operand::ReadSelection;
use crate::design::pattern::{
    ReadLayout, ReadLinear, ReadMember, ReadPattern, ReadPolar, ReadReference, ReadSeeds,
    ReadSpacing, ReadStage,
};

use super::{
    along_line, kinds, pick, unread, Angle, AxisValue, Construction, ConstructionInput, Dimension,
    FeatureId, FeatureOperation, FinitePoint3, FreecadLossCode, InputReference, Length, LossNote,
    Members, PickTarget, Picks, Selection, Stating,
};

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
        ReadSeeds::WholeShape { base, join, .. } => {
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
                join: Some(*join),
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
        ReadLayout::Path(path) => PatternLayout::Path {
            path: Selection::new(
                Anchor::Current,
                Picks::Named(
                    Members::new(vec![pick(PickTarget::Sketch(path.path.clone()), None)]).ok()?,
                ),
            ),
            run: PatternRun::new(
                Spacing::Span {
                    count: Some(layout.dimension(
                        path.count_name.unwrap_or("Count"),
                        path.count,
                        f64::from(path.count),
                    )),
                    span: Some(Dimension::Literal(path.span)),
                },
                Some(RunSides::One),
            ),
            orientation: Some(InstanceOrientation::Fixed),
        },
    };
    let Layout {
        unstated,
        native_options,
        ..
    } = layout;
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Pattern(Box::new(Pattern {
        native_options,
        ..Pattern::new(seeds, stated, PatternInstances::Implicit(Vec::new()))
    }));
    Some((operation, unstated))
}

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
        Some(Selection::new(
            at.clone(),
            Picks::Named(Members::new(picks).ok()?),
        ))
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

enum Center {
    Centroid(OrderedSelection),
    Placement(Option<FeatureId>),
}

struct Layout<'a, 'c> {
    stating: &'a Stating<'c>,
    member: Option<&'a ReadMember>,
    center: Center,
    dropped: &'a mut Vec<&'static str>,
    unstated: bool,
    native_options: NativeOptions,
}

impl Layout<'_, '_> {
    fn stage(&mut self, stage: &ReadStage) -> Option<CompositeStage> {
        Some(match stage {
            ReadStage::Linear(read) => CompositeStage::Linear(self.linear(read, None)?),
            ReadStage::Grid(grid) => {
                let [first, second] = &**grid;
                CompositeStage::Linear(self.linear(first, Some(second))?)
            }
            ReadStage::Polar(read) => CompositeStage::Circular(self.polar(read)?),
            ReadStage::Mirror { reference, plane } => {
                CompositeStage::Mirror(MirrorLayout::new(self.stating.mirror_plane(
                    self.selection(Some(reference)),
                    plane.map(|(origin, normal)| super::plane(origin, normal)),
                )))
            }
            ReadStage::Scale { factor, count } => CompositeStage::Scale(ScaleLayout {
                factor: Some(self.dimension("Factor", *factor, factor.get())),
                count: Some(self.dimension("Occurrences", *count, f64::from(*count))),
                ..ScaleLayout::new(Locus::Point(Box::new(self.scale_center())))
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
            ..ConstructionInput::new()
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

    fn linear(&mut self, first: &ReadLinear, second: Option<&ReadLinear>) -> Option<LinearLayout> {
        let first = self.linear_run(first, "")?;
        let second = match second {
            Some(second) => Some(self.linear_run(second, "2")?),
            None => None,
        };
        Some(LinearLayout::repeating(first, second))
    }

    fn linear_run(&mut self, read: &ReadLinear, suffix: &str) -> Option<LinearRun> {
        if read.direction.is_none() {
            self.dropped.push("pattern direction");
        }
        let mut direction = Construction::<kinds::Direction>::new(
            self.reference(&read.reference, Relation::Parallel),
            read.direction,
        );
        if read.reversed {
            direction = direction.flipped(self.reversal(suffix));
        } else {
            direction.after = self.unreversed(suffix);
        }
        let spacing = self.spacing(
            read.spacing.as_ref(),
            read.count,
            read.count_name,
            read.offset_name,
            ("Length", suffix),
            |millimetres| {
                let length = Length::new(millimetres)?;
                Some((length, length.get()))
            },
        )?;
        Some(LinearRun {
            direction,
            run: PatternRun::new(spacing, Some(RunSides::One)),
        })
    }

    fn polar(&mut self, read: &ReadPolar) -> Option<CircularLayout> {
        let spacing = self.spacing(
            read.spacing.as_ref(),
            read.count,
            read.count_name,
            Some("Offset"),
            ("Angle", ""),
            |degrees| {
                let angle = Angle::new(degrees.to_radians())?;
                Some((angle, angle.get()))
            },
        )?;
        let mut axis = Construction::<kinds::Axis>::new(
            self.reference(&read.reference, Relation::Coincident),
            Some(AxisValue {
                origin: read.origin,
                direction: read.direction,
            }),
        );
        if read.reversed {
            axis = axis.flipped(self.reversal(""));
        } else {
            axis.after = self.unreversed("");
        }
        Some(CircularLayout {
            orientation: Some(InstanceOrientation::Follow),
            ..CircularLayout::new(axis, PatternRun::new(spacing, Some(RunSides::One)))
        })
    }

    fn spacing<Q: Clone>(
        &mut self,
        read: Option<&ReadSpacing>,
        count: u32,
        count_name: Option<&'static str>,
        offset_name: Option<&'static str>,
        (extent, suffix): (&str, &str),
        value: impl Fn(f64) -> Option<(Q, f64)>,
    ) -> Option<Spacing<Q>> {
        let stated = |layout: &Self| {
            let name = count_name.map_or_else(|| format!("Occurrences{suffix}"), str::to_owned);
            Some(layout.dimension(&name, count, f64::from(count)))
        };
        let gap = |layout: &Self, stored: f64| {
            let (val, number) = value(stored)?;
            Some(match offset_name {
                Some(name) => layout.dimension(name, val, number),
                None => Dimension::Literal(val),
            })
        };
        Some(match read {
            None => {
                self.unstated = true;
                Spacing::Span {
                    count: stated(self),
                    span: None,
                }
            }
            Some(ReadSpacing::Fit) => Spacing::Fit {
                count: stated(self),
            },
            Some(ReadSpacing::Extent(stored)) => {
                let (converted, number) = value(stored.get())?;
                Spacing::Span {
                    count: stated(self),
                    span: Some(self.dimension(&format!("{extent}{suffix}"), converted, number)),
                }
            }
            Some(ReadSpacing::Gaps(gaps)) if gaps.is_even() => Spacing::Pitch {
                count: stated(self),
                pitch: Some(gap(self, gaps.offset.get())?),
            },
            Some(ReadSpacing::Gaps(gaps)) => {
                let name = count_name.map_or_else(|| format!("Occurrences{suffix}"), str::to_owned);
                let number = self.dimension(&name, i64::from(count), f64::from(count));
                if matches!(number, Dimension::Parameter(_)) {
                    self.native_options
                        .insert(self.option_key(&name)?, NativeOption::Integer(number));
                }
                let offset = gap(self, gaps.offset.get())?;
                Spacing::List(
                    (0..usize::try_from(count).ok()?.checked_sub(1)?)
                        .map(|index| {
                            Some(Some(match gaps.stored(index) {
                                Some(stored) => Dimension::Literal(value(stored.get())?.0),
                                None => offset.clone(),
                            }))
                        })
                        .collect::<Option<Vec<_>>>()?,
                )
            }
        })
    }

    fn holder(&self) -> &FeatureId {
        self.member
            .map_or(self.stating.feature, |member| &member.feature)
    }

    fn option_key(&self, name: &str) -> Option<CodecName> {
        let codec = cadmpeg_core::codec_id!("fcstd");
        match self.member {
            None => CodecName::new(&codec, name),
            Some(member) => CodecName::new(&codec, &format!("{}.{name}", member.name)),
        }
    }

    fn dimension<Q>(&self, name: &str, value: Q, number: f64) -> Dimension<Q> {
        let parameters = self.stating.context.parameters;
        super::dimension(self.holder(), parameters, name, value, number)
    }

    fn unreversed(&self, suffix: &str) -> Vec<PostStep> {
        let name = format!("Reversed{suffix}");
        let parameters = self.stating.context.parameters;
        match super::flag(self.holder(), parameters, &name, false) {
            Dimension::Literal(_) => Vec::new(),
            bound => vec![PostStep::Flip(bound)],
        }
    }

    fn reversal(&self, suffix: &str) -> Dimension<bool> {
        let name = format!("Reversed{suffix}");
        let parameters = self.stating.context.parameters;
        super::flag(self.holder(), parameters, &name, true)
    }

    fn reference(&self, reference: &ReadReference, relation: Relation) -> Vec<ConstructionInput> {
        match reference {
            ReadReference::Vector => Vec::new(),
            ReadReference::Link(selection) => {
                let mut input = self.input(selection.as_ref());
                if let Some(selection) = selection {
                    along_line(&mut input, selection, relation);
                }
                vec![input]
            }
        }
    }

    fn selection(&self, read: Option<&ReadSelection>) -> OrderedSelection {
        let mut selection = match read {
            Some(read) => self.stating.ordered_selection(read),
            None => unread(None, &self.stating.anchor),
        };
        if self.member.is_some() {
            selection.native = None;
        }
        selection
    }

    fn input(&self, selection: Option<&ReadSelection>) -> ConstructionInput {
        ConstructionInput {
            reference: Some(InputReference::Picks(self.selection(selection))),
            ..ConstructionInput::new()
        }
    }
}
