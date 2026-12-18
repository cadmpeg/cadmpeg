// SPDX-License-Identifier: Apache-2.0
//! Revolves.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{Boolean, NativeOptions, SolidOutput};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveAngle};

use super::super::swept::Context;
use super::super::typed::{listed, named, profile_differs, profile_unchecked};
use super::picks::coincident;
use super::sizes::ANGLE;
use super::swept::{source_boolean, Profiles, SourceBoolean};
use super::Reader;
use crate::loss::SldprtLossCode;
use crate::resolved_features::assembly::is_supplemental_config_lane;
use crate::resolved_features::axes::{axis_in_plane, profile_axis, PlacedProfile, RevolutionInput};
use crate::resolved_features::component_paths::is_profile_feature_object;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// Two angles within this many radians are one angle.
const EPS_REVOLVE_ANGLE_RAD: f64 = 1e-9;

/// A revolve, its name, the line its axis picks, and how many of its
/// sketch's lines lie on the axis.
type AxisPick = (FeatureId, Option<String>, SketchEntityId, usize);

/// What the revolves of a part state with a loss.
#[derive(Default)]
pub(super) struct Losses {
    profiles: Profiles,
    /// The revolves whose stored axis picks a line of their profile sketch.
    inferred: Vec<AxisPick>,
    /// The revolves whose axis no record stores and which lies on a line of
    /// their profile sketch.
    derived: Vec<AxisPick>,
    /// The revolves whose solid depends on the turn sense their record
    /// stores.
    sense: Vec<(FeatureId, Option<String>)>,
    /// The revolves whose stored axis lies outside the plane of their
    /// profile sketch.
    off_plane: Vec<(FeatureId, Option<String>)>,
}

impl Losses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let inferred = axis_lines(
            SldprtLossCode::DesignRevolveAxisLineInferred,
            "pick, as their axis, the line of their profile sketch that lies on the axis their \
             record stores; the decoder does not read which entity the record's axis reference \
             names",
            &self.inferred,
        );
        let derived = axis_lines(
            SldprtLossCode::DesignRevolveAxisDerived,
            "state, as their axis, a line of their profile sketch that lies on the axis the \
             decoder derived from the sketch's records or the solid's surfaces; no record stores \
             the axis",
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
                listed(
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
                listed(
                    self.off_plane
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        });
        [inferred, derived, differs, unchecked, sense, off_plane]
            .into_iter()
            .flatten()
            .collect()
    }
}

/// One note of `code` naming each of `revolves` with the line its axis picks
/// and, where several lines lie on the axis, how many. `what` says what they
/// state.
fn axis_lines(code: SldprtLossCode, what: &str, revolves: &[AxisPick]) -> Option<LossNote> {
    if revolves.is_empty() {
        return None;
    }
    Some(code.note(format!(
        "{} revolves {what}: {}",
        revolves.len(),
        listed(revolves.iter().map(|(feature, name, line, among)| {
            let among = if *among > 1 {
                format!(", one of {among} lines on the axis")
            } else {
                String::new()
            };
            format!(
                "{} ({}{among})",
                named(feature, name.as_deref()),
                line.as_str()
            )
        })),
    )))
}

pub(super) fn revolve(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let record = reader.record;
    let input = objects.revolutions.inputs.get(&record.id);
    let stored = input.and_then(RevolutionInput::turned_axis);
    let sensed = stored.is_some() && input.is_some_and(|input| input.sense.is_some());
    let profile = reader.profile_record();
    let sketch = reader.profile_sketch();
    // An axis that the profile's records give and that no line of the
    // sketch lies on yields to the one surface axis of the solid that does.
    let derived = match (&stored, profile, &sketch) {
        (None, Some(profile), Some(sketch)) => reader
            .derived_axis(profile, sketch)
            .filter(|axis| on_axis(axis, sketch, context).is_some_and(|lines| !lines.is_empty()))
            .or_else(|| surface_axis(sketch, context)),
        _ => None,
    };
    let solid = !reader.thin();
    let picks = sketch
        .as_ref()
        .and_then(|sketch| reader.profile(sketch, solid, |out| &mut out.revolves.profiles))
        .or_else(|| reader.profile_feature());
    let axis = reader.axis(
        stored.as_ref().or(derived.as_ref()),
        stored.is_some(),
        sketch.as_ref(),
    );
    let two_sided = record
        .properties
        .get("EndCondition")
        .is_some_and(|condition| condition.eq_ignore_ascii_case("TwoSided"));
    let has_second =
        record.parameters.contains_key("Angle2") || record.parameters.contains_key("D2");
    let symmetric = record
        .properties
        .get("EndCondition")
        .is_some_and(|condition| condition.eq_ignore_ascii_case("Symmetric"));
    let span = if symmetric {
        reader.unread("the symmetric extent of a revolve");
        None
    } else if two_sided && sensed {
        let second = reader
            .named_size("Angle2", &ANGLE, |value| {
                PositiveAngle::new(value).map(Angle::from)
            })
            .or_else(|| {
                reader.named_size("D2", &ANGLE, |value| {
                    PositiveAngle::new(value).map(Angle::from)
                })
            });
        if second.is_none() {
            reader.unread("the second direction of a revolve");
        }
        let end = if record.parameters.contains_key("Angle") || record.parameters.contains_key("D1")
        {
            match reader.turn(sensed) {
                Some(Span::Between { end, .. }) => end,
                _ => Box::new(Limit::Unread),
            }
        } else {
            reader.unread("the angle of a revolve");
            Box::new(Limit::Unread)
        };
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
    let adds = record.input_class.as_deref() == Some("moRevolution_c");
    let source_op = source_boolean(record);
    let output = match source_op {
        Some(SourceBoolean::NewBody) => SolidOutput {
            body: reader.form(false),
            boolean: Some(Boolean::NewBody),
        },
        Some(SourceBoolean::Apply(op)) => reader.output(false, Some(&op), adds),
        None => reader.output(false, objects.operations.get(&record.id), adds),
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

impl<'a> Reader<'a> {
    /// The span of a revolve, whose record stores its turn sense where it is
    /// `sensed`. A full turn is the same solid in either sense.
    fn turn(&mut self, sensed: bool) -> Option<Span<Angle>> {
        let Some((name, angle)) = self.angle() else {
            self.unread("the angle of a revolve");
            return Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Unread),
            });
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
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(end.map_or(Limit::Unread, Limit::Amount)),
        })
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
    /// turn.
    fn derived_axis(&self, profile: &str, sketch: &SketchId) -> Option<AxisValue> {
        let context = self.context;
        let read = context.read;
        read.record_of_id(profile)
            .filter(|record| is_profile_feature_object(record))?;
        let placed = PlacedProfile {
            record: profile,
            sketch,
            frame: context.stored.get(sketch)?.frame?,
            local: read.objects.witnessed.planes.principal(sketch).is_some(),
        };
        let full = self.angle().is_some_and(|(_, angle)| full_turn(angle));
        let surfaces = if full { context.surfaces } else { &[] };
        let lanes = read.lanes.iter();
        let lanes = lanes.filter(|lane| !is_supplemental_config_lane(lane));
        profile_axis(lanes, &placed, surfaces)
    }

    /// The axis `axis`, which a record stores where `stored`: its value, and a
    /// `Coincident` pick of the line of `sketch` that lies on it, a
    /// construction line before a profile line. A derived axis is stated
    /// only where such a line lies on it, and no axis is stated outside the
    /// plane of `sketch`.
    fn axis(
        &mut self,
        axis: Option<&AxisValue>,
        stored: bool,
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
        let mut construction = match lines.first() {
            Some((line, along)) => {
                let mut construction =
                    coincident(Self::picked(PickTarget::SketchEntity(line.id.clone())));
                if let [input] = construction.inputs.as_mut_slice() {
                    input.reversed = (!along).then_some(true);
                }
                let id = self.feature.id.clone();
                let pick = (id, self.feature.name.clone(), line.id.clone(), lines.len());
                let revolves = &mut self.out.revolves;
                if stored {
                    revolves.inferred.push(pick);
                    self.inferred("definition.operation.value.axis.inputs");
                } else {
                    revolves.derived.push(pick);
                    self.inferred("definition.operation.value.axis");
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

/// The lines of `sketch` that lie on `axis`, construction lines first, each
/// with whether it runs along the axis. `None` where the axis lies outside
/// the plane of the sketch.
fn on_axis<'a>(
    axis: &AxisValue,
    sketch: &SketchId,
    context: &'a Context<'_>,
) -> Option<Vec<(&'a SketchEntity<Planar>, bool)>> {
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
        .filter_map(|entity| Some((entity, frame.along(entity, &line)?)))
        .collect::<Vec<_>>();
    lines.sort_by_key(|(entity, _)| entity.construction != Some(true));
    Some(lines)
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
    for (point, unit) in context.surfaces.iter().filter_map(revolution_axis) {
        let direction = *unit.as_raw();
        if axis_in_plane(point, direction, origin, normal) != Some(true) {
            continue;
        }
        let line = Line {
            origin: Vector3::new(point.x, point.y, point.z),
            direction,
        };
        if found.as_ref().is_some_and(|axis| {
            let along = axis.direction.as_raw().cross(direction).norm();
            along <= EPS_REVOLVE_ANGLE_RAD
                && line.distance(Vector3::new(axis.origin.x, axis.origin.y, axis.origin.z))
                    <= LINEAR_RESOLUTION_MM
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

/// The axis of a surface of revolution: a point on it and its direction.
fn revolution_axis(
    surface: &Surface,
) -> Option<(cadmpeg_ir::math::Point3, cadmpeg_ir::units::UnitVector3)> {
    match &surface.geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
            Some((cylinder.origin().get(), *cylinder.frame().axis()))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
            Some((cone.origin().get(), *cone.frame().axis()))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
            Some((torus.center().get(), *torus.frame().axis()))
        }
        _ => None,
    }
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
    /// Whether every curve of `entities` lies on one side of `line` or on
    /// it; a circle or arc counts with its whole circle, and a point entity
    /// bounds nothing. `None` where an
    /// entity is a curve this does not bound or the frame is degenerate.
    fn one_side(&self, entities: &[&SketchEntity<Planar>], line: &Line) -> Option<bool> {
        let (u, normal) = (self.u?, self.normal?);
        let v = normal.cross(u);
        let place = |point: cadmpeg_ir::units::FinitePoint2| {
            let point = point.get();
            self.origin + u.scale(point.u) + v.scale(point.v)
        };
        let side = |point: Vector3| line.direction.cross(point - line.origin).dot(normal);
        let (mut positive, mut negative) = (false, false);
        let mut note = |value: f64| {
            positive |= value > LINEAR_RESOLUTION_MM;
            negative |= value < -LINEAR_RESOLUTION_MM;
        };
        for entity in entities {
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => curve,
                EntityDefinition::Defined { solved, .. } => solved.as_ref()?,
            };
            match curve {
                PlanarCurve::Point(_) => {}
                PlanarCurve::Line { start, end } => {
                    note(side(place(*start)));
                    note(side(place(*end)));
                }
                PlanarCurve::Circle { center, radius }
                | PlanarCurve::Arc { center, radius, .. } => {
                    let center = side(place(*center));
                    note(center + radius.get());
                    note(center - radius.get());
                }
                _ => return None,
            }
        }
        Some(!(positive && negative))
    }

    /// Whether the sketch line `entity` lies on `line`, both its ends within
    /// the linear resolution of it, and runs along its direction; `None`
    /// where it is no line or does not lie on it.
    fn along(&self, entity: &SketchEntity<Planar>, line: &Line) -> Option<bool> {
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
            .then(|| run.dot(line.direction) > 0.0)
    }
}
