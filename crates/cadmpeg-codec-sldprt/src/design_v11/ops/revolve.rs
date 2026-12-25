// SPDX-License-Identifier: Apache-2.0
//! Revolves.

use std::collections::BTreeMap;

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{Boolean, NativeOptions, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::geometry::{parallel, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveAngle};
use cadmpeg_ir::units::FinitePoint3;

use super::super::swept::Context;
use super::super::typed::{counted_note, named, profile_differs, profile_unchecked};
use super::picks::coincident;
use super::sizes::ANGLE;
use super::swept::{source_boolean, Profiles, SourceBoolean};
use super::Reader;
use crate::classification::{native_object_class, NativeClassKind};
use crate::loss::SldprtLossCode;
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::axes::{
    axis_in_plane, profile_axis, AxisSource, PlacedProfile, RevolutionInput,
};
use crate::resolved_features::component_paths::is_profile_feature_object;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// Two angles within this many radians are one angle.
const EPS_REVOLVE_ANGLE_RAD: f64 = 1e-9;

/// A revolve, its name, the line its axis picks, and how many of its
/// sketch's lines lie on the axis.
type AxisPick = (FeatureId, Option<String>, Option<SketchEntityId>, usize);

/// What the revolves of a part state with a loss.
#[derive(Default)]
pub(super) struct Losses {
    pub(super) profiles: Profiles,
    /// The revolves whose stored axis picks a line of their profile sketch
    /// that neither the position nor the segment their axis reference
    /// stores names.
    inferred: Vec<AxisPick>,
    /// The revolves whose stored axis picks a line of their profile sketch
    /// other than the line their axis reference names.
    disagrees: Vec<AxisPick>,
    /// The revolves whose stored axis picks the line their axis reference
    /// names, whose ends are not the ends of the segment the reference
    /// stores.
    off_segment: Vec<AxisPick>,
    /// The revolves whose axis no record stores and which lies on a line of
    /// their profile sketch.
    derived: Vec<AxisPick>,
    /// The revolves whose solid depends on the turn sense their record
    /// stores.
    sense: Vec<(FeatureId, Option<String>)>,
    /// The revolves whose stored axis lies outside the plane of their
    /// profile sketch.
    off_plane: Vec<(FeatureId, Option<String>)>,
    /// The revolves whose axis is the first of several different sketch lines
    /// that their objects name.
    first_lines: Vec<(FeatureId, Option<String>)>,
    /// The revolves whose second angle alone tells that they turn both ways.
    both_ways: Vec<(FeatureId, Option<String>)>,
}

impl Losses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let inferred = axis_lines(
            SldprtLossCode::DesignRevolveAxisLineInferred,
            "pick, as their axis, the line of their profile sketch that lies on the axis their \
             record stores; the decoder does not read which entity the record's axis reference \
             names, and no one line on the axis has the ends of the segment the reference stores",
            &self.inferred,
        );
        let disagrees = axis_lines(
            SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
            "pick, as their axis, the line of their profile sketch that lies on the axis their \
             record stores; the line that the axis reference names by its position among the \
             sketch's line records does not lie on that axis",
            &self.disagrees,
        );
        let off_segment = axis_lines(
            SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
            "pick, as their axis, the line of their profile sketch that the axis reference names \
             by its position among the sketch's line records; the ends of that line are not the \
             ends of the segment of the axis that the record stores",
            &self.off_segment,
        );
        let derived = axis_lines(
            SldprtLossCode::DesignRevolveAxisDerived,
            "state, as their axis, a line of their profile sketch that lies on the axis the \
             decoder derived from the sketch's origin, a principal axis of the sketch, the \
             profile's points or the solid's surfaces; the sketch's markers mark no construction \
             line as the axis",
            &self.derived,
        );
        let differs = profile_differs(
            SldprtLossCode::DesignRevolveProfileDiffers,
            "revolves",
            &self.profiles.differs,
        );
        let unchecked = profile_unchecked(
            SldprtLossCode::DesignRevolveProfileUnchecked,
            "revolves",
            &self.profiles.unchecked.iter().collect::<Vec<_>>(),
        );
        let sense = (!self.sense.is_empty()).then(|| {
            SldprtLossCode::DesignRevolveSenseAssumed.note(format!(
                "{} partial revolves turn about the axis direction their record stores, the \
                 other way where the record's reverse byte is 1 (EV-25): {}",
                self.sense.len(),
                NamedCount::of(
                    self.sense
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        });
        let off_plane = (!self.off_plane.is_empty()).then(|| {
            SldprtLossCode::FeatureRevolveAxisOffProfilePlane.note(format!(
                "{} revolves state no axis, as the axis their record stores lies outside the \
                 plane the decoder binds their profile sketch to (sldprt-open-items.md DI-85): {}",
                self.off_plane.len(),
                NamedCount::of(
                    self.off_plane
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        });
        let first_lines = (!self.first_lines.is_empty()).then(|| {
            SldprtLossCode::DesignRevolveAxisFirstLineAssumed.note(format!(
                "{} revolves hold references to different sketch lines; the first is read as \
                 their axis (sldprt-open-items.md DI-86): {}",
                self.first_lines.len(),
                NamedCount::of(
                    self.first_lines
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        });
        let both_ways = (!self.both_ways.is_empty()).then(|| {
            SldprtLossCode::DesignRevolveSecondAngleAssumed.note(format!(
                "{} revolves state a second angle and no end condition; the decoder takes them \
                 to turn both ways, by the second angle against the first: {}",
                self.both_ways.len(),
                NamedCount::of(
                    self.both_ways
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        });
        [
            inferred,
            disagrees,
            off_segment,
            derived,
            differs,
            unchecked,
            sense,
            off_plane,
            first_lines,
            both_ways,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// One note of `code` naming each of `revolves` with the line its axis picks
/// and, where several lines lie on the axis, how many. `what` says what they
/// state.
fn axis_lines(code: SldprtLossCode, what: &str, revolves: &[AxisPick]) -> Option<LossNote> {
    counted_note(
        code,
        revolves,
        format_args!("revolves {what}"),
        |(feature, name, line, among)| {
            let among = if *among > 1 {
                format!(", one of {among} lines on the axis")
            } else {
                String::new()
            };
            format!(
                "{} ({}{among})",
                named(feature, name.as_deref()),
                line.as_ref()
                    .map_or("no line on the axis", SketchEntityId::as_str)
            )
        },
    )
}

/// The end condition of a revolution that turns by half its angle to each side
/// of the profile.
const MID_PLANE: u32 = 6;

pub(super) fn revolve(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let record = reader.record;
    let input = objects.revolutions.inputs.get(&record.id);
    let stored = input.and_then(RevolutionInput::turned_axis);
    if stored.is_some() && input.is_some_and(|input| input.first_of_several) {
        let revolve = (reader.feature.id.clone(), reader.feature.name.clone());
        reader.out.revolves.first_lines.push(revolve);
    }
    let sensed = stored.is_some() && input.is_some_and(|input| input.sense.is_some());
    let named = input
        .and_then(|input| input.line)
        .filter(|_| stored.is_some());
    let segment = stored
        .as_ref()
        .zip(input.and_then(|input| input.axis_end))
        .map(|(axis, end)| [from_origin(axis.origin), from_origin(end)]);
    let profile = reader.profile_record();
    let sketch = reader.profile_sketch();
    // An axis that the profile's records give and that no line of the
    // sketch lies on yields to the one surface axis of the solid that does.
    let derived = match (&stored, profile, &sketch) {
        (None, Some(profile), Some(sketch)) => reader
            .derived_axis(profile, sketch)
            .filter(|(axis, _)| {
                on_axis(axis, sketch, context).is_some_and(|lines| !lines.is_empty())
            })
            .or_else(|| surface_axis(sketch, context).map(|axis| (axis, None))),
        _ => None,
    };
    let (derived_axis, derived_chord) = match derived {
        Some((axis, chord)) => (Some(axis), chord),
        None => (None, None),
    };
    let sheet = record.input_class.as_deref().map(native_object_class)
        == Some(NativeClassKind::SurfaceRevolution);
    let solid = !sheet && !reader.thin();
    let picks = sketch
        .as_ref()
        .and_then(|sketch| reader.profile(sketch, solid, |out| &mut out.revolves.profiles))
        .or_else(|| reader.profile_feature());
    let axis = reader.axis(
        stored.as_ref().or(derived_axis.as_ref()),
        stored.is_some(),
        StoredLine { named, segment },
        derived_chord,
        sketch.as_ref(),
    );
    let two_sided = record
        .properties
        .get("EndCondition")
        .is_some_and(|condition| condition.eq_ignore_ascii_case("TwoSided"));
    let has_second =
        record.parameters.contains_key("Angle2") || record.parameters.contains_key("D2");
    let symmetric = record.properties.get("EndCondition").map_or_else(
        || context.read.turn_end(record) == Some(MID_PLANE),
        |condition| condition.eq_ignore_ascii_case("Symmetric"),
    );
    let unstated = has_second && !record.properties.contains_key("EndCondition");
    let span = if symmetric {
        Some(reader.symmetric_turn())
    } else if (two_sided || unstated) && sensed {
        if unstated {
            let revolve = (reader.feature.id.clone(), reader.feature.name.clone());
            reader.out.revolves.both_ways.push(revolve);
        }
        let second = reader
            .named_size("Angle2", &ANGLE, side_angle)
            .or_else(|| reader.named_size("D2", &ANGLE, side_angle));
        if second.is_none() {
            reader.unread("the second direction of a revolve");
        }
        let end = reader.first_side(sensed);
        Some(Span::Between {
            start: Box::new(second.map_or(Limit::Unread, Limit::Amount)),
            end,
        })
    } else if two_sided || has_second {
        reader.unread("the second direction of a revolve");
        None
    } else {
        reader.turn(sensed)
    };
    let adds = matches!(
        record.input_class.as_deref(),
        Some("moRevolution_c" | "moRevolutionThin_c")
    );
    let source_op = source_boolean(record);
    let output = match source_op {
        Some(SourceBoolean::NewBody) => SolidOutput {
            body: reader.form(sheet),
            boolean: Some(Boolean::NewBody),
        },
        Some(SourceBoolean::Apply(op)) => reader.output(sheet, Some(&op), adds),
        None => reader.output(sheet, objects.operations.get(&record.id), adds),
    };
    FeatureOperation::Revolve(Box::new(Revolve {
        profile: picks.unwrap_or_else(|| reader.unread_picks("the profile of a revolve")),
        loops: None,
        axis: Some(axis.unwrap_or_else(|| reader.unread_construction("the axis of a revolve"))),
        span,
        fit: None,
        output,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(in crate::design_v11) fn full_turn(angle: Option<PositiveAngle>) -> bool {
    angle.is_some_and(|angle| (angle.get() - std::f64::consts::TAU).abs() <= EPS_REVOLVE_ANGLE_RAD)
}

/// The angle of one side of a two-way revolve. A side can turn by zero.
fn side_angle(value: f64) -> Option<Angle> {
    Angle::new(value).filter(|angle| angle.get() >= 0.0)
}

impl<'a> Reader<'a> {
    /// The span of a revolve that turns by half its angle to each side of the
    /// profile. It is the same solid in either sense.
    fn symmetric_turn(&mut self) -> Span<Angle> {
        let amount = match self.angle() {
            Some((name, angle)) => self.bind(name, &ANGLE, angle.map(Angle::from)),
            None => self.zero_angle(),
        };
        if amount.is_none() {
            self.unread("the angle of a revolve");
        }
        Span::Symmetric {
            amount,
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        }
    }

    /// The first side of a two-way revolve: its dimension `Angle` or `D1`,
    /// never that of the second side. A first side of zero leaves the turn of
    /// the second, which has the same sense.
    fn first_side(&mut self, sensed: bool) -> Box<Limit<Angle>> {
        // An expression whose value is not read can still hold a turn.
        let turns = |name| self.value(name, &ANGLE, PositiveAngle::new).is_some();
        if ["Angle", "D1"].into_iter().any(turns) {
            if let Some(Span::Between { end, .. }) = self.turn(sensed) {
                return end;
            }
        } else if let Some(zero) = self.zero_angle() {
            let revolve = (self.feature.id.clone(), self.feature.name.clone());
            self.out.revolves.sense.push(revolve);
            self.inferred("definition.operation.value.span");
            return Box::new(Limit::Amount(zero));
        } else {
            self.unread("the angle of a revolve");
        }
        Box::new(Limit::Unread)
    }

    /// The span of a revolve, whose record stores its turn sense where it is
    /// `sensed`. A full turn is the same solid in either sense.
    fn turn(&mut self, sensed: bool) -> Option<Span<Angle>> {
        let Some((name, angle)) = self.angle() else {
            let end = self.zero_angle();
            if end.is_none() {
                self.unread("the angle of a revolve");
            }
            return Some(Span::one_side(end.map_or(Limit::Unread, Limit::Amount)));
        };
        if !full_turn(angle) {
            if !sensed {
                self.unread("the sense of a partial turn");
                return None;
            }
            let revolve = (self.feature.id.clone(), self.feature.name.clone());
            self.out.revolves.sense.push(revolve);
            self.inferred("definition.operation.value.span");
        }
        let end = self.bind(name, &ANGLE, angle.map(Angle::from));
        Some(Span::one_side(end.map_or(Limit::Unread, Limit::Amount)))
    }

    /// The dimension of an angle of zero. A configuration can set the angle of
    /// a revolve to zero, and the revolve then makes no body.
    fn zero_angle(&mut self) -> Option<Dimension<Angle>> {
        let zero = |name: &&str| {
            let value = self.value(name, &ANGLE, Angle::new);
            let value = value.and_then(|value| value.0);
            value.is_some_and(|value| value.get().abs() <= 0.0)
        };
        let name = ["Angle", "D1"].into_iter().find(zero)?;
        self.bind(name, &ANGLE, Angle::new(0.0))
    }

    /// The dimension of the angle, `Angle` or `D1`, else the first that holds
    /// an angle, and that angle where it is read.
    fn angle(&self) -> Option<(&'a str, Option<PositiveAngle>)> {
        let angle = |name| Some((name, self.value(name, &ANGLE, PositiveAngle::new)?.0));
        ["Angle", "D1"].into_iter().find_map(angle).or_else(|| {
            let mut names = self.dimensions().into_iter();
            names.find_map(|name| angle(name).filter(|_| self.holds(name, &ANGLE)))
        })
    }

    /// The axis that the records of the profile `profile`, whose sketch is
    /// `sketch`, give, or that the surfaces of the solid share after a full
    /// turn, and the chord of the sketch's selected construction line where
    /// that line is the axis.
    fn derived_axis(
        &self,
        profile: &str,
        sketch: &SketchId,
    ) -> Option<(AxisValue, Option<[Vector3; 2]>)> {
        let context = self.context;
        let read = context.read;
        read.record_of_id(profile)
            .filter(|record| is_profile_feature_object(record))?;
        let placed = PlacedProfile {
            record: profile,
            sketch,
            frame: context.stored.get(sketch)?.frame?,
        };
        let full = self.angle().is_some_and(|(_, angle)| full_turn(angle));
        let surfaces = if full { context.surfaces } else { &[] };
        let lanes = read.lanes.iter();
        let lanes = lanes.filter(|lane| !is_supplemental_config_lane(lane));
        let (axis, source) = profile_axis(lanes, &placed, surfaces)?;
        let chord = match source {
            AxisSource::SelectedChord([start, end]) => Some([from_origin(start), from_origin(end)]),
            AxisSource::Derived => None,
        };
        Some((axis, chord))
    }

    /// The axis `axis`, which a record stores where `stored`: its value, and a
    /// `Coincident` pick of the line of `sketch` that lies on it. The pick is
    /// the line that `line` names by its position among the line records of
    /// `sketch` where that line lies on the axis. Otherwise it is the one line
    /// whose ends are the ends of the segment `line` states, else the line
    /// whose ends are the ends of the chord `derived_chord`, else a
    /// construction line before a profile line. A derived axis is stated only
    /// where such a line lies on it, and no axis is stated outside the plane
    /// of `sketch`. A chord states the axis of the construction line that the
    /// sketch's markers mark as selected, so a derived axis that comes with a
    /// chord `derived_chord` charges no assumption.
    fn axis(
        &mut self,
        axis: Option<&AxisValue>,
        stored: bool,
        line: StoredLine,
        derived_chord: Option<[Vector3; 2]>,
        sketch: Option<&SketchId>,
    ) -> Option<Construction<kinds::Axis>> {
        let context = self.context;
        let axis = axis?;
        let lines = sketch.map_or(Some(Vec::new()), |sketch| on_axis(axis, sketch, context));
        let Some(lines) = lines else {
            if stored {
                let revolve = (self.feature.id.clone(), self.feature.name.clone());
                self.out.revolves.off_plane.push(revolve);
            }
            return None;
        };
        let record = line
            .named
            .zip(sketch)
            .and_then(|(position, sketch)| line_record(sketch, position, context));
        let read = record.and_then(|record| lines.iter().find(|on| on.line.id == record.id));
        let spans = |on: &OnAxis<'_>| line.segment.is_some_and(|segment| on.spans(segment));
        let mut spanning = lines.iter().filter(|&on| spans(on));
        let first_spanning = spanning.next();
        let sole_spanning = first_spanning.filter(|_| spanning.next().is_none());
        let chord = derived_chord.and_then(|chord| lines.iter().find(|on| on.spans(chord)));
        let picked = read.or(first_spanning).or(chord).or(lines.first());
        let pick = (
            self.feature.id.clone(),
            self.feature.name.clone(),
            picked.map(|on| on.line.id.clone()),
            lines.len(),
        );
        let revolves = &mut self.out.revolves;
        let noted = match (read, record, picked) {
            (None, _, None) => None,
            (Some(read), _, _) if line.segment.is_none() || spans(read) => None,
            (Some(_), _, _) => Some(&mut revolves.off_segment),
            (None, Some(_), Some(_)) => Some(&mut revolves.disagrees),
            (None, None, Some(_)) if sole_spanning.is_some() => None,
            (None, None, Some(_)) if derived_chord.is_some() => None,
            (None, None, Some(_)) if stored => Some(&mut revolves.inferred),
            (None, None, Some(_)) => Some(&mut revolves.derived),
        };
        let assumed = noted.is_some();
        if let Some(noted) = noted {
            noted.push(pick);
        }
        if assumed {
            self.inferred(if stored {
                "definition.operation.value.axis.inputs"
            } else {
                "definition.operation.value.axis"
            });
        }
        let mut construction = match picked {
            Some(on) => {
                let mut construction =
                    coincident(Self::picked(PickTarget::SketchEntity(on.line.id.clone())));
                if let [input] = construction.inputs.as_mut_slice() {
                    input.reversed = (!on.along).then_some(true);
                }
                construction
            }
            None if !stored => return None,
            None => Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            },
        };
        construction.resolved = Some(axis.clone());
        Some(construction)
    }
}

/// What the axis reference of a revolve states of its axis line.
#[derive(Clone, Copy)]
struct StoredLine {
    /// The position of the line among the line records of the profile
    /// sketch.
    named: Option<u16>,
    /// The start and the end of the line in model space, in millimetres.
    segment: Option<[Vector3; 2]>,
}

/// A line of a sketch that lies on an axis.
struct OnAxis<'a> {
    line: &'a SketchEntity<Planar>,
    /// The start and the end of the line in model space, in millimetres.
    ends: [Vector3; 2],
    /// Whether the line runs along the axis direction.
    along: bool,
}

impl OnAxis<'_> {
    /// Whether the ends of the line are the ends of `segment`, in either
    /// order, each within the linear resolution.
    fn spans(&self, [start, end]: [Vector3; 2]) -> bool {
        let at = |point: Vector3, other: Vector3| (point - other).norm() <= LINEAR_RESOLUTION_MM;
        let [first, last] = self.ends;
        (at(first, start) && at(last, end)) || (at(first, end) && at(last, start))
    }
}

/// The vector from the model origin to `point`.
fn from_origin(point: FinitePoint3) -> Vector3 {
    let point = point.get();
    Vector3::new(point.x, point.y, point.z)
}

/// The lines of `sketch` that lie on `axis`, construction lines first. `None`
/// where the axis lies outside the plane of the sketch.
fn on_axis<'a>(
    axis: &AxisValue,
    sketch: &SketchId,
    context: &'a Context<'_>,
) -> Option<Vec<OnAxis<'a>>> {
    let (point, direction) = (axis.origin.get(), *axis.direction.as_raw());
    let Some((origin, normal, u_axis)) = context.stored.get(sketch).and_then(|stored| stored.frame)
    else {
        return Some(Vec::new());
    };
    match axis_in_plane(point, direction, origin, normal) {
        None => return Some(Vec::new()),
        Some(false) => return None,
        Some(true) => {}
    }
    let frame = Frame {
        origin: Vector3::new(origin.x, origin.y, origin.z),
        u: u_axis.get().unit(),
        normal: normal.get().unit(),
    };
    let line = Line {
        origin: Vector3::new(point.x, point.y, point.z),
        direction,
    };
    let mut lines = context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter_map(|entity| {
            let ends = frame.on(entity, &line)?;
            let along = (ends[1] - ends[0]).dot(line.direction) > 0.0;
            Some(OnAxis {
                line: entity,
                ends,
                along,
            })
        })
        .collect::<Vec<_>>();
    lines.sort_by_key(|on| on.line.construction != Some(true));
    Some(lines)
}

/// The line of `sketch` at `position` among its line records in stored
/// order. Every line of the sketch has a stored record in one lane. A line
/// without a stored record, or an entity whose curve is unsolved and that may
/// be a line, leaves the positions unknown. A line record left out for the
/// line it repeats counts at its own position and gives that line; a built
/// line left out has no record and no position.
fn line_record<'a>(
    sketch: &SketchId,
    position: u16,
    context: &'a Context<'_>,
) -> Option<&'a SketchEntity<Planar>> {
    let mut lines = Vec::new();
    for entity in context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
    {
        if is_line(entity)? {
            lines.push((stored_record(entity)?, entity));
        }
    }
    for (dropped, kept) in context
        .merged
        .iter()
        .filter(|(dropped, _)| &dropped.sketch == sketch)
    {
        let Some(record) = stored_record(dropped) else {
            continue;
        };
        if is_line(dropped)? {
            let kept = context.entities.iter().find(|entity| &entity.id == kept)?;
            lines.push((record, kept));
        }
    }
    let (lane, _) = lines.first()?.0;
    if lines.iter().any(|((other, _), _)| *other != lane) {
        return None;
    }
    lines.sort_by_key(|((_, offset), _)| *offset);
    lines.get(usize::from(position)).map(|(_, entity)| *entity)
}

/// Whether `entity` is a line, where its curve is known. A block instance, a
/// text, placed or not, or a curve of a text's outline has no line record of
/// its own.
fn is_line(entity: &SketchEntity<Planar>) -> Option<bool> {
    let curve = match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { form, solved } => match form.as_ref() {
            EntityForm::BlockInstance(_) | EntityForm::Text(_) => return Some(false),
            EntityForm::Native(kind)
                if matches!(kind.as_str(), "sldprt:text" | "sldprt:text_outline") =>
            {
                return Some(false)
            }
            _ => solved.as_ref(),
        },
    };
    Some(matches!(curve?, PlanarCurve::Line { .. }))
}

/// The lane key and the lane offset of the stored record of the sketch
/// entity `entity`: its marker record, or the curve-list record its id names.
fn stored_record(entity: &SketchEntity<Planar>) -> Option<(&str, u64)> {
    let (lane, offset) = match entity.native_ref.as_ref() {
        Some(marker) => marker
            .as_str()
            .strip_prefix("sldprt:feature-input:sketch-entity#")?
            .rsplit_once(':')?,
        None => {
            let rest = entity
                .id
                .as_str()
                .strip_prefix("sldprt:model:sketch-entity#markers:")?;
            let (feature, offset) = rest.rsplit_once(":record:")?;
            (feature.split_once(':')?.0, offset)
        }
    };
    Some((lane, offset.parse().ok()?))
}

/// The one axis of a cylinder, cone or torus of the solid that lies in the
/// plane of `sketch`, on a line of its profile, with every point of its
/// profile on one side of it.
fn surface_axis(sketch: &SketchId, context: &Context<'_>) -> Option<AxisValue> {
    let (origin, normal, u_axis) = context.stored.get(sketch)?.frame?;
    let frame = Frame {
        origin: Vector3::new(origin.x, origin.y, origin.z),
        u: u_axis.get().unit(),
        normal: normal.get().unit(),
    };
    let profile = context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch && entity.construction != Some(true))
        .collect::<Vec<_>>();
    let mut found: Option<AxisValue> = None;
    let axes = context
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(surface) => surface.revolution_axis(),
            SurfaceGeometry::Procedural { .. } => None,
        });
    for (point, unit) in axes {
        let point = point.get();
        let direction = *unit.as_raw();
        if axis_in_plane(point, direction, origin, normal) != Some(true) {
            continue;
        }
        let line = Line {
            origin: Vector3::new(point.x, point.y, point.z),
            direction,
        };
        if found.as_ref().is_some_and(|axis| {
            parallel::lines(
                (point, unit),
                (axis.origin.get(), axis.direction),
                EPS_REVOLVE_ANGLE_RAD,
            )
            .is_some_and(|(_, distance)| distance <= LINEAR_RESOLUTION_MM)
        }) {
            continue;
        }
        let on_line = profile
            .iter()
            .any(|entity| frame.along(entity, &line).is_some());
        if !on_line || !frame.one_side(&profile, &line)? {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(AxisValue {
            origin: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                point.x, point.y, point.z,
            ))?,
            direction: unit,
        });
    }
    found
}

/// A sketch's plane in model space.
struct Frame {
    origin: Vector3,
    u: Option<Vector3>,
    normal: Option<Vector3>,
}

/// An infinite line: a point and a unit direction.
struct Line {
    origin: Vector3,
    direction: Vector3,
}

impl Line {
    fn distance(&self, point: Vector3) -> f64 {
        let offset = point - self.origin;
        (offset - self.direction.scale(offset.dot(self.direction))).norm()
    }
}

impl Frame {
    /// The start and the end in model space of the sketch line `entity`
    /// where it lies on `line`, both its ends within the linear resolution of
    /// it; `None` where it is no line or does not lie on it.
    fn on(&self, entity: &SketchEntity<Planar>, line: &Line) -> Option<[Vector3; 2]> {
        let curve = match &entity.definition {
            EntityDefinition::Free(curve) => curve,
            EntityDefinition::Defined { solved, .. } => solved.as_ref()?,
        };
        let PlanarCurve::Line { start, end } = curve else {
            return None;
        };
        let (u, normal) = (self.u?, self.normal?);
        let v = normal.cross(u);
        let place = |point: cadmpeg_ir::units::FinitePoint2| {
            let point = point.get();
            self.origin + u.scale(point.u) + v.scale(point.v)
        };
        let (start, end) = (place(*start), place(*end));
        let run = end - start;
        (run.norm() > LINEAR_RESOLUTION_MM
            && line.distance(start) <= LINEAR_RESOLUTION_MM
            && line.distance(end) <= LINEAR_RESOLUTION_MM)
            .then_some([start, end])
    }

    /// Whether every curve of `entities` lies on one side of `line` or on it;
    /// a point entity bounds nothing. `None` where a curve has no
    /// [`LinearForm::side`] or the frame is degenerate.
    fn one_side(&self, entities: &[&SketchEntity<Planar>], line: &Line) -> Option<bool> {
        let (u, normal) = (self.u?, self.normal?);
        let rate = |offset: Vector3| line.direction.cross(offset).dot(normal);
        let distance = LinearForm {
            constant: rate(self.origin - line.origin),
            slope: [rate(u), rate(normal.cross(u))],
        };
        let mut profile = Side::On;
        for entity in entities {
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => curve,
                EntityDefinition::Defined { solved, .. } => solved.as_ref()?,
            };
            if !matches!(curve, PlanarCurve::Point(_)) {
                profile = profile.and(distance.side(curve, LINEAR_RESOLUTION_MM)?);
            }
        }
        Some(profile != Side::Both)
    }

    /// Whether the sketch line `entity` lies on `line`, both its ends within
    /// the linear resolution of it, and runs along its direction; `None` where
    /// it is no line or does not lie on it.
    fn along(&self, entity: &SketchEntity<Planar>, line: &Line) -> Option<bool> {
        self.on(entity, line)
            .map(|[start, end]| (end - start).dot(line.direction) > 0.0)
    }
}
