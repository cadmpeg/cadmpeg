// SPDX-License-Identifier: Apache-2.0
//! Revolves.

use std::collections::BTreeMap;

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity,
};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{Boolean, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, PositiveAngle};
use cadmpeg_ir::topology::parallel;

use super::super::swept::Context;
use super::super::typed::{counted_note, named, profile_differs, profile_unchecked};
use super::picks::{self, coincident};
use super::sizes::ANGLE;
use super::swept::{source_boolean, Profiles, SourceBoolean};
use super::Reader;
use crate::carchive::reader::WalkedEntity;
use crate::classification::{native_object_class, FeatureClass, NativeClassKind};
use crate::design_read::relations::ArrayKind;
use crate::history::parameters::EndConditionToken as Token;
use crate::loss::SldprtLossCode;
use crate::records::classify;
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::axes::{
    profile_axis, AxisSource, PlacedProfile, RevolutionInput, EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9,
};
use crate::resolved_features::component_paths::is_profile_feature_object;
use crate::resolved_features::profiles::ExactProfiles;
use crate::sole::{same_ends, sole};
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

const EPS_REVOLVE_ANGLE_RAD: f64 = 1e-9;

type AxisPick = (FeatureId, Option<String>, Option<SketchEntityId>, usize);

#[derive(Default)]
pub(super) struct Losses {
    pub(super) profiles: Profiles,
    inferred: Vec<AxisPick>,
    disagrees: Vec<AxisPick>,
    off_segment: Vec<AxisPick>,
    unset: Vec<AxisPick>,
    derived: Vec<AxisPick>,
    sense: Vec<(FeatureId, Option<String>)>,
    off_plane: Vec<(FeatureId, Option<String>)>,
    first_lines: Vec<(FeatureId, Option<String>)>,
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
        let unset = axis_lines(
            SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
            "pick, as their axis, the line of their profile sketch that the axis reference names \
             by its position among the sketch's line records; the axis that the record stores, one \
             metre along x from the origin, is read as a value that was not set, as it lies \
             outside the plane of the sketch",
            &self.unset,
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
            unset,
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

const MID_PLANE: u32 = 6;
/// The end condition of a revolution that turns up to a face.
const UP_TO_FACE: u32 = 4;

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
    let end_condition = record
        .properties
        .get("EndCondition")
        .map(|condition| Token::parse(condition));
    let two_sided = end_condition == Some(Some(Token::TwoSided));
    let has_second =
        record.parameters.contains_key("Angle2") || record.parameters.contains_key("D2");
    let symmetric = end_condition.map_or_else(
        || context.read.turn_end(record) == Some(MID_PLANE),
        |condition| condition == Some(Token::Symmetric),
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
        Some(Span::between(
            second.map_or(Limit::Unread, Limit::Amount),
            end,
        ))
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
        axis: Some(axis.unwrap_or_else(|| reader.unread_construction("the axis of a revolve"))),
        span,
        ..Revolve::new(
            picks.unwrap_or_else(|| reader.unread_picks("the profile of a revolve")),
            output,
        )
    }))
}

pub(in crate::design_v11) fn full_turn(angle: Option<PositiveAngle>) -> bool {
    angle.is_some_and(|angle| (angle.get() - std::f64::consts::TAU).abs() <= EPS_REVOLVE_ANGLE_RAD)
}

fn side_angle(value: f64) -> Option<Angle> {
    Angle::new(value).filter(|angle| angle.get() >= 0.0)
}

impl<'a> Reader<'a> {
    fn symmetric_turn(&mut self) -> Span<Angle> {
        let amount = match self.angle() {
            Some((name, angle)) => self.bind(name, &ANGLE, angle.map(Angle::from)),
            None => self.zero_angle(),
        };
        if amount.is_none() {
            self.unread("the angle of a revolve");
        }
        Span::symmetric_partial(amount, Some(SymmetricMeasure::Total))
    }

    fn first_side(&mut self, sensed: bool) -> Limit<Angle> {
        let turns = |name| self.value(name, &ANGLE, PositiveAngle::new).is_some();
        if ["Angle", "D1"].into_iter().any(turns) {
            if let Some(Span::Between { end, .. }) = self.turn(sensed) {
                return *end;
            }
        } else if let Some(zero) = self.zero_angle() {
            let revolve = (self.feature.id.clone(), self.feature.name.clone());
            self.out.revolves.sense.push(revolve);
            self.inferred("definition.operation.value.span");
            return Limit::Amount(zero);
        } else {
            self.unread("the angle of a revolve");
        }
        Limit::Unread
    }

    fn turn(&mut self, sensed: bool) -> Option<Span<Angle>> {
        let Some((name, angle)) = self.angle() else {
            if self.context.read.turn_end(self.record) == Some(UP_TO_FACE) {
                return self.turn_to_face(sensed);
            }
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

    /// The span of a revolve that turns up to a face.
    fn turn_to_face(&mut self, sensed: bool) -> Option<Span<Angle>> {
        if !sensed {
            self.unread("the sense of a partial turn");
            return None;
        }
        let revolve = (self.feature.id.clone(), self.feature.name.clone());
        self.out.revolves.sense.push(revolve);
        self.inferred("definition.operation.value.span");
        let face = self
            .context
            .read
            .held(self.record, ExactProfiles::turn_face);
        let plane = face.filter(|face| match face {
            WalkedEntity::Datum(source) => self
                .preceding(*source)
                .is_some_and(|(record, _)| classify(record) == Some(FeatureClass::ReferencePlane)),
            _ => false,
        });
        if let Some(plane) = plane {
            if let Some(plane) = picks::named(std::iter::once(self.entity(plane))) {
                let plane = coincident(self.selection(plane));
                return Some(Span::one_side(Limit::ToPlane(plane)));
            }
        }
        let face = face.filter(|face| match face {
            WalkedEntity::Face(_) | WalkedEntity::Body(_) => true,
            WalkedEntity::Identity(hop) => !hop.names_edge(),
            _ => false,
        });
        let face = face.map(|face| self.entity(face));
        let target = match picks::named(std::iter::once(face.flatten())) {
            Some(face) => self.selection(face),
            None => self.unread_picks("the face at which a revolve ends"),
        };
        Some(Span::one_side(Limit::ToGeometry {
            target,
            offset: None,
            extend: None,
            far: None,
        }))
    }

    fn zero_angle(&mut self) -> Option<Dimension<Angle>> {
        let zero = |name: &&str| {
            let value = self.value(name, &ANGLE, Angle::new);
            let value = value.and_then(|value| value.0);
            value.is_some_and(|value| value.get().abs() <= 0.0)
        };
        let name = ["Angle", "D1"].into_iter().find(zero)?;
        self.bind(name, &ANGLE, Angle::new(0.0))
    }

    fn angle(&self) -> Option<(&'a str, Option<PositiveAngle>)> {
        let angle = |name| Some((name, self.value(name, &ANGLE, PositiveAngle::new)?.0));
        ["Angle", "D1"].into_iter().find_map(angle).or_else(|| {
            let mut names = self.dimensions().into_iter();
            names.find_map(|name| angle(name).filter(|_| self.holds(name, &ANGLE)))
        })
    }

    fn derived_axis(
        &self,
        profile: &str,
        sketch: &SketchId,
    ) -> Option<(AxisValue, Option<[Vector3; 2]>)> {
        let context = self.context;
        let read = context.read;
        read.record_of_id(profile)
            .filter(|record| is_profile_feature_object(record))?;
        let full = self.angle().is_some_and(|(_, angle)| full_turn(angle));
        let (surfaces, curves) = if full {
            (context.surfaces, profile_curves(sketch, context))
        } else {
            (&[][..], None)
        };
        let placed = PlacedProfile {
            record: profile,
            sketch,
            frame: context.stored.get(sketch)?.frame?,
            curves: curves.as_deref(),
        };
        let lanes = read.lanes.iter();
        let lanes = lanes.filter(|lane| !is_supplemental_config_lane(lane));
        let (axis, source) = profile_axis(lanes, &placed, surfaces)?;
        let chord = match source {
            AxisSource::SelectedChord([start, end]) => Some([from_origin(start), from_origin(end)]),
            AxisSource::Derived => None,
        };
        Some((axis, chord))
    }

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
            let unset = line
                .segment
                .is_some_and(|segment| segment.map(|end| [end.x, end.y, end.z]) == UNSET_SEGMENT);
            let named = line.named.filter(|_| stored && unset).zip(sketch);
            let named = named.and_then(|(position, own)| line_record(own, position, context));
            if let Some(named) = named {
                let (feature, name) = (self.feature.id.clone(), self.feature.name.clone());
                let pick = (feature, name, Some(named.id.clone()), 1);
                self.out.revolves.unset.push(pick);
                self.inferred("definition.operation.value.axis.inputs");
                let named = PickTarget::SketchEntity(named.id.clone());
                return Some(coincident(Self::picked(named)));
            }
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
        let sole_spanning = sole(first_spanning.iter().copied().chain(spanning));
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

/// The segment, in millimetres, that an axis reference stores where the line was not evaluated.
const UNSET_SEGMENT: [[f64; 3]; 2] = [[0.0; 3], [1000.0, 0.0, 0.0]];

#[derive(Clone, Copy)]
struct StoredLine {
    named: Option<u16>,
    segment: Option<[Vector3; 2]>,
}

struct OnAxis<'a> {
    line: &'a SketchEntity<Planar>,
    ends: [Vector3; 2],
    along: bool,
}

fn sub_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

impl OnAxis<'_> {
    fn spans(&self, segment: [Vector3; 2]) -> bool {
        let at =
            |point: Vector3, other: Vector3| sub_vec(point, other).norm() <= LINEAR_RESOLUTION_MM;
        same_ends(self.ends, segment, at)
    }
}

fn from_origin(point: FinitePoint3) -> Vector3 {
    let point = point.get();
    Vector3::new(point.x, point.y, point.z)
}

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
    let Some(frame) = FrameValue::from_normal_and_u_axis(origin, normal, u_axis) else {
        return Some(Vec::new());
    };
    LinearForm::toward_normal_in_plane(
        &frame,
        point,
        direction,
        EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9,
        Some(LINEAR_RESOLUTION_MM),
    )?;
    let line = (Vector3::new(point.x, point.y, point.z), direction);
    let mut lines = context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter_map(|entity| {
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => curve,
                EntityDefinition::Defined { solved, .. } => solved.as_ref()?,
            };
            let ends = line_on_axis(&frame, curve, line)?;
            let along = sub_vec(ends[1], ends[0]).dot(direction) > 0.0;
            Some(OnAxis {
                line: entity,
                ends,
                along,
            })
        })
        .collect::<Vec<_>>();
    if lines
        .iter()
        .any(|on| !context.deleted.contains(&on.line.id))
    {
        lines.retain(|on| !context.deleted.contains(&on.line.id));
    }
    lines.sort_by_key(|on| on.line.construction != Some(true));
    Some(lines)
}

fn line_record<'a>(
    sketch: &SketchId,
    position: u16,
    context: &'a Context<'_>,
) -> Option<&'a SketchEntity<Planar>> {
    let slot = (sketch.clone(), ArrayKind::Line, position);
    if let Some(entity) = context.slots.get(&slot) {
        let line = super::outside::kept(context, entity);
        return context.entities.iter().find(|entity| &entity.id == line);
    }
    let mut lines = Vec::new();
    // A curve of an unread kind can be a line.
    let mut unread = false;
    for entity in context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
    {
        match is_line(entity) {
            Some(true) => lines.push((stored_record(entity)?, entity)),
            Some(false) => {}
            None => unread = true,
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
        let line = is_line(dropped);
        unread |= line.is_none();
        if line == Some(true) {
            let kept = context.entities.iter().find(|entity| &entity.id == kept)?;
            lines.push((record, kept));
        }
    }
    let (lane, offset) = lines.first()?.0;
    if lines.iter().any(|((other, _), _)| *other != lane) {
        return None;
    }
    let mut lanes = context.read.lanes.iter();
    let payload = lanes.find(|own| own.id.rsplit_once('#').is_some_and(|(_, key)| key == lane));
    let records = payload.and_then(|own| {
        crate::resolved_features::sketch_lists::line_records(
            &own.native_payload,
            usize::try_from(offset).ok()?,
        )
    });
    if let Some(records) = records {
        let record = u64::try_from(*records.get(usize::from(position))?).ok()?;
        let mut lines = lines.iter().filter(|((_, offset), _)| *offset == record);
        return lines.next().map(|(_, entity)| *entity);
    }
    if unread {
        return None;
    }
    lines.sort_by_key(|((_, offset), _)| *offset);
    lines.get(usize::from(position)).map(|(_, entity)| *entity)
}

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

fn surface_axis(sketch: &SketchId, context: &Context<'_>) -> Option<AxisValue> {
    let (origin, normal, u_axis) = context.stored.get(sketch)?.frame?;
    let frame = FrameValue::from_normal_and_u_axis(origin, normal, u_axis)?;
    let curves = profile_curves(sketch, context)?;
    let mut found: Option<AxisValue> = None;
    let axes = context
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(surface) => surface.revolution_axis(),
            SurfaceGeometry::Procedural { .. } => None,
        });
    for (point, unit) in axes {
        let Some((canon_origin, canon_unit)) =
            parallel::canonical_axis_line(point.get(), unit, EPS_REVOLVE_ANGLE_RAD)
        else {
            continue;
        };
        let point = canon_origin.get();
        let direction = *canon_unit.as_raw();
        let Some(distance) = LinearForm::toward_normal_in_plane(
            &frame,
            point,
            direction,
            EPS_AXES_AXIS_IN_PLANE_DIRECTION_E9,
            Some(LINEAR_RESOLUTION_MM),
        ) else {
            continue;
        };
        let line = (Vector3::new(point.x, point.y, point.z), direction);
        if found.as_ref().is_some_and(|axis| {
            parallel::lines(
                (point, canon_unit),
                (axis.origin.get(), axis.direction),
                EPS_REVOLVE_ANGLE_RAD,
            )
            .is_some_and(|(_, distance)| distance <= LINEAR_RESOLUTION_MM)
        }) {
            continue;
        }
        if !curves
            .iter()
            .any(|curve| line_on_axis(&frame, curve, line).is_some())
            || distance.side_over(curves.iter().copied(), LINEAR_RESOLUTION_MM)? == Side::Both
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(AxisValue {
            origin: canon_origin,
            direction: canon_unit,
        });
    }
    found
}

fn profile_curves<'a>(sketch: &SketchId, context: &'a Context<'_>) -> Option<Vec<&'a PlanarCurve>> {
    context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch && entity.construction != Some(true))
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => Some(curve),
            EntityDefinition::Defined { solved, .. } => solved.as_ref(),
        })
        .collect()
}

fn line_on_axis(
    frame: &FrameValue,
    curve: &PlanarCurve,
    (line_origin, direction): (Vector3, Vector3),
) -> Option<[Vector3; 2]> {
    let PlanarCurve::Line { start, end } = curve else {
        return None;
    };
    let origin = from_origin(frame.origin);
    let (u, v) = (Vector3::from(frame.x_axis), Vector3::from(frame.y_axis));
    let place = |p: cadmpeg_ir::scalar::FinitePoint2| {
        let du = u.scale(p.u);
        let dv = v.scale(p.v);
        Vector3::new(
            origin.x + du.x + dv.x,
            origin.y + du.y + dv.y,
            origin.z + du.z + dv.z,
        )
    };
    let dist = |p: Vector3| {
        let offset = sub_vec(p, line_origin);
        sub_vec(offset, direction.scale(offset.dot(direction))).norm()
    };
    let (start, end) = (place(*start), place(*end));
    (sub_vec(end, start).norm() > LINEAR_RESOLUTION_MM
        && dist(start) <= LINEAR_RESOLUTION_MM
        && dist(end) <= LINEAR_RESOLUTION_MM)
        .then_some([start, end])
}
