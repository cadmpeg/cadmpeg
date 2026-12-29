// SPDX-License-Identifier: Apache-2.0
//! Joint links, motion studies, traces, and contacts of an assembly.
//!
//! A joint record holds its coordinates from its own angle and offset on,
//! and a neutral coordinate starts at the frames of the connectors.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, MotionStudyId};
use cadmpeg_ir::design::motion::{
    ContactMembers, ContactPurpose, ContactSet, JointTrack, MotionSegment, MotionStudy,
    MotionTrace, TracedMotion,
};
use cadmpeg_ir::design::ops::shared::{Cam, CamFollower, Coupling, DriveAxis, Joint, JointKind};
use cadmpeg_ir::design::selection::{
    OrderedSelection, PickContext, PickTarget, Picked, Picks, StepRef,
};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use serde_json::{Map, Value};

use super::assembly::joint_origin;
use super::expr::dimension;
use super::records::{number, own_name, restore, Left, Record, Written};
use crate::spelling;

/// The options of a coupling that its link states, beside the source of its
/// ratio.
const LINK_OPTIONS: &[&str] = &["offset_expr", "carried_cam"];

/// One coordinate of a joint record: its index, its value in neutral terms
/// where the record states zero, and whether it is an angle.
#[derive(Clone, Copy)]
struct Coordinate {
    index: usize,
    zero: f64,
    turns: bool,
}

pub(super) struct Motion<'a> {
    written: &'a Written<'a>,
    joints: BTreeMap<u64, &'a Value>,
    studies: BTreeMap<&'a MotionStudyId, usize>,
    assembly: Map<String, Value>,
}

/// Adds the 3D curve `name` through `points` to the sketch record `sketch`,
/// and gives the name it has there.
fn draw(document: &mut Value, sketch: u64, name: &str, points: &[FinitePoint3]) -> Option<String> {
    let feature = document
        .get_mut("features")?
        .as_array_mut()?
        .iter_mut()
        .find(|feature| feature.get("id").and_then(Value::as_u64) == Some(sketch))?;
    let record = feature.get_mut("sketch")?.as_object_mut()?;
    let mut name = name.to_owned();
    while ["points", "curves", "wires"]
        .iter()
        .filter_map(|list| record.get(*list)?.as_array())
        .flatten()
        .any(|entity| entity.get("id").and_then(Value::as_str) == Some(&name))
    {
        name.push('t');
    }
    let points: Vec<_> = points
        .iter()
        .map(|point| point.get())
        .map(|point| json!([point.x, point.y, point.z]))
        .collect();
    record
        .entry("wires")
        .or_insert_with(|| json!([]))
        .as_array_mut()?
        .push(json!({"id": name, "pts": points, "space": "world", "fit": points}));
    Some(name)
}

impl<'a> Motion<'a> {
    pub(super) fn new(written: &'a Written<'a>, joints: &'a [Value]) -> Self {
        Self {
            written,
            joints: joints
                .iter()
                .filter_map(|joint| Some((joint.get("id")?.as_u64()?, joint)))
                .collect(),
            studies: BTreeMap::new(),
            assembly: Map::new(),
        }
    }

    fn coordinate(&self, joint: u64, axis: DriveAxis) -> Result<Coordinate, String> {
        let record = self
            .joints
            .get(&joint)
            .ok_or("names a joint without a record")?;
        let number = |key: &str| record.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let turns = matches!(axis, DriveAxis::Rotation { .. });
        let (DriveAxis::Rotation { axis } | DriveAxis::Translation { axis }) = axis;
        let index = match (record.get("kind").and_then(Value::as_str), turns) {
            (Some("revolute" | "cylindrical"), true) | (Some("slider"), false) => 0,
            (Some("cylindrical"), false) => 1,
            _ => return Err("uses a motion that its joint does not leave".to_owned()),
        };
        if axis != FrameAxis::Z {
            return Err("uses a motion along an axis that no joint record has".to_owned());
        }
        Ok(Coordinate {
            index,
            zero: number(if turns { "angle" } else { "offset" }),
            turns,
        })
    }

    fn joint(&self, id: &FeatureId) -> Result<u64, String> {
        let joint = self.written.lineage.features.get(id).copied();
        joint
            .filter(|joint| self.joints.contains_key(joint))
            .ok_or_else(|| format!("names joint {id}, which has no record"))
    }

    /// The size that the record holds of `size`, and whether it is negative.
    fn size(&self, size: Option<&Dimension<Length>>) -> Result<Option<(String, bool)>, String> {
        let Some(size) = size else {
            return Ok(None);
        };
        let (size, negative) = match size {
            Dimension::Literal(length) => {
                let (length, negative) = (length.get().abs(), length.get() < 0.0);
                return Ok(Some((format!("{length} mm"), negative)));
            }
            Dimension::Parameter(id) => (self.written.parameter(id)?, false),
            Dimension::Negated(id) => (self.written.parameter(id)?, true),
        };
        Ok(Some((size.to_owned(), negative)))
    }

    fn coupled(&self, joint: &Joint) -> Result<[u64; 2], String> {
        let JointKind::Coupling { joints, .. } = &joint.kind else {
            return Err("is no coupling".to_owned());
        };
        if let Some(picks) = joints {
            let Picks::Named(picks) = &picks.picks else {
                return Err("couples joints that were not read".to_owned());
            };
            let [a, b] = picks.as_slice() else {
                return Err("does not couple two joints".to_owned());
            };
            let joint = |pick: &Picked| match &pick.target {
                PickTarget::Feature(id) | PickTarget::FeatureResult(id) => self.joint(id),
                _ => Err("couples something other than joints".to_owned()),
            };
            return Ok([joint(a)?, joint(b)?]);
        }
        let features = &self.written.ir.design.features;
        let mut own = features.iter().filter_map(|feature| {
            let FeatureOperation::Joint(known) = &feature.definition.operation else {
                return None;
            };
            let same = !matches!(known.kind, JointKind::Coupling { .. })
                && known.connectors == joint.connectors;
            same.then(|| self.joint(&feature.id).ok())?
        });
        let joint = own.next().ok_or("couples connectors that no joint has")?;
        Ok([joint; 2])
    }

    fn link(&self, joint: &Joint, suppressed: bool) -> Record {
        if suppressed {
            return Err("is suppressed, which a link cannot be".to_owned());
        }
        let JointKind::Coupling { coupling, .. } = &joint.kind else {
            return Err("is no coupling".to_owned());
        };
        let joints @ [a, b] = self.coupled(joint)?;
        let z = FrameAxis::Z;
        let turn = DriveAxis::Rotation { axis: z };
        let slide = DriveAxis::Translation { axis: z };
        let of = |axes: [DriveAxis; 2]| -> Result<[Coordinate; 2], String> {
            Ok([
                self.coordinate(joints[0], axes[0])?,
                self.coordinate(joints[1], axes[1])?,
            ])
        };
        let options = &joint.native_options;
        let stated_offset = number(options, "offset").unwrap_or(0.0);
        let reference = |ratio: Option<&Dimension<_>>| -> Result<Option<f64>, String> {
            let Some(ratio) = ratio else {
                return Ok(None);
            };
            let value = self.written.ir.dimension_value(ratio);
            let value: Option<cadmpeg_ir::scalar::FiniteReal> = value.ok().flatten();
            Ok(Some(value.ok_or("has a ratio without a value")?.get()))
        };
        let length = |size: Option<&Dimension<Length>>| {
            size.and_then(|size| self.written.ir.dimension_value(size).ok().flatten())
                .map(Length::get)
        };
        let mut lift = Vec::new();
        let mut left = Vec::new();
        let (axes, ratio, offset, mut source) = match coupling {
            Coupling::Linear {
                axes,
                ratio,
                offset,
            } => (of(*axes)?, ratio.get(), offset.get(), None),
            Coupling::Gear { ratio, radii } => {
                let [first, second] = [radii[0].as_ref(), radii[1].as_ref()];
                let ratio = match reference(ratio.as_ref())? {
                    Some(ratio) => ratio,
                    None => length(first)
                        .zip(length(second).filter(|second| *second != 0.0))
                        .map(|(first, second)| first / second)
                        .ok_or("states no ratio")?,
                };
                let internal = options.iter().any(|(name, option)| {
                    own_name(name) == Some("internal")
                        && matches!(
                            option,
                            cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(
                                true
                            ))
                        )
                });
                let sizes = self.size(first)?.zip(self.size(second)?);
                let source = match sizes {
                    Some(((ra, a_negative), (rb, b_negative))) => {
                        let opposed = a_negative != b_negative;
                        json!({
                            "type": "gear", "ra": ra, "rb": rb, "internal": internal,
                            "reverse": opposed == internal,
                        })
                    }
                    // Any two lengths in their proportion state the ratio.
                    None => json!({
                        "type": "gear", "ra": format!("{} mm", ratio.abs()), "rb": "1 mm",
                        "internal": internal, "reverse": (ratio < 0.0) == internal,
                    }),
                };
                (of([turn, turn])?, ratio, stated_offset, Some(source))
            }
            Coupling::RackPinion {
                ratio,
                pitch_radius,
            } => {
                let turned = reference(ratio.as_ref())?.filter(|ratio| *ratio != 0.0);
                let travel = turned
                    .map(|turned| 1.0 / turned)
                    .or_else(|| length(pitch_radius.as_ref()))
                    .ok_or("states no ratio")?;
                let (radius, reverse) = self
                    .size(pitch_radius.as_ref())?
                    .unwrap_or_else(|| (format!("{} mm", travel.abs()), travel < 0.0));
                let source = json!({"type": "rack_pinion", "radius": radius, "reverse": reverse});
                (of([turn, slide])?, travel, stated_offset, Some(source))
            }
            Coupling::Screw { pitch } => {
                let value = length(pitch.as_ref()).ok_or("states no pitch")?;
                let (pitch, reverse) = self.size(pitch.as_ref())?.ok_or("states no pitch")?;
                let source = json!({"type": "screw", "pitch": pitch, "reverse": reverse});
                (of([turn, slide])?, value / TAU, stated_offset, Some(source))
            }
            Coupling::Cam(cam) => {
                let axes = of([turn, cam.axis])?;
                if axes[0].zero != 0.0 {
                    return Err("has a cam on a joint with an angle of its own".to_owned());
                }
                lift = cam
                    .lift
                    .iter()
                    .map(|value| value.get() - stated_offset)
                    .collect();
                let source = self.cam(cam, &mut left)?;
                (axes, 1.0, stated_offset, Some(source))
            }
            Coupling::Belt { .. } => return Err("is a belt, which has no record".to_owned()),
            Coupling::Native(name) => return Err(format!("is a {name}, which has no record")),
        };
        let [first, second] = axes;
        let turned = if lift.is_empty() {
            ratio * first.zero
        } else {
            0.0
        };
        let mut record = json!({
            "a": a, "ia": first.index, "b": b, "ib": second.index, "ratio": ratio,
            "offset": offset - second.zero + turned,
        });
        if !lift.is_empty() {
            record["lift"] = json!(lift);
        }
        let known = ["offset", "internal"];
        let (link, inside): (Vec<_>, Vec<_>) = options
            .iter()
            .chain(&joint.source_settings)
            .filter(|(name, _)| own_name(name).is_none_or(|name| !known.contains(&name)))
            .partition(|(name, _)| {
                source.is_none() || own_name(name).is_some_and(|name| LINK_OPTIONS.contains(&name))
            });
        restore(link, &mut record, |_| true, &mut left);
        if let Some(source) = &mut source {
            restore(inside, source, |_| true, &mut left);
            record["coupling"] = source.take();
        }
        Ok((record, left))
    }

    fn cam(&self, cam: &Cam, left: &mut Vec<String>) -> Result<Value, String> {
        let profile = cam.profile.as_ref().ok_or("has a cam without a profile")?;
        let follower = match &cam.follower {
            CamFollower::Knife => json!({"type": "knife"}),
            CamFollower::Flat => json!({"type": "flat"}),
            CamFollower::Roller { radius } => {
                let radius = radius.as_ref().ok_or("has a roller without a radius")?;
                let names = &self.written.lineage.parameters;
                let radius = dimension(Some(radius), names, PositiveLength::get, " mm")
                    .map_err(|error| error.to_string())?;
                json!({"type": "roller", "radius": radius})
            }
            CamFollower::Unread => {
                left.push("follower".to_owned());
                json!({"type": "knife"})
            }
        };
        let mut record = json!({
            "type": "cam", "profile": self.profile(profile)?, "follower": follower,
            "reverse": cam.reversed,
        });
        if let Some(tip) = &cam.tip {
            record["tip"] = joint_origin(tip, self.written.assembly)?;
        }
        Ok(record)
    }

    fn profile(&self, profile: &OrderedSelection) -> Result<Value, String> {
        let unwritten = "has a cam whose profile is on no written sketch";
        let (_, entities, sketch) =
            super::extrude::picked_sketch(self.written.ir, self.written.lineage, profile)
                .map_err(|_| unwritten)?;
        let Picks::Named(picks) = &profile.picks else {
            return Err(unwritten.to_owned());
        };
        let mut curves = Vec::new();
        for pick in picks.as_slice() {
            match &pick.target {
                PickTarget::Sketch(_) if picks.as_slice().len() == 1 => {}
                PickTarget::SketchEntity(entity) => curves.push(
                    entities
                        .0
                        .get(entity)
                        .and_then(|entity| entity.curve_id.clone())
                        .ok_or(unwritten)?,
                ),
                _ => return Err(unwritten.to_owned()),
            }
        }
        let mut record = json!({"type": "sketch", "sketch": sketch});
        if !curves.is_empty() {
            record["curves"] = json!(curves);
        }
        Ok(record)
    }

    /// Writes the couplings of the features `items`, each with whether it is
    /// suppressed. The result names those that have a record.
    pub(super) fn links<'f>(
        &mut self,
        items: impl IntoIterator<Item = (&'f FeatureId, &'f Joint, bool)>,
        left: &mut Left,
    ) -> Vec<&'f FeatureId> {
        let mut records = Vec::new();
        let mut written = Vec::new();
        for (id, joint, suppressed) in items {
            if let Some(record) = left.keep(id.as_str(), self.link(joint, suppressed)) {
                records.push(record);
                written.push(id);
            }
        }
        self.put("links", records);
        written
    }

    fn put(&mut self, key: &str, records: Vec<Value>) {
        if !records.is_empty() {
            self.assembly.insert(key.to_owned(), Value::Array(records));
        }
    }

    fn track(&self, track: &JointTrack, left: &mut Vec<String>) -> Result<Value, String> {
        let joint = self.joint(&track.joint)?;
        let coordinate = self.coordinate(joint, track.axis)?;
        let points: Vec<_> = track
            .keys
            .iter()
            .map(|key| json!([key.step.get(), key.value.get() - coordinate.zero]))
            .collect();
        let mut record = json!({"joint": joint, "index": coordinate.index, "points": points});
        let mut expressions = Vec::new();
        for key in &track.keys {
            let text = key
                .expression
                .as_ref()
                .map(|text| self.written.expression(text));
            expressions.push(match text {
                Some(Ok(text)) if coordinate.zero == 0.0 => Some(text),
                None => None,
                Some(_) => {
                    left.push(format!("the expression of a key of {}", track.joint));
                    None
                }
            });
        }
        if expressions.iter().any(Option::is_some) {
            record["exprs"] = json!(expressions);
        }
        let mut easings = Vec::new();
        let mut curves = Vec::new();
        for segment in &track.segments {
            let (easing, curve) = match segment {
                MotionSegment::Formula { text, easing } => (
                    easing.as_ref().map(NonBlankString::as_str),
                    Some(text.as_str()),
                ),
                MotionSegment::Native { name } => (Some(name.as_str()), None),
                segment => (spelling::name(spelling::EASINGS, segment), None),
            };
            easings.push(easing.unwrap_or("linear"));
            curves.push(curve);
        }
        if easings.iter().any(|easing| *easing != "linear") {
            record["easings"] = json!(easings);
        }
        if curves.iter().any(Option::is_some) {
            record["curves"] = json!(curves);
        }
        Ok(record)
    }

    fn study(&self, study: &MotionStudy, id: usize) -> Record {
        self.written.of_root(&study.scope)?;
        let mut left = Vec::new();
        let mut keys = Vec::new();
        for track in &study.joints {
            match self.track(track, &mut left) {
                Ok(record) => keys.push(record),
                Err(reason) => left.push(format!("a track, which {reason}")),
            }
        }
        let mut params = Vec::new();
        for key in &study.parameters {
            let record = || -> Result<Value, String> {
                Ok(json!({
                    "step": key.step, "name": self.written.parameter(&key.parameter)?,
                    "value": self.written.expression(&key.value)?,
                }))
            };
            match record() {
                Ok(record) => params.push(record),
                Err(reason) => left.push(format!("a parameter key, which {reason}")),
            }
        }
        // The document has no table of configurations that a key could name.
        if !study.configurations.is_empty() {
            left.push("configuration keys".to_owned());
        }
        if study.step_duration.is_some() {
            left.push("step duration".to_owned());
        }
        let name = study.name.as_ref().map(|name| name.as_str().to_owned());
        let mut record = json!({
            "id": id, "name": name.unwrap_or_else(|| format!("Motion Study{id}")),
            "steps": study.steps, "keys": keys,
        });
        if !params.is_empty() {
            record["params"] = json!(params);
        }
        restore(&study.native_options, &mut record, |_| true, &mut left);
        Ok((record, left))
    }

    pub(super) fn studies(&mut self, left: &mut Left) {
        let mut records = Vec::new();
        for (study, id) in self.written.ir.design.motion_studies.iter().zip(1_usize..) {
            if let Some(record) = left.keep(study.id.as_str(), self.study(study, id)) {
                records.push(record);
                self.studies.insert(&study.id, id);
            }
        }
        self.put("studies", records);
    }

    fn trace(&self, trace: &MotionTrace) -> Record {
        self.written.of_root(&trace.scope)?;
        if trace.positions.is_empty() {
            return Err("states no points of its curve".to_owned());
        }
        let sketches = &self.written.ir.design.sketches;
        let sketch = sketches
            .iter()
            .find(|sketch| sketch.id == trace.sketch)
            .ok_or("draws in a sketch that has no record")?;
        let motion = match &trace.motion {
            TracedMotion::Joint {
                joint,
                axis,
                from,
                to,
            } => {
                let joint = self.joint(joint)?;
                let coordinate = self.coordinate(joint, *axis)?;
                let end = |value: f64| {
                    let value = value - coordinate.zero;
                    let unit = if coordinate.turns { "rad" } else { "mm" };
                    format!("{value} {unit}")
                };
                json!({
                    "type": "joint", "joint": joint, "index": coordinate.index,
                    "from": end(from.get()), "to": end(to.get()),
                })
            }
            TracedMotion::Study { study } => json!({
                "type": "study",
                "study": self.studies.get(study).ok_or("follows a study that has no record")?,
            }),
        };
        let mut record = json!({
            "sketch": self.written.feature(&sketch.owner)?, "wire": trace.curve.as_str(),
            "occurrence": self.written.path(&trace.path)?,
            "point": joint_origin(&trace.point, self.written.assembly)?,
            "motion": motion, "samples": trace.samples, "seeds": [],
        });
        let mut left = Vec::new();
        // The values name joints and parameters of the design that was read.
        let holds = |name: &str| !["seeds", "from", "to"].contains(&name);
        restore(&trace.native_options, &mut record, holds, &mut left);
        Ok((record, left))
    }

    pub(super) fn traces(&mut self, document: &mut Value, left: &mut Left) {
        let mut records = Vec::new();
        for trace in &self.written.ir.design.motion_traces {
            let record = self.trace(trace).and_then(|(mut record, unwritten)| {
                let sketch = record["sketch"].as_u64();
                let drawn = sketch.and_then(|sketch| {
                    draw(document, sketch, trace.curve.as_str(), &trace.positions)
                });
                record["wire"] = json!(drawn.ok_or("draws in a sketch that has no record")?);
                Ok((record, unwritten))
            });
            records.extend(left.keep(trace.id.as_str(), record));
        }
        self.put("traces", records);
    }

    fn occurrence(&self, pick: &Picked) -> Result<u64, String> {
        let (PickTarget::Component, Some(PickContext::Occurrence(steps))) =
            (&pick.target, &pick.context)
        else {
            return Err("picks something other than a placed part".to_owned());
        };
        let last = steps.0.last().map(|step| &step.occurrence);
        let Some(StepRef::Occurrence(id)) = last else {
            return Err("picks a part that has no record".to_owned());
        };
        self.written
            .assembly
            .occurrences
            .get(id)
            .copied()
            .ok_or_else(|| "picks a part that has no record".to_owned())
    }

    fn stop(&self, set: &ContactSet, id: usize, enabled: bool) -> Record {
        let ContactMembers::Selected(members) = &set.members else {
            return Err("holds every part".to_owned());
        };
        let Picks::Named(picks) = &members.picks else {
            return Err("picks parts that were not read".to_owned());
        };
        let parts = picks
            .as_slice()
            .iter()
            .map(|pick| self.occurrence(pick))
            .collect::<Result<Vec<_>, _>>()?;
        let suppressed = if enabled {
            !set.active
        } else {
            let stated = set
                .native_options
                .iter()
                .find(|(name, _)| own_name(name) == Some("suppressed"));
            !matches!(
                stated,
                Some((
                    _,
                    cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(false))
                ))
            )
        };
        let name = set.name.as_ref().map(|name| name.as_str().to_owned());
        let mut record = json!({
            "id": id, "name": name.unwrap_or_else(|| format!("Contact Set{id}")),
            "occurrences": parts, "suppressed": suppressed,
        });
        let mut left = Vec::new();
        let options = set
            .native_options
            .iter()
            .filter(|(name, _)| own_name(name) != Some("suppressed"));
        restore(options, &mut record, |_| true, &mut left);
        if set.reason.is_some() {
            left.push("reason".to_owned());
        }
        Ok((record, left))
    }

    fn intended(&self, set: &ContactSet) -> Record {
        let ContactMembers::Selected(members) = &set.members else {
            return Err("holds every part".to_owned());
        };
        let sides = match &members.picks {
            Picks::Named(picks) => picks
                .as_slice()
                .iter()
                .map(|pick| match &pick.target {
                    PickTarget::FeatureResult(feature) => {
                        let bodies = &self.written.lineage.feature_bodies;
                        let body = bodies.get(feature).ok_or("picks a body without a record")?;
                        Ok(json!({"body": body}))
                    }
                    _ => Ok(json!({"occurrence": self.occurrence(pick)?})),
                })
                .collect::<Result<Vec<_>, String>>()?,
            _ => return Err("picks parts that were not read".to_owned()),
        };
        let [a, b] = sides.as_slice() else {
            return Err("does not pick two parts".to_owned());
        };
        let reason = set.reason.as_ref().map(NonBlankString::as_str);
        let mut record = json!({"a": a, "b": b, "reason": reason.unwrap_or_default()});
        let mut left = Vec::new();
        restore(&set.native_options, &mut record, |_| true, &mut left);
        Ok((record, left))
    }

    pub(super) fn contacts(&mut self, left: &mut Left) {
        let sets = &self.written.ir.design.contact_sets;
        let stops = |set: &&ContactSet| set.purpose == ContactPurpose::Stop;
        let enabled = sets.iter().filter(stops).any(|set| set.active);
        let mut all = false;
        let (mut stopping, mut intended) = (Vec::new(), Vec::new());
        for (set, id) in sets.iter().zip(1_usize..) {
            let own = self.written.of_root(&set.scope);
            let record = match (set.purpose, &set.members) {
                _ if own.is_err() => own.map(|()| (Value::Null, Vec::new())),
                (ContactPurpose::Stop, ContactMembers::All) => {
                    all |= set.active == enabled;
                    if set.active != enabled {
                        left.keep(
                            set.id.as_str(),
                            Err("is off where others are on".to_owned()),
                        );
                    }
                    continue;
                }
                (ContactPurpose::Stop, _) => self.stop(set, id, enabled),
                (ContactPurpose::Intended, _) => self.intended(set),
            };
            let Some(record) = left.keep(set.id.as_str(), record) else {
                continue;
            };
            match set.purpose {
                ContactPurpose::Stop => stopping.push(record),
                ContactPurpose::Intended => intended.push(record),
            }
        }
        self.put("contact_sets", stopping);
        self.put("intended_contacts", intended);
        for (key, stated) in [("contact_enabled", enabled), ("contact_all", all)] {
            if stated {
                self.assembly.insert(key.to_owned(), json!(true));
            }
        }
    }

    /// Adds the records to the `assembly` section of `document`.
    pub(super) fn finish(self, document: &mut Value) {
        if self.assembly.is_empty() {
            return;
        }
        if document.get("assembly").is_none() {
            document["assembly"] = json!({});
        }
        if let Some(section) = document["assembly"].as_object_mut() {
            section.extend(self.assembly);
        }
    }
}
