// SPDX-License-Identifier: Apache-2.0
//! The operations of patterns and mirrors.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::convert::truncate_f64_to_u32;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, ConstructionKind,
    CurveValue, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, InstanceIndex, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun, RunSides,
    Spacing,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{NativeOwner, OrderedSelection, PickTarget, Picked};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::super::names::Copies;
use super::sizes::{ANGLE, LENGTH};
use super::{
    datum, picks, Reader, PATTERN_ANGLE, PATTERN_AXIS, PATTERN_COUNT, PATTERN_SEEDS,
    PATTERN_SPACING,
};
use crate::carchive::reader::{
    PatternBodyCarrier, TablePatternData, TablePatternSkipped, TableReference, WalkedEntity,
    WalkedFill,
};
use crate::classification::FeatureClass;
use crate::history::project::pattern::{pattern_form, NativePatternClass};
use crate::records;
use crate::records::classify;
use crate::resolved_features::datums::PlaneFrame;
use crate::resolved_features::hops;
use crate::resolved_features::patterns::{PatternDirection, PatternOperands};
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::walked_patterns::{walked_circular, EPS_FULL_TURN_RAD};
use crate::sole::sole;
use crate::stored::millimetres;

mod copies;
mod sketch;

fn wrapped_seed(list: &[u32], source: u32, copies: Copies) -> Option<u32> {
    let copy = hops::split_wrapped(list)
        .filter(|copy| copy.producer == source && copies.codes().contains(&copy.code))?;
    let &[_, producer, _, 0, ..] = copy.inner else {
        return None;
    };
    (producer != source).then_some(producer)
}

fn length(value: f64) -> Option<Length> {
    PositiveLength::new(value).map(Length::from)
}

const CIRCULAR_STEP: &str = "D2";
const CIRCULAR_ARMS: [[&str; 2]; 2] = [["D1", CIRCULAR_STEP], ["D4", "D5"]];
const CIRCULAR_TURNS: [&str; 2] = ["D3", "D6"];

pub(super) fn count(value: f64) -> Option<u32> {
    truncate_f64_to_u32(value).filter(|count| *count > 0 && f64::from(*count) == value)
}

fn on_segment<K: ConstructionKind>(
    mut construction: Construction<K>,
    relation: Relation,
    (start, end): (FinitePoint3, FinitePoint3),
    reversed: Option<bool>,
) -> Construction<K> {
    let line = Construction::<kinds::Curve>::new(
        std::mem::take(&mut construction.inputs),
        Some(CurveValue::Segment { start, end }),
    );
    construction.inputs = vec![ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation,
        }),
        reference: Some(InputReference::Built(Box::new(AnyConstruction::Curve(
            line,
        )))),
        reversed,
        ..ConstructionInput::new()
    }];
    construction
}

impl Reader<'_> {
    fn placed<K: ConstructionKind>(
        &mut self,
        operand: &'static str,
        value: Option<K::Value>,
    ) -> Construction<K> {
        let mut construction = self.unread_construction(operand);
        construction.resolved = value;
        construction
    }

    fn count(&mut self, name: &str) -> Option<Dimension<u32>> {
        let count = self.named_size(name, &ValueKind::Integer, count);
        if count.is_none() {
            self.unread(PATTERN_COUNT);
        }
        count
    }

    fn pitch(&mut self, count: &str, pitch: &str) -> Spacing<Length> {
        let count = self.count(count);
        let pitch = self.named_size(pitch, &LENGTH, length);
        if pitch.is_none() {
            self.unread("the spacing of a pattern");
        }
        Spacing::Pitch { count, pitch }
    }

    fn seeds(&mut self, operands: &PatternOperands<'_>) -> OrderedSelection {
        let context = self.context;
        let current = self.feature.id.clone();
        let result = |record: &records::Feature| {
            let feature = context.features.get(&record.id)?;
            context
                .precedes(feature, &current)
                .then(|| Picked::new(PickTarget::FeatureResult(feature.clone())))
        };
        let lane_seeds = context
            .read
            .seeds(self.record)
            .filter(|(_, list)| !list.seeds.is_empty());
        let seeds = if let Some((lane, list)) = lane_seeds {
            if let Some(sources) = self.record.properties.get("Seeds") {
                let stated = sources
                    .split(',')
                    .map(str::trim)
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok();
                let selected = list
                    .seeds
                    .iter()
                    .map(|name| {
                        context
                            .read
                            .record_of_name(name.as_deref()?)?
                            .source_value()
                    })
                    .collect::<Option<Vec<_>>>();
                if !matches!((stated, selected), (Some(stated), Some(selected)) if stated == selected)
                {
                    self.configuration_conflict();
                }
            }
            let seeds = list.seeds.iter().enumerate().map(|(slot, name)| {
                let seed = name
                    .as_deref()
                    .and_then(|name| result(context.read.record_of_name(name)?));
                seed.or_else(|| native_seed(&lane.id, list.at, slot, name.as_deref()))
            });
            picks::named(seeds)
        } else if let Some(sources) = self.record.properties.get("Seeds") {
            let seeds = sources.split(',').map(str::trim).map(|source| {
                let id = source.parse().ok();
                if let Some(record) = id.and_then(|id| context.read.record_beside(self.record, id))
                {
                    if let Some(pick) = result(record) {
                        return Some(pick);
                    }
                    if let Some(feature) = context
                        .features
                        .get(&record.id)
                        .filter(|feature| *feature != &self.feature.id)
                    {
                        return picks::text(source, Some(NativeOwner::Feature(feature.clone())));
                    }
                }
                picks::text(source, None)
            });
            picks::named(seeds)
        } else if !operands.seeds.is_empty() {
            picks::named(operands.seeds.iter().map(|seed| result(seed)))
        } else if let Some((faces, partly)) = self.copy_face_seeds() {
            self.out.face_named_seeds.push(self.feature.id.clone());
            if partly {
                self.out.partly_named_seeds.push(self.feature.id.clone());
            }
            picks::named(faces.into_iter().map(Some))
        } else if operands.copied_seeds.is_empty() {
            None
        } else {
            let copied = picks::named(operands.copied_seeds.iter().map(|seed| result(seed)));
            if copied.is_some() {
                self.out.copied_seeds.push(self.feature.id.clone());
            }
            copied
        };
        match seeds {
            Some(picks) => self.selection(picks),
            None => self.unread_picks(PATTERN_SEEDS),
        }
    }

    fn copy_face_seeds(&self) -> Option<(Vec<Picked>, bool)> {
        let source = self.record.source_value()?;
        let copies = Copies::of(self.record).filter(|copies| copies.of_features())?;
        let current = &self.feature.id;
        let mut producers = Vec::new();
        for identity in self.context.names.wrapped() {
            let Some(producer) = wrapped_seed(&identity.values, source, copies) else {
                continue;
            };
            if !producers.contains(&producer) {
                producers.push(producer);
            }
        }
        let mut partly = false;
        let mut seeds = Vec::new();
        for producer in producers {
            let named = self
                .context
                .names
                .producer_feature(producer)
                .cloned()
                .filter(|feature| self.context.precedes(feature, current));
            match named {
                Some(feature) => seeds.push(Picked::new(PickTarget::FeatureResult(feature))),
                None => partly = true,
            }
        }
        (!seeds.is_empty()).then_some((seeds, partly))
    }

    fn direction_edge(&mut self, directions: usize, index: usize) -> Option<OrderedSelection> {
        let stored = self.context.read.edges(self.record);
        let edge = match stored.filter(|stored| stored.edges.len() == directions) {
            Some(stored) => self.bounded(stored.edges.get(index)?)?,
            None => {
                let lines = self.context.read.listed(self.record, ExactProfiles::lines);
                if lines.len() != directions {
                    return None;
                }
                self.sketch_line(lines.get(index)?)?
            }
        };
        let picks = picks::named(std::iter::once(Some(edge)))?;
        Some(self.selection(picks))
    }

    fn direction_face(&mut self, index: usize) -> Option<Construction<kinds::Direction>> {
        let (_, list) = self.context.read.seeds(self.record)?;
        let face = list.directions.get(index)?.as_ref()?;
        let names = matches!(
            face,
            WalkedEntity::Face(_) | WalkedEntity::Datum(_) | WalkedEntity::Axis(_)
        );
        if !names {
            return None;
        }
        let picks = picks::named(std::iter::once(self.entity(face)))?;
        Some(picks::whole_through(
            Relation::Parallel,
            self.selection(picks),
        ))
    }

    fn linear_run(
        &mut self,
        directions: &[PatternDirection],
        index: usize,
        count: &str,
        pitch: &str,
    ) -> LinearRun {
        let walked = self
            .context
            .read
            .seeds(self.record)
            .and_then(|(_, list)| list.reverse);
        let direction = match directions {
            [_] | [_, _] => directions.get(index).copied(),
            _ => None,
        };
        let reversed =
            direction.and_then(|direction| walked.map(|flags| flags[index]).or(direction.reversed));
        let resolved = direction.map(|direction| direction.line);
        let edge = self.direction_edge(directions.len(), index);
        let face = match edge {
            Some(_) => None,
            None => self.direction_face(index),
        };
        let segment = direction
            .and_then(|direction| direction.segment)
            .filter(|_| face.is_none());
        let mut construction: Construction<kinds::Direction> =
            match edge.map(picks::construction).or(face) {
                Some(mut construction) => {
                    construction.resolved = resolved;
                    construction
                }
                None => self.placed("the direction references of a linear pattern", resolved),
            };
        if let Some(segment) = segment {
            construction = on_segment(
                construction,
                Relation::Parallel,
                segment,
                reversed.map(|_| false),
            );
        }
        if reversed == Some(true) {
            construction = construction.flipped(Dimension::Literal(true));
        }
        LinearRun {
            direction: construction,
            run: PatternRun::new(self.pitch(count, pitch), reversed.map(|_| RunSides::One)),
        }
    }

    fn linear(&mut self, operands: &PatternOperands<'_>) -> PatternLayout {
        let parameters = &self.record.parameters;
        // The dimensions can have names of their own, which their kinds tell apart.
        let record = self.record;
        // A value without a unit is a count.
        let renamed = |count: bool| {
            let names = record.parameters.keys().map(NonBlankString::as_str);
            let names = names.filter(|name| !["D1", "D2", "D3", "D4"].contains(name));
            let kinds = |name: &&str| {
                let whole = self.holds(name, &ValueKind::Integer);
                whole == count && (whole || self.holds(name, &LENGTH))
            };
            crate::sole::sole(names.filter(kinds))
        };
        let renamed = renamed(true).zip(renamed(false));
        let renamed =
            renamed.filter(|_| !parameters.contains_key("D1") && !parameters.contains_key("D3"));
        let [count, pitch] = match operands.run {
            _ if parameters.contains_key("Count") || parameters.contains_key("Spacing") => {
                ["Count", "Spacing"]
            }
            _ if renamed.is_some() => renamed.map_or(["D1", "D3"], |(count, pitch)| [count, pitch]),
            Some(typed) if !parameters.contains_key("D1") || !parameters.contains_key("D3") => {
                [typed.count.0, typed.spacing.0]
            }
            _ => ["D1", "D3"],
        };
        let second = parameters.contains_key("D2")
            || parameters.contains_key("D4")
            || operands.directions.len() == 2;
        let lines = if operands.directions.is_empty() {
            self.context.read.listed(self.record, ExactProfiles::lines)
        } else {
            &[]
        };
        let held = lines.iter().map(PatternDirection::of_line).collect();
        let directions = match held {
            Some(held) if lines.len() == if second { 2 } else { 1 } => held,
            _ => operands.directions.clone(),
        };
        let first = self.linear_run(&directions, 0, count, pitch);
        let second = second.then(|| self.linear_run(&directions, 1, "D2", "D4"));
        let unsided = |run: &LinearRun| run.direction.resolved.is_some() && run.run.sides.is_none();
        if unsided(&first) || second.as_ref().is_some_and(unsided) {
            self.unread("the sense of a direction of a linear pattern");
        }
        PatternLayout::Linear(LinearLayout {
            second,
            ..LinearLayout::new(first)
        })
    }

    /// An angle of a full turn is the total that the count divides, and a `D2`
    /// angle is the step between neighbours. The stored files do not settle
    /// what another angle spaces (`sldprt-open-items.md` EV-39), so its
    /// spacing is native, with the angle and the count kept as native options
    /// under their dimension names.
    fn circular(
        &mut self,
        operands: &PatternOperands<'_>,
        options: &mut NativeOptions,
    ) -> PatternLayout {
        let walked = self.context.read.seeds(self.record).and_then(|(lane, _)| {
            walked_circular(
                self.context.read.objects.witnessed.patterns,
                &lane.id,
                &self.record.name,
                |name| self.record.parameters.contains_key(name),
            )
        });
        let segment = walked.as_ref().and_then(|walked| walked.segment);
        let axis = walked
            .as_ref()
            .and_then(|walked| walked.axis)
            .map(|(origin, direction)| AxisValue { origin, direction })
            .or_else(|| sole(&operands.axes).cloned());
        let unstated = axis.is_none();
        let (axis, segment) = match axis {
            Some(stored) if self.copies_contradict(&stored) => {
                options.extend(stored_axis(&stored));
                match self
                    .copy_groups()
                    .and_then(|groups| groups.placed_axis(&stored))
                {
                    Some(placed) => {
                        self.out.placed_axes.push(self.feature.id.clone());
                        (Some(placed), None)
                    }
                    None => {
                        self.out.contradicted_axes.push(self.feature.id.clone());
                        (None, None)
                    }
                }
            }
            axis => (axis, segment),
        };
        let reference = self
            .context
            .read
            .seeds(self.record)
            .and_then(|(lane, list)| {
                let at = list.axis_reference?;
                list.axis?;
                let entity = list.axis_entity.as_ref();
                let named = entity.and_then(|entity| self.entity(entity)).or_else(|| {
                    match self.context.read.listed(self.record, ExactProfiles::lines) {
                        [line] => self.sketch_line(line),
                        _ => None,
                    }
                });
                let face = named.is_some() && matches!(entity, Some(WalkedEntity::Face(_)));
                let picked = match named {
                    Some(picked) => picked,
                    None => picks::text(&format!("{}@pattern-axis:{at}", lane.id), None)?,
                };
                Some((picks::named(std::iter::once(Some(picked)))?, face))
            });
        let axis = match axis {
            None if unstated && reference.is_none() => {
                let placed = self.copy_groups().and_then(|groups| groups.unstated_axis());
                if placed.is_some() {
                    self.out.unstated_axes.push(self.feature.id.clone());
                }
                placed
            }
            axis => axis,
        };
        let axis = if let Some((reference, face)) = reference {
            let reference = self.selection(reference);
            let mut construction = picks::whole_through(
                if face {
                    Relation::AxisOf
                } else {
                    Relation::Coincident
                },
                reference,
            );
            construction.resolved = axis;
            construction
        } else {
            if axis.is_none() {
                self.unread(PATTERN_AXIS);
            }
            self.placed("the axis reference of a circular pattern", axis)
        };
        let axis = match segment {
            Some(segment) => on_segment(axis, Relation::Coincident, segment, Some(false)),
            None => axis,
        };
        if let Some(angular) = self.circular_arms() {
            options.extend(self.arm_turns());
            return PatternLayout::Circular(CircularLayout::new(axis, angular));
        }
        let dimensions = self.dimensions();
        let held = |holds: &dyn Fn(&str) -> bool| {
            sole(dimensions.iter().copied().filter(|name| holds(name)))
        };
        let angle = held(&|name| self.holds(name, &ANGLE));
        let count = held(&|name| {
            self.holds(name, &ValueKind::Integer)
                && self.value(name, &ValueKind::Integer, count).is_some()
        })
        .or_else(|| held(&|name| Some(name) != angle))
        .unwrap_or_default();
        let turn = angle.and_then(|name| self.value(name, &ANGLE, Angle::new)?.0);
        let spacing = if turn.is_some_and(|turn| (turn.get() - TAU).abs() <= EPS_FULL_TURN_RAD) {
            Spacing::Span {
                count: self.count(count),
                span: angle.and_then(|name| self.named_size(name, &ANGLE, Angle::new)),
            }
        } else if angle == Some(CIRCULAR_STEP) {
            let count = self.count(count);
            let pitch = self.named_size(CIRCULAR_STEP, &ANGLE, Angle::new);
            if pitch.is_none() {
                self.unread(PATTERN_ANGLE);
            }
            Spacing::Pitch { count, pitch }
        } else if turn.is_some_and(|turn| turn.get() > 0.0)
            && self
                .value(count, &ValueKind::Integer, self::count)
                .and_then(|value| value.0)
                == Some(2)
        {
            Spacing::Pitch {
                count: self.count(count),
                pitch: angle.and_then(|name| self.named_size(name, &ANGLE, Angle::new)),
            }
        } else {
            let count = self
                .named_size(count, &ValueKind::Integer, |value| {
                    self::count(value).map(i64::from)
                })
                .map(|dimension| (count, NativeOption::Integer(dimension)));
            if count.is_none() {
                self.unread(PATTERN_COUNT);
            }
            let angle = angle.and_then(|name| {
                let dimension = self.named_size(name, &ANGLE, Angle::new)?;
                Some((name, NativeOption::Angle(dimension)))
            });
            if angle.is_none() {
                self.unread(PATTERN_ANGLE);
            }
            options.extend(count.into_iter().chain(angle).filter_map(|(name, option)| {
                Some((
                    CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name)?,
                    option,
                ))
            }));
            self.unread(PATTERN_SPACING);
            Spacing::Native(cadmpeg_core::nonblank_literal!("sldprt:circular_angle"))
        };
        PatternLayout::Circular(CircularLayout::new(axis, PatternRun::new(spacing, None)))
    }

    fn circular_arms(&mut self) -> Option<PatternRun<Angle>> {
        let states = CIRCULAR_ARMS.iter().all(|[number, step]| {
            let number = self.value(number, &ValueKind::Integer, count);
            let step = self.value(step, &ANGLE, Angle::new);
            number.is_some_and(|value| value.0.is_some())
                && step.is_some_and(|value| value.0.is_some())
        });
        if !states || self.shows_total_only() {
            return None;
        }
        let [first, second] = CIRCULAR_ARMS.map(|[number, step]| Spacing::Pitch {
            count: self.count(number),
            pitch: self.named_size(step, &ANGLE, Angle::new),
        });
        Some(PatternRun::new(
            first,
            Some(RunSides::Reverse(Box::new(second))),
        ))
    }

    /// Whether the history shows the total angle of a pattern of one direction and no angle between
    /// neighbours, and the one that the object holds does not give that total. The object
    /// then keeps a former angle, and the total is read as that of a pattern that holds no angle.
    fn shows_total_only(&self) -> bool {
        let [[number, step], [second, _]] = CIRCULAR_ARMS;
        let shown = &self.record.parameters;
        let read = || {
            let whole = self.value(CIRCULAR_TURNS[0], &ANGLE, Angle::new)?.0?;
            let step = self.value(step, &ANGLE, Angle::new)?.0?;
            let count = |name| self.value(name, &ValueKind::Integer, count)?.0;
            let counts = [count(number)?, count(second)?];
            Some(is_former_step(whole.get(), step.get(), counts))
        };
        shown.contains_key(CIRCULAR_TURNS[0])
            && !shown.contains_key(step)
            && read().unwrap_or(false)
    }

    fn arm_turns(&mut self) -> Vec<(CodecName, NativeOption)> {
        let names = [
            cadmpeg_ir::codec_name!("sldprt:total_angle"),
            cadmpeg_ir::codec_name!("sldprt:second_total_angle"),
        ];
        let arms = CIRCULAR_ARMS.iter().zip(CIRCULAR_TURNS).zip(names);
        let turns = arms.filter_map(|(([number, step], turn), name)| {
            let instances = self.value(number, &ValueKind::Integer, count)?.0?;
            let step = self.value(step, &ANGLE, Angle::new)?.0?;
            let whole = self.value(turn, &ANGLE, Angle::new)?.0?;
            let product = f64::from(instances) * step.get();
            ((whole.get() - product).abs() <= EPS_FULL_TURN_RAD).then_some((turn, name))
        });
        let turns = turns.collect::<Vec<_>>().into_iter();
        let turns = turns.filter_map(|(turn, name)| {
            let angle = self.named_size(turn, &ANGLE, Angle::new)?;
            Some((name, NativeOption::Angle(angle)))
        });
        turns.collect()
    }

    fn copy_groups(&self) -> Option<copies::Groups<'_>> {
        Some(copies::Groups::new(
            self.record.source_value()?,
            self.context.names.wrapped(),
            self.context.names.identities(),
            self.context.faces,
            self.context.surfaces,
        ))
    }

    fn copies_contradict(&self, axis: &AxisValue) -> bool {
        let moves = self
            .context
            .read
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .any(|record| {
                matches!(
                    classify(record),
                    Some(FeatureClass::MoveBody | FeatureClass::MoveFace)
                )
            });
        !moves
            && self
                .copy_groups()
                .is_some_and(|groups| groups.contradicted(axis))
    }

    fn along(&mut self, operands: &PatternOperands<'_>) -> PatternLayout {
        let path = sole(&operands.paths)
            .copied()
            .and_then(|path| self.sketch(&path.id))
            .unwrap_or_else(|| self.unread_picks("the path of a pattern"));
        PatternLayout::Path {
            path,
            run: PatternRun::new(self.pitch("D1", "D3"), None),
            orientation: None,
        }
    }

    fn walked_mirror_plane(&self) -> Option<&records::Feature> {
        let (_, list) = self.context.read.seeds(self.record)?;
        let source = list.mirror_plane?;
        sole(
            self.context
                .read
                .histories
                .iter()
                .filter(|history| history.id == self.record.parent)
                .flat_map(|history| &history.features)
                .filter(|record| {
                    record.source_value() == Some(source)
                        && classify(record) == Some(FeatureClass::ReferencePlane)
                }),
        )
    }

    fn mirror(&mut self, operands: &PatternOperands<'_>) -> PatternLayout {
        let frame = sole(&operands.planes).copied();
        let walked = self.context.read.named(self.record, ExactProfiles::mirror);
        let resolved = frame
            .or_else(|| stored_plane_frame(walked?.stored_plane?))
            .and_then(|frame| datum::plane_value(frame, &self.context.read.tolerances));
        let datum = sole(&operands.plane_sources)
            .copied()
            .or_else(|| self.walked_mirror_plane())
            .and_then(|record| self.context.features.get(&record.id))
            .filter(|feature| self.context.precedes(feature, &self.feature.id))
            .cloned()
            .and_then(|datum| {
                picks::named(std::iter::once(Some(Picked::new(
                    PickTarget::FeatureResult(datum),
                ))))
            });
        let faces = self.context.read.faces(self.record);
        let face = match &faces[..] {
            [face] if datum.is_none() || frame.is_none() => self.faces([face]),
            _ => None,
        };
        let plane = match (datum, face) {
            (_, Some(face)) => {
                let mut plane = picks::coincident(face);
                plane.resolved = resolved;
                plane
            }
            (Some(datum), None) => {
                let selection = self.selection(datum);
                let mut plane = picks::coincident(selection);
                plane.resolved = resolved;
                plane
            }
            (None, None) => {
                let walked = walked.and_then(|mirror| self.entity(&mirror.plane));
                match picks::named(std::iter::once(walked)) {
                    Some(walked) => {
                        let mut plane = picks::coincident(self.selection(walked));
                        plane.resolved = resolved;
                        plane
                    }
                    None => {
                        let references = self.context.read.mirror_plane_references(self.record);
                        let inputs = datum::inline_plane(self, references.unwrap_or_default());
                        if inputs.is_empty() {
                            self.placed("the plane of a mirror", resolved)
                        } else {
                            Construction::new(inputs, resolved)
                        }
                    }
                }
            }
        };
        PatternLayout::Mirror(MirrorLayout::new(plane))
    }

    fn walked_coordinate_system(&self, source: u32) -> Option<&records::Feature> {
        sole(
            self.context
                .read
                .histories
                .iter()
                .filter(|history| history.id == self.record.parent)
                .flat_map(|history| &history.features)
                .filter(|record| {
                    record.source_value() == Some(source)
                        && classify(record) == Some(FeatureClass::CoordinateSystem)
                }),
        )
    }

    fn read_table_pattern(
        &mut self,
        native_options: &mut NativeOptions,
        instances: &mut Vec<InstanceOverride>,
    ) {
        let table = self
            .context
            .read
            .seeds(self.record)
            .and_then(|(_, list)| list.table_pattern.clone());
        if let Some(table) = table {
            self.table_pattern_options(&table, native_options, instances);
        } else {
            self.table_pattern_unread("the coordinates of a table-driven pattern");
            self.table_pattern_unread("the coordinate system of a table-driven pattern");
            self.table_pattern_unread("the reference point of a table-driven pattern");
        }
    }

    fn table_reference(&self, table: &TablePatternData) -> Option<Picked> {
        let TableReference::SketchPoint { sketch, slot } = table.reference else {
            return None;
        };
        let (record, feature) = self.preceding(sketch)?;
        if classify(record) != Some(FeatureClass::Sketch) {
            return None;
        }
        self.table_point(sketch, slot, table.reference_point)
            .or_else(|| {
                picks::text(
                    &format!("sgPointHandle:{slot}"),
                    Some(NativeOwner::Feature(feature.clone())),
                )
            })
    }

    fn table_pattern_options(
        &mut self,
        table: &TablePatternData,
        native_options: &mut NativeOptions,
        instances: &mut Vec<InstanceOverride>,
    ) {
        let option_name = |name: &str| CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name);
        let points = table
            .points
            .iter()
            .map(|&[x, y]| millimetres([x, y, 0.0]).map(NativeOption::Point))
            .collect::<Option<Vec<_>>>()
            .filter(|rows| !rows.is_empty());
        let points_emitted =
            match points.and_then(|rows| Some((option_name("table_pattern_points")?, rows))) {
                Some((key, rows)) => {
                    native_options.insert(key, NativeOption::List(rows));
                    true
                }
                None => {
                    self.table_pattern_unread("the coordinates of a table-driven pattern");
                    false
                }
            };

        let csys_bound = table
            .coordinate_system
            .and_then(|source| self.walked_coordinate_system(source))
            .and_then(|record| {
                let feature = self.context.features.get(&record.id)?;
                self.context
                    .precedes(feature, &self.feature.id)
                    .then_some((record.id.clone(), feature.clone()))
            });
        if let Some((csys_record_id, csys_feature)) = csys_bound {
            if let Some((key, picked)) =
                option_name("table_pattern_coordinate_system").zip(picks::named(std::iter::once(
                    Some(Picked::new(PickTarget::FeatureResult(csys_feature))),
                )))
            {
                let selection = self.selection(picked);
                native_options.insert(key, NativeOption::OrderedSelection(selection));
            } else {
                self.table_pattern_unread("the coordinate system of a table-driven pattern");
            }
            let frame = self
                .context
                .read
                .datums
                .frames
                .get(&csys_record_id)
                .and_then(|frame| datum::frame_value(*frame, &self.context.read.tolerances));
            match frame.and_then(|frame| {
                Some((option_name("table_pattern_coordinate_system_frame")?, frame))
            }) {
                Some((key, frame)) => {
                    native_options.insert(key, NativeOption::Frame(frame));
                }
                None => self
                    .table_pattern_unread("the coordinate system frame of a table-driven pattern"),
            }
        } else {
            self.table_pattern_unread("the coordinate system of a table-driven pattern");
        }

        match millimetres(table.reference_point)
            .and_then(|point| Some((option_name("table_pattern_reference_point")?, point)))
        {
            Some((key, point)) => {
                native_options.insert(key, NativeOption::Point(point));
            }
            None => self.table_pattern_unread("the reference point of a table-driven pattern"),
        }

        if table.reference == TableReference::Centroid {
            if let Some(key) = option_name("table_pattern_reference_mode") {
                native_options.insert(key, NativeOption::text("centroid"));
            }
        } else {
            let picked = self.table_reference(table);
            let resolved = matches!(
                picked.as_ref().map(|pick| &pick.target),
                Some(PickTarget::SketchEntity(_))
            );
            if let (Some(key), Some(picks)) = (
                option_name("table_pattern_reference_selection"),
                picks::named(std::iter::once(picked)),
            ) {
                native_options.insert(key, NativeOption::OrderedSelection(self.selection(picks)));
            }
            if !resolved {
                self.table_pattern_unread("the selected reference point of a table-driven pattern");
            }
        }

        match &table.skipped_instances {
            TablePatternSkipped::Rows(rows) => {
                match skipped_table_overrides(rows, table.points.len(), points_emitted) {
                    Some(overrides) => *instances = overrides,
                    None => {
                        self.table_pattern_unread(
                            "the skipped instances of a table-driven pattern",
                        );
                    }
                }
            }
            TablePatternSkipped::Unread => {
                self.table_pattern_unread("the skipped instances of a table-driven pattern");
            }
        }
    }
}

/// The frame of the plane that a body mirror's object states by a point and a normal, in metres. The
/// object states no direction within the plane.
fn stored_plane_frame((point, normal): ([f64; 3], [f64; 3])) -> Option<PlaneFrame> {
    let normal = Vector3::from(normal);
    Some((
        millimetres(point)?.get(),
        normal,
        derive_reference_direction(normal),
    ))
}

fn skipped_table_overrides(
    rows: &[u32],
    row_count: usize,
    points_emitted: bool,
) -> Option<Vec<InstanceOverride>> {
    if rows.is_empty() {
        return Some(Vec::new());
    }
    if !points_emitted {
        return None;
    }
    let max_row = u32::try_from(row_count).ok()?;
    let mut normalized = rows.to_vec();
    normalized.sort_unstable();
    if normalized.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    normalized
        .into_iter()
        .map(|row| {
            if !(1..=max_row).contains(&row) {
                return None;
            }
            let coord = i32::try_from(row).ok()?;
            Some(InstanceOverride {
                index: InstanceIndex(vec![coord]),
                change: InstanceChange::Skipped,
            })
        })
        .collect()
}

fn stored_axis(axis: &AxisValue) -> impl Iterator<Item = (CodecName, NativeOption)> {
    let direction = FiniteVector3::new(*axis.direction.as_raw()).map(NativeOption::Vector);
    [
        Some(("stored_axis_point", NativeOption::Point(axis.origin))),
        direction.map(|direction| ("stored_axis_direction", direction)),
    ]
    .into_iter()
    .flatten()
    .filter_map(|(name, option)| {
        Some((
            CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name)?,
            option,
        ))
    })
}

fn body_options(carrier: &PatternBodyCarrier) -> impl Iterator<Item = (CodecName, NativeOption)> {
    let integer = |value: u32| NativeOption::Integer(Dimension::Literal(i64::from(value)));
    let list = move |values: &[u32]| {
        NativeOption::List(values.iter().map(|&value| integer(value)).collect())
    };
    let end = carrier.end.as_ref();
    [
        Some((
            "body_pattern_helper_byte",
            integer(u32::from(carrier.helper_byte)),
        )),
        end.map(|end| {
            let rows = end
                .rows
                .iter()
                .map(|(key, values)| NativeOption::List(vec![integer(*key), list(values)]));
            ("body_pattern_end_rows", NativeOption::List(rows.collect()))
        }),
        end.map(|end| ("body_pattern_end_body_ids", list(&end.body_ids))),
    ]
    .into_iter()
    .flatten()
    .filter_map(|(name, option)| {
        Some((
            CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name)?,
            option,
        ))
    })
}

fn native_seed(lane: &str, at: usize, slot: usize, name: Option<&str>) -> Option<Picked> {
    let mut text = format!("{lane}@seed-list:{at}:{slot}");
    if let Some(name) = name {
        text.push(':');
        text.push_str(name);
    }
    let mut seed = Picked::new(PickTarget::Native { within: None });
    seed.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(text)?),
    });
    Some(seed)
}

/// A fill pattern: its seeds in rows over the area that its boundary bounds.
/// CADIR has no form for the layout and for a seed that the pattern makes, so the
/// values are native options.
fn filled(mut reader: Reader<'_>, fill: &WalkedFill) -> FeatureOperation {
    let mut native_options = reader
        .kept_dimensions()
        .into_iter()
        .collect::<NativeOptions>();
    let mut keep = |name: &str, option: Option<NativeOption>| {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name);
        native_options.extend(key.zip(option));
    };
    let seeds = match fill.shape {
        Some(shape) => {
            let shape = Dimension::Literal(i64::from(shape));
            keep("seed_shape", Some(NativeOption::Integer(shape)));
            picks::named(std::iter::empty()).map(|none| reader.selection(none))
        }
        None => None,
    };
    let seeds = seeds.unwrap_or_else(|| reader.seeds(&PatternOperands::default()));
    let direction = fill.direction.as_ref();
    let direction = direction.and_then(|direction| reader.entity(direction));
    let line = || reader.sketch_line(fill.line.as_ref()?);
    let direction = picks::named(std::iter::once(direction.or_else(line)));
    let direction = match direction {
        Some(picks) => Some(NativeOption::OrderedSelection(reader.selection(picks))),
        // The sketch does not hold a line that it takes from the model.
        None => fill.line.as_ref().and_then(|line| {
            let [x, y, z] = line.held.direction;
            FiniteVector3::new(Vector3::new(x, y, z)).map(NativeOption::Vector)
        }),
    };
    if direction.is_none() {
        reader.unread("the direction of a fill pattern");
    }
    keep("direction", direction);
    let boundary = fill.boundary.iter();
    let boundary = boundary.map(|bound| reader.entity(bound.as_ref()?));
    let boundary = picks::named(boundary).filter(|_| !fill.boundary.is_empty());
    if boundary.is_none() {
        reader.unread("the boundary of a fill pattern");
    }
    keep(
        "boundary",
        boundary.map(|picks| NativeOption::Selection(reader.selection(picks))),
    );
    let points = fill.points.iter().map(|[x, y, z]| {
        let point = FiniteVector3::new(Vector3::new(*x, *y, *z))?;
        Some(NativeOption::Vector(point))
    });
    keep(
        "instance_offsets_m",
        points.collect::<Option<Vec<_>>>().map(NativeOption::List),
    );
    reader.out.fill_patterns.push(reader.feature.id.clone());
    FeatureOperation::Pattern(Box::new(Pattern {
        native_options,
        ..Pattern::new(
            PatternSeeds::Features {
                features: seeds,
                method: None,
            },
            PatternLayout::Native(cadmpeg_core::nonblank_literal!("sldprt:fill_pattern")),
            PatternInstances::Implicit(Vec::new()),
        )
    }))
}

pub(super) fn read(mut reader: Reader<'_>) -> FeatureOperation {
    let none = PatternOperands::default();
    let mut native_options = NativeOptions::new();
    let mut instances = Vec::new();
    let record = reader.record;
    if let Some(fill) = reader.context.read.fill(record) {
        return filled(reader, fill);
    }
    let operands = reader.context.read.objects.patterns.get(&record.id);
    let operands = operands.unwrap_or(&none);
    let layout = match pattern_form(record) {
        Some(NativePatternClass::Linear) => reader.linear(operands),
        Some(NativePatternClass::Circular) => reader.circular(operands, &mut native_options),
        Some(NativePatternClass::CurveDriven) => reader.along(operands),
        Some(NativePatternClass::Mirror) => reader.mirror(operands),
        None => {
            if record.input_class.as_deref() == Some("moSketchPattern_c") {
                sketch::read(&mut reader, operands, &mut native_options)
            } else {
                reader.unread("the layout of a pattern");
                if record.input_class.as_deref() == Some("moTablePattern_c") {
                    reader.read_table_pattern(&mut native_options, &mut instances);
                }
                PatternLayout::Native(cadmpeg_core::nonblank_literal!("sldprt:pattern"))
            }
        }
    };
    let bodies = reader.context.read.seeds(record).and_then(|(lane, list)| {
        let (at, count) = list.body_sources?;
        let exact = reader.context.read.objects.witnessed.exact_profiles;
        let named = exact.bodies_at(&lane.id, at, count);
        if let Some(bodies) = named.and_then(|named| reader.body_picks(&named)) {
            let stored = format!("{}@body-list:{at}", lane.id);
            return Some(reader.beside(bodies, Some(stored)));
        }
        let bodies = picks::named(
            (0..count).map(|slot| picks::text(&format!("{}@body-list:{at}:{slot}", lane.id), None)),
        )?;
        Some(reader.selection(bodies))
    });
    if let Some(carrier) = reader
        .context
        .read
        .seeds(record)
        .and_then(|(_, list)| list.body_carrier.as_ref())
    {
        native_options.extend(body_options(carrier));
    }
    let seeds = if let Some(bodies) = bodies {
        PatternSeeds::Bodies { bodies, join: None }
    } else if record.input_class.as_deref() == Some("moMirrorSolid_c") {
        PatternSeeds::Bodies {
            bodies: reader
                .walked_bodies()
                .unwrap_or_else(|| reader.unread_picks("the bodies of a mirror")),
            join: None,
        }
    } else {
        PatternSeeds::Features {
            features: reader.seeds(operands),
            method: None,
        }
    };
    FeatureOperation::Pattern(Box::new(Pattern {
        native_options,
        ..Pattern::new(seeds, layout, PatternInstances::Implicit(instances))
    }))
}

/// Whether the angle `step` between neighbours is not that of a pattern of one direction with the
/// total angle `whole`, in radians. `counts` are those of the two directions with the seed.
fn is_former_step(whole: f64, step: f64, counts: [u32; 2]) -> bool {
    let [first, second] = counts;
    second == 1 && (whole - f64::from(first) * step).abs() > EPS_FULL_TURN_RAD
}

#[cfg(test)]
mod tests {
    use super::is_former_step;
    use std::f64::consts::TAU;

    #[test]
    fn a_step_that_does_not_give_the_total_is_a_former_one() {
        for (step, counts, former) in [
            (0.4833, [16, 1], true),
            (TAU / 16.0, [16, 1], false),
            // The second direction has a step of its own.
            (0.4833, [16, 3], false),
        ] {
            assert_eq!(is_former_step(TAU, step, counts), former);
        }
    }
}
