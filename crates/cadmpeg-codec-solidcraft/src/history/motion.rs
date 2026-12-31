// SPDX-License-Identifier: Apache-2.0
//! Joint links, motion studies, traces, and contacts of an assembly.
//!
//! A joint's coordinate is measured from the frames of its connectors, so it
//! is the stored value plus the joint's own angle or offset.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::motion::{
    ConfigurationKey, ContactMembers, ContactPurpose, ContactSet, JointTrack, MotionKey,
    MotionSegment, MotionStudy, MotionTrace, ParameterKey, TracedMotion,
};
use cadmpeg_ir::design::ops::shared::{
    Cam, CamFollower, Coupling, DriveAxis, Joint, JointConnector, JointKind,
};
use cadmpeg_ir::design::options::{state_option, NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, OrderedSelection, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use serde_json::{Map, Value};

use super::expr::{Kind, Owned};
use super::fields::Fields;
use super::records::{Decoded, Records};
use super::{bind, make};
use crate::spelling;

const SECTION: &str = "assembly";

/// The lists of an `assembly` section that this module reads.
pub(super) const MEMBERS: &[&str] = &[
    "links",
    "studies",
    "traces",
    "contact_sets",
    "intended_contacts",
];

/// A joint that has a design feature, by its record and connectors.
pub(super) struct KnownJoint<'a> {
    pub(super) record: &'a Value,
    pub(super) connectors: [JointConnector; 2],
}

/// The parts of the assembly that its other records name.
pub(super) struct Mechanism<'a> {
    pub(super) records: &'a Records<'a>,
    pub(super) joints: BTreeMap<u64, KnownJoint<'a>>,
    /// The connector of a stored joint origin.
    pub(super) connector: &'a dyn Fn(&Value) -> Option<JointConnector>,
    /// The points that a curve of a sketch runs through.
    pub(super) wire: &'a dyn Fn(u64, &str) -> Option<Vec<FinitePoint3>>,
    /// The path to the first placement of an occurrence.
    pub(super) path: &'a dyn Fn(u64) -> Option<OccurrencePath>,
}

/// What an `assembly` section states beside its joints.
#[derive(Debug, Default)]
pub(super) struct Motions {
    pub(super) couplings: Decoded<Feature>,
    /// The parameters that the couplings own.
    pub(super) formulas: Vec<Owned>,
    pub(super) studies: Decoded<MotionStudy>,
    pub(super) traces: Decoded<MotionTrace>,
    pub(super) contacts: Decoded<ContactSet>,
}

/// One coordinate of a joint: its freedom, and its value where the stored
/// value is zero.
#[derive(Clone, Copy)]
struct Coordinate {
    axis: DriveAxis,
    zero: f64,
}

impl Coordinate {
    fn turns(self) -> bool {
        matches!(self.axis, DriveAxis::Rotation { .. })
    }

    fn kind(self) -> Kind {
        if self.turns() {
            Kind::Angle
        } else {
            Kind::Length
        }
    }
}

fn section_list<'a>(assembly: &'a Map<String, Value>, key: &str) -> &'a [Value] {
    assembly
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// States `value` under `key`, and returns whether `options` now hold it.
fn option(options: &mut NativeOptions, key: &str, value: NativeOption) -> bool {
    make::codec_name(key).is_none_or(|name| state_option(options, name, value))
}

/// States the options `from` in `options`, and names in `omitted` each key
/// that holds another value.
fn merge(options: &mut NativeOptions, from: NativeOptions, omitted: &mut Vec<String>) {
    for (name, value) in from {
        let key = name.to_string();
        if !state_option(options, name, value) {
            omitted.push(key);
        }
    }
}

impl Mechanism<'_> {
    fn coordinate(&self, joint: &Value, index: Option<&Value>) -> Option<(u64, Coordinate)> {
        let id = joint.as_u64()?;
        let record = self.joints.get(&id)?.record;
        let index = index.map_or(Some(0), Value::as_u64)?;
        let number = |key: &str| record.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let turn = Coordinate {
            axis: DriveAxis::Rotation { axis: FrameAxis::Z },
            zero: number("angle"),
        };
        let slide = Coordinate {
            axis: DriveAxis::Translation { axis: FrameAxis::Z },
            zero: number("offset"),
        };
        let coordinate = match (record.get("kind")?.as_str()?, index) {
            ("revolute" | "cylindrical", 0) => turn,
            ("slider", 0) | ("cylindrical", 1) => slide,
            _ => return None,
        };
        Some((id, coordinate))
    }

    /// The length that a coupling's size states.
    fn size(&self, value: &Value, reversed: bool) -> Option<Dimension<Length>> {
        let length = bind::signed_length(self.records.scope, value)?;
        if !reversed {
            return Some(length);
        }
        Some(match length {
            Dimension::Literal(length) => Dimension::Literal(Length::new(-length.get())?),
            Dimension::Parameter(id) => Dimension::Negated(id),
            Dimension::Negated(id) => Dimension::Parameter(id),
        })
    }

    fn profile(&self, record: &Value) -> Option<OrderedSelection> {
        let stated = || -> Option<OrderedSelection> {
            let sketch = record.get("sketch")?.as_u64()?;
            let known = self.records.sketches.get(&sketch)?;
            let curves = record
                .get("curves")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            if curves.is_empty() {
                let id = make::sketch_id(&sketch.to_string());
                return Some(Selection::one(
                    Anchor::Current,
                    Picked::new(PickTarget::Sketch(id)),
                ));
            }
            let picks = curves
                .iter()
                .map(|curve| {
                    let curve = curve.as_str()?;
                    known.entities.contains(curve).then(|| {
                        Picked::new(PickTarget::SketchEntity(make::entity_id(&format!(
                            "{sketch}:{curve}"
                        ))))
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Selection::named(Anchor::Current, picks).ok()
        };
        stated().or_else(|| {
            Some(Selection {
                native: vec![record.to_string()].try_into().ok(),
                ..Selection::new(Anchor::Current, Picks::Unread)
            })
        })
    }

    /// The joint that `record` couples two others by. The second coordinate
    /// is `ratio` times the first, plus `offset`.
    fn link(&self, key: &str, record: &Value) -> Option<(Feature, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let (a, first) = self.coordinate(fields.get("a")?, fields.get("ia"))?;
        let (b, second) = self.coordinate(fields.get("b")?, fields.get("ib"))?;
        fields.skip(&["a", "ia", "b", "ib"]);
        let ratio = fields.take("ratio", Value::as_f64)?;
        let shift = fields.take("offset", Value::as_f64).unwrap_or(0.0) + second.zero;
        let mut offset = shift - ratio * first.zero;
        let mut order = [a, b];
        let mut options = NativeOptions::new();
        let mut omitted = Vec::new();
        let coupling = match fields.get("coupling") {
            None if fields.flag("carried_cam") => return None,
            None => Coupling::Linear {
                axes: [first.axis, second.axis],
                ratio: FiniteReal::new(ratio)?,
                offset: FiniteReal::new(offset)?,
            },
            Some(stated) => {
                fields.skip(&["coupling"]);
                let own = &mut Fields::of(stated);
                let kind = own.take("type", Value::as_str)?;
                let reversed = own.flag("reverse");
                let coupling = match kind {
                    "gear" if first.turns() && second.turns() => {
                        let internal = own.flag("internal");
                        if internal {
                            option(
                                &mut options,
                                "internal",
                                NativeOption::Bool(Dimension::Literal(true)),
                            );
                        }
                        Coupling::Gear {
                            ratio: Some(Dimension::Literal(FiniteReal::new(ratio)?)),
                            radii: [
                                own.take("ra", |size| self.size(size, false)),
                                own.take("rb", |size| self.size(size, internal == reversed)),
                            ],
                        }
                    }
                    "rack_pinion" if first.turns() != second.turns() && ratio != 0.0 => {
                        // The relation from the pinion to the rack.
                        let turned = if first.turns() {
                            1.0 / ratio
                        } else {
                            order = [b, a];
                            offset = -offset / ratio;
                            ratio
                        };
                        Coupling::RackPinion {
                            ratio: Some(Dimension::Literal(FiniteReal::new(turned)?)),
                            pitch_radius: own.take("radius", |size| self.size(size, reversed)),
                        }
                    }
                    "screw" if first.turns() && !second.turns() => Coupling::Screw {
                        pitch: own
                            .take("pitch", |size| self.size(size, reversed))
                            .or_else(|| make::length(ratio * TAU)),
                    },
                    "cam" if first.turns() && first.zero == 0.0 => {
                        // A cam whose lift is not computed leaves it out.
                        let lift = match fields.get("lift") {
                            Some(_) => fields
                                .all("lift", |value| FiniteReal::new(value.as_f64()? + shift))?,
                            None => Vec::new(),
                        };
                        // The lift is computed again, so what it is measured
                        // from is stated beside it.
                        offset = shift;
                        let follower = own.take("follower", |follower| {
                            Some(match follower.get("type")?.as_str()? {
                                "knife" => CamFollower::Knife,
                                "flat" => CamFollower::Flat,
                                "roller" => CamFollower::Roller {
                                    radius: Some(bind::positive_length(
                                        self.records.scope,
                                        follower.get("radius")?,
                                    )?),
                                },
                                _ => return None,
                            })
                        });
                        let mut cam = Cam::new(
                            follower.unwrap_or(CamFollower::Unread),
                            second.axis,
                            reversed,
                        );
                        cam.lift = lift;
                        cam.profile = own.take("profile", |profile| self.profile(profile));
                        cam.tip = own.take("tip", |tip| (self.connector)(tip));
                        Coupling::Cam(Box::new(cam))
                    }
                    _ => return None,
                };
                let stated = own.rest();
                merge(&mut options, stated.options, &mut omitted);
                omitted.extend(stated.omitted);
                if offset != 0.0 {
                    let offset =
                        if matches!(second.axis, DriveAxis::Rotation { .. }) == (order == [a, b]) {
                            NativeOption::Angle(make::angle(offset)?)
                        } else {
                            NativeOption::Length(make::length(offset)?)
                        };
                    if !option(&mut options, "offset", offset) {
                        omitted.push("offset".to_owned());
                    }
                }
                coupling
            }
        };
        let stated = fields.rest();
        merge(&mut options, stated.options, &mut omitted);
        omitted.extend(stated.omitted);
        let (connectors, joints) = if a == b {
            (self.joints.get(&a)?.connectors.clone(), None)
        } else {
            let picks = order.map(|joint| {
                Picked::new(PickTarget::Feature(make::feature_id(&format!(
                    "joint:{joint}"
                ))))
            });
            let member = |joint: u64, other: u64| {
                let known = self.joints.get(&joint)?;
                let on = |record: &Value, side: &str| record.get(side)?.get("occurrence").cloned();
                let shared = |side| {
                    let other = self.joints.get(&other).map(|other| other.record);
                    let part = on(known.record, side);
                    ["a", "b"]
                        .iter()
                        .any(|of| other.and_then(|other| on(other, of)) == part)
                };
                let [first, second] = &known.connectors;
                Some(
                    if shared("b") && !shared("a") {
                        first
                    } else {
                        second
                    }
                    .clone(),
                )
            };
            (
                // The part of each joint that the other joint does not hold.
                [member(order[0], order[1])?, member(order[1], order[0])?],
                Some(Selection::named(Anchor::Current, picks.into()).ok()?),
            )
        };
        let joint = Joint {
            native_options: options,
            ..Joint::new(connectors, JointKind::Coupling { coupling, joints })
        };
        Some((
            Feature::new(
                make::feature_id(key),
                cadmpeg_ir::design::feature::FeatureDefinition::new(FeatureOperation::Joint(
                    Box::new(joint),
                )),
            ),
            omitted,
        ))
    }

    fn track(&self, record: &Value, steps: u32) -> Option<(JointTrack, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let (joint, coordinate) = self.coordinate(fields.get("joint")?, fields.get("index"))?;
        fields.skip(&["joint", "index"]);
        let mut track =
            JointTrack::new(make::feature_id(&format!("joint:{joint}")), coordinate.axis);
        let points = fields.all("points", |point| {
            let [step, value] = point.as_array()?.as_slice() else {
                return None;
            };
            Some((step.as_f64()?, value.as_f64()?))
        })?;
        let ordered = points.windows(2).all(|pair| pair[0].0 <= pair[1].0);
        let placed = points
            .iter()
            .all(|(step, _)| (0.0..=f64::from(steps)).contains(step));
        if points.is_empty() || !ordered || !placed {
            return None;
        }
        let texts = |value: &Value| -> Option<Vec<Option<String>>> {
            cadmpeg_core::serde_erase::json::from_value(value.clone()).ok()
        };
        // An expression gives the stored value, so it stays with the source
        // where the joint's coordinate differs from it.
        let expressions = if coordinate.zero == 0.0 {
            fields.take("exprs", texts).unwrap_or_default()
        } else {
            Vec::new()
        };
        for (index, (step, value)) in points.iter().enumerate() {
            let mut key = MotionKey::new(
                FiniteReal::new(*step)?,
                FiniteReal::new(value + coordinate.zero)?,
            );
            key.expression = expressions
                .get(index)
                .and_then(Option::as_deref)
                .filter(|text| !text.trim().is_empty())
                .map(|text| self.records.expression(text, coordinate.kind()));
            track.keys.push(key);
        }
        let easings = fields
            .all("easings", |easing| make::text(easing.as_str()?))
            .unwrap_or_default();
        let curves = fields.take("curves", texts).unwrap_or_default();
        for (index, _) in points.windows(2).enumerate() {
            let easing = easings.get(index);
            let formula = curves
                .get(index)
                .and_then(|curve| make::text(curve.as_deref()?));
            track.segments.push(match (formula, easing) {
                (Some(text), easing) => MotionSegment::Formula {
                    text,
                    easing: easing.cloned(),
                },
                (None, None) => MotionSegment::Linear,
                (None, Some(name)) => spelling::value(spelling::EASINGS, name.as_str())
                    .unwrap_or_else(|| MotionSegment::Native { name: name.clone() }),
            });
        }
        let left = fields.rest();
        let mut unread: Vec<String> = left.omitted;
        unread.extend(left.options.keys().map(|name| name.as_str().to_owned()));
        Some((track, unread))
    }

    /// A study whose keys do not all read is no motion of the source, so it
    /// does not read.
    fn study(&self, record: &Value) -> Option<(MotionStudy, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let id = fields.take("id", Value::as_u64)?;
        let steps = fields.count("steps")?;
        let mut study = MotionStudy::new(
            make::study_id(&id.to_string()),
            self.records.root.clone(),
            steps,
        );
        study.name = fields.text("name");
        let mut unread = Vec::new();
        let mut driven = BTreeSet::new();
        for record in list_of(fields.get("keys")) {
            let (track, left) = self.track(record, steps)?;
            if !driven.insert((track.joint.clone(), track.axis)) {
                return None;
            }
            unread.extend(left);
            study.joints.push(track);
        }
        for record in list_of(fields.get("configs")) {
            study.configurations.push(ConfigurationKey {
                step: step(record, steps)?,
                configuration: ConfigurationRef::Named(make::text(
                    record.get("config")?.as_str()?,
                )?),
            });
        }
        for record in list_of(fields.get("params")) {
            let (parameter, kind) = self.records.parameter(record.get("name")?)?;
            study.parameters.push(ParameterKey {
                step: step(record, steps)?,
                parameter,
                value: self
                    .records
                    .expression(record.get("value")?.as_str()?, kind),
            });
        }
        study.configurations.sort_by_key(|key| key.step);
        study.parameters.sort_by_key(|key| key.step);
        fields.skip(&["keys", "configs", "params"]);
        let left = fields.rest();
        study.native_options = left.options;
        unread.extend(left.omitted);
        Some((study, unread))
    }

    fn trace(
        &self,
        index: usize,
        record: &Value,
        studies: &Decoded<MotionStudy>,
    ) -> Option<(MotionTrace, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let sketch = fields
            .take("sketch", Value::as_u64)
            .filter(|sketch| self.records.sketches.contains_key(sketch))?;
        let mut bounds = NativeOptions::new();
        let motion = fields.take("motion", |motion| {
            Some(match motion.get("type")?.as_str()? {
                "joint" => {
                    let (joint, coordinate) =
                        self.coordinate(motion.get("joint")?, motion.get("index"))?;
                    let mut bound = |key: &str| {
                        let stated = motion.get(key)?;
                        if let Some(text) = stated.as_str() {
                            if !self.records.scope.references(text).is_empty() {
                                option(&mut bounds, key, NativeOption::text(text));
                            }
                        }
                        let value = self.records.scope.eval_json(stated, coordinate.kind())?;
                        FiniteReal::new(value + coordinate.zero)
                    };
                    TracedMotion::Joint {
                        joint: make::feature_id(&format!("joint:{joint}")),
                        axis: coordinate.axis,
                        from: bound("from")?,
                        to: bound("to")?,
                    }
                }
                "study" => {
                    let study = make::study_id(&motion.get("study")?.as_u64()?.to_string());
                    studies
                        .records
                        .iter()
                        .any(|(known, _)| known.id == study)
                        .then_some(TracedMotion::Study { study })?
                }
                _ => return None,
            })
        })?;
        let curve = fields.text("wire")?;
        let positions = (self.wire)(sketch, curve.as_str());
        let mut trace = MotionTrace::new(
            make::trace_id(&index.to_string()),
            self.records.root.clone(),
            make::sketch_id(&sketch.to_string()),
            curve,
            fields.take("occurrence", |path| self.records.path(path))?,
            fields.take("point", |origin| (self.connector)(origin))?,
            motion,
        );
        trace.samples = fields.count("samples").filter(|samples| *samples > 0);
        let left = fields.rest();
        trace.native_options = left.options;
        let mut omitted = left.omitted;
        merge(&mut trace.native_options, bounds, &mut omitted);
        match positions {
            Some(positions) => trace.positions = positions,
            None => omitted.push("curve".to_owned()),
        }
        Some((trace, omitted))
    }

    fn contact_set(&self, record: &Value, enabled: bool) -> Option<(ContactSet, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let id = fields.take("id", Value::as_u64)?;
        let picks = fields.all("occurrences", |occurrence| {
            Some(Picked::component((self.path)(occurrence.as_u64()?)?))
        })?;
        let suppressed = fields.flag("suppressed");
        let mut set = ContactSet::new(
            make::contact_id(&id.to_string()),
            self.records.root.clone(),
            ContactPurpose::Stop,
            ContactMembers::Selected(Selection::named(Anchor::Current, picks).ok()?),
            enabled && !suppressed,
        );
        set.name = fields.text("name");
        let left = fields.rest();
        set.native_options = left.options;
        if !enabled {
            option(
                &mut set.native_options,
                "suppressed",
                NativeOption::Bool(Dimension::Literal(suppressed)),
            );
        }
        Some((set, left.omitted))
    }

    fn intended_contact(&self, index: usize, record: &Value) -> Option<(ContactSet, Vec<String>)> {
        let fields = &mut Fields::of(record);
        let sides = [fields.get("a")?, fields.get("b")?];
        fields.skip(&["a", "b"]);
        let pick = |side: &Value| {
            if let Some(occurrence) = side.get("occurrence") {
                return Some(Picked::component((self.path)(occurrence.as_u64()?)?));
            }
            let name = side.get("body")?.as_str()?;
            let maker = self.records.bodies.maker(name)?;
            let mut pick = Picked::new(PickTarget::FeatureResult(make::feature_id(
                &maker.to_string(),
            )));
            pick.native = make::native_name(name);
            Some(pick)
        };
        let named = sides.map(pick).into_iter().collect::<Option<Vec<_>>>();
        let members: SetSelection = named
            .and_then(|picks| Selection::named(Anchor::Current, picks).ok())
            .or_else(|| {
                Some(Selection {
                    native: Some(sides.map(Value::to_string).to_vec().try_into().ok()?),
                    ..Selection::new(Anchor::Current, Picks::Unread)
                })
            })?;
        let mut set = ContactSet::new(
            make::contact_id(&format!("intended:{index}")),
            self.records.root.clone(),
            ContactPurpose::Intended,
            ContactMembers::Selected(members),
            true,
        );
        set.reason = fields.text("reason");
        let left = fields.rest();
        set.native_options = left.options;
        Some((set, left.omitted))
    }

    /// The links, studies, traces, and contacts of `assembly`.
    pub(super) fn decode(&self, assembly: &Map<String, Value>) -> Motions {
        let mut motions = Motions::default();
        for (record, index) in section_list(assembly, "links").iter().zip(0_usize..) {
            let key = format!("link:{index}");
            self.records.scope.enter(key.clone());
            let link = self.link(&key, record);
            let formulas = self.records.scope.take_formulas();
            if link.is_some() {
                motions.formulas.push((key, formulas));
            }
            motions
                .couplings
                .keep(SECTION, format!("link {index}"), link);
        }
        let mut ids = BTreeSet::new();
        for (record, index) in section_list(assembly, "studies").iter().zip(0_usize..) {
            let study = self
                .study(record)
                .filter(|(study, _)| ids.insert(study.id.clone()));
            motions
                .studies
                .keep(SECTION, format!("motion study {index}"), study);
        }
        for (record, index) in section_list(assembly, "traces").iter().zip(0_usize..) {
            let trace = self.trace(index, record, &motions.studies);
            motions
                .traces
                .keep(SECTION, format!("motion trace {index}"), trace);
        }
        let flag = |key: &str| assembly.get(key).and_then(Value::as_bool) == Some(true);
        let enabled = flag("contact_enabled");
        if flag("contact_all") {
            motions.contacts.records.push((
                ContactSet::new(
                    make::contact_id("all"),
                    self.records.root.clone(),
                    ContactPurpose::Stop,
                    ContactMembers::All,
                    enabled,
                ),
                Vec::new(),
            ));
        }
        let mut ids = BTreeSet::new();
        for (record, index) in section_list(assembly, "contact_sets").iter().zip(0_usize..) {
            let set = self
                .contact_set(record, enabled)
                .filter(|(set, _)| ids.insert(set.id.clone()));
            motions
                .contacts
                .keep(SECTION, format!("contact set {index}"), set);
        }
        let intended = section_list(assembly, "intended_contacts");
        for (record, index) in intended.iter().zip(0_usize..) {
            motions.contacts.keep(
                SECTION,
                format!("intended contact {index}"),
                self.intended_contact(index, record),
            );
        }
        motions
    }
}

fn list_of(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// The step of a key within a study of `steps`.
fn step(record: &Value, steps: u32) -> Option<u32> {
    let step: u32 = record.get("step")?.as_u64()?.try_into().ok()?;
    (step <= steps).then_some(step)
}
