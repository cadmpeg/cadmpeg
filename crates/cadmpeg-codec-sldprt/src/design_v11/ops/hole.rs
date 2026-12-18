// SPDX-License-Identifier: Apache-2.0
//! Holes and cosmetic threads.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    Thread, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOptions, Targets};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Members, PickTarget, Picks};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};
use cadmpeg_ir::units::UnitVector3;

use super::super::names::native;
use super::super::sketch::pick;
use super::super::swept::Context;
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::{
    parse_point3_mm, parse_vector3, strip_diameter_modifier, valid_direction,
};
use crate::records;
use crate::resolved_features::hole_profile::{
    drawn_hole, DrawnHole, HoleHead as Head, HoleTip, Shown,
};
use crate::resolved_features::holes::{axial_hole_profile, ProfileGeometry};

/// The sizes of a hole that the dimensions of the sketch of `owner` hold.
struct Sizes<'r, 'a> {
    reader: &'r mut Reader<'a>,
    owner: &'r FeatureId,
}

impl<'r, 'a> Sizes<'r, 'a> {
    fn new(reader: &'r mut Reader<'a>, owner: &'r FeatureId) -> Self {
        reader.context.name(owner, &reader.feature.id);
        Self { reader, owner }
    }
}

impl Sizes<'_, '_> {
    /// The operand that the dimension of `shown` holds.
    fn operand<L, Q: From<L>>(&mut self, kind: &ValueKind, shown: Shown<'_, L>) -> Dimension<Q> {
        let entries = self.reader.context.entries;
        let parameter = shown.name.and_then(|name| entries.owned(self.owner, name));
        if shown.name.is_none() {
            let operand = "which of several equal dimensions a size of a hole is";
            self.reader.unread(operand);
        }
        match parameter {
            Some(parameter) => {
                let bound = (parameter.clone(), kind.clone());
                self.reader.out.bound.push(bound);
                Dimension::Parameter(parameter.clone())
            }
            None => Dimension::Literal(shown.value.into()),
        }
    }

    fn length<Q: From<PositiveLength>>(
        &mut self,
        shown: Shown<'_, PositiveLength>,
    ) -> Dimension<Q> {
        self.operand(&LENGTH, shown)
    }

    fn cone(
        &mut self,
        diameter: Shown<'_, PositiveLength>,
        angle: Shown<'_, InteriorAngle>,
    ) -> Cone {
        Cone {
            diameter: Some(self.length(diameter)),
            depth: None,
            angle: Some(self.operand(&ANGLE, angle)),
        }
    }

    /// The bore that `hole` states.
    fn bore(&mut self, hole: &DrawnHole<'_>) -> Bore {
        let mut near_chamfer = None;
        let head = match hole.head {
            Head::Plain => HoleHead::Plain,
            Head::Counterbore { diameter, depth } => HoleHead::Counterbore {
                diameter: Some(self.length(diameter)),
                depth: Some(self.length(depth)),
            },
            Head::Countersink { diameter, angle } => {
                HoleHead::Countersink(self.cone(diameter, angle))
            }
            Head::Counterdrill {
                diameter,
                depth,
                entry_diameter,
                angle,
            } => {
                near_chamfer = Some(self.cone(entry_diameter, angle));
                HoleHead::Counterbore {
                    diameter: Some(self.length(diameter)),
                    depth: Some(self.length(depth)),
                }
            }
        };
        Bore {
            diameter: Some(self.length(hole.diameter)),
            head: Some(head),
            taper: hole.taper.map(Dimension::<SlopeAngle>::Literal),
            bottom: hole.tip.map(|tip| match tip {
                HoleTip::Flat => HoleBottom::Flat,
                HoleTip::Point(angle) => {
                    self.reader
                        .inferred("definition.operation.value.shape.bottom.value.depth_to");
                    HoleBottom::DrillPoint {
                        angle: Some(self.operand(&ANGLE, angle)),
                        depth_to: Some(DepthTo::Shoulder),
                    }
                }
            }),
            near_chamfer,
            neck_chamfer: None,
            far_chamfer: hole
                .exit
                .map(|(diameter, angle)| self.cone(diameter, angle)),
        }
    }
}

impl<'a> Reader<'a> {
    /// The sketch of the positions and the sketch of the profile of the hole
    /// `hole`, each where one is established.
    fn hole_sketches(&self, hole: &records::Feature) -> [Option<&'a records::Feature>; 2] {
        let read = self.context.read;
        let children = read.children(hole);
        let drawn = |sketch: &records::Feature| {
            let mut texts = sketch.parameters.values();
            texts.any(|text| strip_diameter_modifier(text).is_some())
        };
        let mut position = read.objects.hole_positions.get(&hole.id).copied();
        let mut profile = read.objects.hole_profiles.get(&hole.id).copied();
        if profile.is_none() {
            profile = self.geometry_hole_profiles.get(&hole.id).copied();
        }
        if profile.is_none() {
            let mut drawn = children
                .iter()
                .filter(|child| position.is_none_or(|position| position.id != child.id))
                .filter(|child| drawn(child));
            profile = drawn.next().copied().filter(|_| drawn.next().is_none());
        }
        // A position reference that names the one sketch carrying the
        // diameters of the hole names its generated profile.
        let named = position
            .filter(|named| drawn(named) && profile.is_none_or(|profile| profile.id == named.id))
            .filter(|named| {
                !children
                    .iter()
                    .any(|child| child.id != named.id && drawn(child))
            });
        if let Some(named) = named {
            profile = Some(named);
            position = None;
        }
        if let (None, Some(profile)) = (position, profile) {
            let mut others = children.iter().filter(|child| child.id != profile.id);
            position = others.next().copied().filter(|_| others.next().is_none());
            if children.len() < 2 && position.is_none() {
                let before = || read.before(hole, profile).filter(|sketch| !drawn(sketch));
                position = if named.is_some() {
                    before()
                } else {
                    read.beside(hole, profile).or_else(before)
                };
            }
        }
        [position, profile]
    }

    /// The position sketch, only if its authored point markers map to points in it.
    fn planar_hole_sketch(
        &self,
        position: &records::Feature,
    ) -> Option<cadmpeg_ir::design::selection::OrderedSelection> {
        use crate::records::SketchInputKind;
        let sketch = self.sketch_of(&position.id)?;
        let stored = self.context.stored.get(&sketch)?;
        let markers = self
            .context
            .read
            .lanes
            .iter()
            .filter(|lane| lane.configuration == stored.configuration)
            .flat_map(|lane| &lane.sketch_entities)
            .filter(|marker| marker.feature_ref.as_deref() == Some(position.id.as_str()))
            .filter(|marker| {
                matches!(
                    marker.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
            });
        let mut points = HashMap::new();
        for entity in self.context.entities {
            if entity.sketch != sketch
                || entity.construction == Some(true)
                || !matches!(
                    &entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(_))
                        | EntityDefinition::Defined {
                            solved: Some(PlanarCurve::Point(_)),
                            ..
                        }
                )
            {
                continue;
            }
            if let Some(id) = entity.native_ref.as_ref() {
                *points.entry(id.as_str()).or_insert(0usize) += 1;
            }
        }
        for marker in markers {
            if marker.object_index().is_none() {
                continue;
            }
            if points.get(marker.id()) != Some(&1) {
                return None;
            }
        }
        self.sketch(&position.id)
    }

    /// The explicitly owned points of a spatial position sketch.
    fn spatial_hole_points(
        &self,
        position: &records::Feature,
    ) -> Option<cadmpeg_ir::design::selection::OrderedSelection> {
        use crate::records::SketchInputKind;
        use cadmpeg_ir::design::ops::sketch::SpatialCurve;

        let feature = self.context.features.get(&position.id)?;
        if !self.context.precedes(feature, &self.feature.id) {
            return None;
        }
        let mut spatial = self
            .context
            .spatial
            .iter()
            .filter(|sketch| &sketch.sketch.owner == feature);
        let first = spatial.next()?;
        if spatial.next().is_some() {
            return None;
        }
        let spatial = first;
        let markers = self
            .context
            .read
            .lanes
            .iter()
            .filter(|lane| lane.configuration == spatial.configuration)
            .flat_map(|lane| &lane.sketch_entities)
            .filter(|marker| marker.feature_ref.as_deref() == Some(position.id.as_str()));
        let mut points = HashMap::new();
        for entity in &spatial.entities {
            if entity.construction == Some(true)
                || !matches!(
                    &entity.definition,
                    EntityDefinition::Free(SpatialCurve::Point(_))
                        | EntityDefinition::Defined {
                            solved: Some(SpatialCurve::Point(_)),
                            ..
                        }
                )
            {
                continue;
            }
            if let Some(native) = entity.native_ref.as_ref() {
                points
                    .entry(native.as_str())
                    .or_insert_with(Vec::new)
                    .push(entity);
            }
        }
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        for marker in markers {
            let point_marker = matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            );
            if marker.object_index().is_none() {
                continue;
            }
            let Some(entities) = points.get(marker.id()) else {
                if point_marker {
                    return None;
                }
                continue;
            };
            let [entity] = entities.as_slice() else {
                return None;
            };
            if !seen.insert(&entity.id) {
                return None;
            }
            selected.push(pick(PickTarget::SpatialSketchEntity(entity.id.clone())));
        }
        if selected.is_empty() {
            return None;
        }
        Some(cadmpeg_ir::design::selection::Selection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(selected).ok()?),
            native: None,
        })
    }
}

pub(super) enum ProfileEvidence<'a> {
    Dimensions(DrawnHole<'a>),
    Geometry(DrawnHole<'a>),
}

impl<'a> ProfileEvidence<'a> {
    fn into_hole(self) -> DrawnHole<'a> {
        match self {
            Self::Dimensions(hole) | Self::Geometry(hole) => hole,
        }
    }
}

/// The hole that the dimensions of the sketch `profile` and what it draws
/// state, together with the evidence used to recognize it.
pub(super) fn hole_profile<'a>(
    context: &Context<'a>,
    profile: &'a records::Feature,
) -> Option<ProfileEvidence<'a>> {
    let owner = context.features.get(&profile.id);
    let length = |name: &str, text: &str| {
        let held = owner
            .and_then(|owner| context.entries.owned(owner, name))
            .and_then(|id| context.entries.held(id));
        match held {
            Some((kind, Some(value))) if *kind == LENGTH => PositiveLength::new(*value),
            Some((kind, _)) if *kind != LENGTH && !matches!(kind, ValueKind::Native(_)) => None,
            _ => crate::history::literals::parse_length_mm(
                strip_diameter_modifier(text).unwrap_or(text),
            )
            .and_then(|value| PositiveLength::try_from(value).ok())
            .or_else(|| {
                let (factor, quantity) = context.entries.length_unit?.canonical();
                if quantity != cadmpeg_ir::design::units::Quantity::LENGTH {
                    return None;
                }
                PositiveLength::new(super::super::parameters::bare_display_number(text)? * factor)
            }),
        }
    };
    if let Some(hole) = drawn_hole(profile, &length) {
        return Some(ProfileEvidence::Dimensions(hole));
    }
    let sketch = context
        .features
        .get(&profile.id)
        .and_then(|feature| context.sketch_of.get(feature));
    let mut geometry = ProfileGeometry::default();
    for entity in context
        .entities
        .iter()
        .filter(|entity| Some(&entity.sketch) == sketch && entity.construction != Some(true))
    {
        match &entity.definition {
            EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            } => match curve {
                PlanarCurve::Line { start, end } => geometry.lines.push((*start, *end)),
                PlanarCurve::Point(point) => geometry.points.push(*point),
                _ => {}
            },
            EntityDefinition::Defined { solved: None, .. } => {}
        }
    }
    axial_hole_profile(profile, &geometry, &length).map(ProfileEvidence::Geometry)
}

pub(super) fn hole(mut reader: Reader<'_>) -> FeatureOperation {
    let [position, profile] = reader.hole_sketches(reader.record);
    let context = reader.context;
    if let Some(sketch) = position.and_then(|sketch| context.features.get(&sketch.id)) {
        context.name(sketch, &reader.feature.id);
    }
    let direct_position = reader
        .record
        .properties
        .get("Position")
        .and_then(|value| parse_point3_mm(value));
    let direct_direction = reader
        .record
        .properties
        .get("Direction")
        .and_then(|value| parse_vector3(value))
        .filter(|direction| valid_direction(*direction))
        .and_then(UnitVector3::normalized);
    let (positions, direction) = match direct_position.zip(direct_direction) {
        Some((point, direction)) => (
            HolePositions::Placed(vec![super::datum::resolved(point)]),
            Some(super::datum::resolved(direction)),
        ),
        None => {
            let sketched = position.and_then(|position| reader.planar_hole_sketch(position));
            let centers = sketched
                .is_some()
                .then(|| BTreeSet::from([CenterSource::Points]));
            let points = sketched
                .or_else(|| position.and_then(|position| reader.spatial_hole_points(position)))
                .unwrap_or_else(|| reader.unread_picks("the positions of a hole"));
            (HolePositions::Points { points, centers }, None)
        }
    };
    if direction.is_none() {
        reader.unread("the direction of a hole");
    }
    let drawn = profile
        .and_then(|profile| hole_profile(reader.context, profile).map(ProfileEvidence::into_hole));
    let owner = profile.and_then(|profile| reader.context.features.get(&profile.id));
    let explicit_diameter = reader.named_size("Diameter", &LENGTH, PositiveLength::new);
    let mut extent = None;
    let mut thread = None;
    let shape = match (drawn, owner, profile) {
        (Some(hole), Some(owner), _) => {
            let mut sizes = Sizes::new(&mut reader, owner);
            extent = Some(match hole.depth {
                Some(depth) => Limit::Amount(sizes.length(depth)),
                None => {
                    sizes.reader.inferred("definition.operation.value.extent");
                    Limit::ThroughAll
                }
            });
            thread = hole.thread.map(|(major, length)| ThreadSpec {
                major_diameter: Some(sizes.length(major)),
                length: Some(ThreadLength::Blind(sizes.length(length))),
                ..UNREAD_THREAD
            });
            Some(HoleShape::Bore(sizes.bore(&hole)))
        }
        (_, _, Some(profile)) => reader.sketch(&profile.id).map(HoleShape::Revolved),
        _ => None,
    };
    let mut shape = shape.unwrap_or_else(|| {
        let diameter = explicit_diameter.clone();
        reader.unread("the shape of a hole");
        HoleShape::Bore(Bore {
            diameter,
            head: None,
            taper: None,
            bottom: None,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        })
    });
    if let (HoleShape::Bore(bore), Some(diameter)) = (&mut shape, explicit_diameter) {
        bore.diameter = Some(diameter);
    }
    let parameters = &reader.record.parameters;
    let counterbore = parameters.contains_key("CounterboreDiameter")
        || parameters.contains_key("CounterboreDepth");
    let countersink = parameters.contains_key("CountersinkDiameter")
        || parameters.contains_key("CountersinkAngle");
    if let HoleShape::Bore(bore) = &mut shape {
        if counterbore && countersink {
            bore.head = None;
            reader.unread("the conflicting recesses of a hole");
        } else if counterbore {
            bore.head = Some(HoleHead::Counterbore {
                diameter: reader.named_size("CounterboreDiameter", &LENGTH, PositiveLength::new),
                depth: reader.named_size("CounterboreDepth", &LENGTH, PositiveLength::new),
            });
        } else if countersink {
            bore.head = Some(HoleHead::Countersink(Cone {
                diameter: reader.named_size("CountersinkDiameter", &LENGTH, PositiveLength::new),
                depth: None,
                angle: reader.named_size("CountersinkAngle", &ANGLE, InteriorAngle::new),
            }));
        }
        if !countersink {
            if let Some(angle) = reader.named_size("DrillPointAngle", &ANGLE, InteriorAngle::new) {
                bore.bottom = Some(HoleBottom::DrillPoint {
                    angle: Some(angle),
                    depth_to: None,
                });
            }
        }
    }
    if !counterbore && !countersink {
        let major_diameter = reader.named_size("ThreadMajorDiameter", &LENGTH, PositiveLength::new);
        let length = reader.named_size("ThreadDepth", &LENGTH, PositiveLength::new);
        if let (Some(major_diameter), Some(length)) = (major_diameter, length) {
            thread = Some(ThreadSpec {
                major_diameter: Some(major_diameter),
                length: Some(ThreadLength::Blind(length)),
                pitch: reader.named_size("ThreadPitch", &LENGTH, PositiveLength::new),
                ..UNREAD_THREAD
            });
        }
    }
    let end_condition = reader.record.properties.get("EndCondition");
    if end_condition.is_none() && extent.is_some() {
        reader.unread("the end condition of a hole");
        if !matches!(extent, Some(Limit::ThroughAll)) {
            reader.inferred("definition.operation.value.extent");
        }
    }
    match end_condition.map(String::as_str) {
        Some("ThroughAll") => extent = Some(Limit::ThroughAll),
        None | Some("Blind") => {
            if let Some(depth) = reader.named_size("Depth", &LENGTH, |value| {
                PositiveLength::new(value).map(cadmpeg_ir::scalar::Length::from)
            }) {
                extent = Some(Limit::Amount(depth));
            }
        }
        Some(_) => {
            extent = None;
            reader.unread("the end condition of a hole");
        }
    }
    if extent.is_none() {
        reader.unread("the end condition of a hole");
    }
    let start = reader
        .record
        .properties
        .get("Face")
        .and_then(|name| super::picks::text(name, None))
        .and_then(|pick| super::picks::named(std::iter::once(Some(pick))))
        .map(|picks| reader.selection(picks))
        .or_else(|| {
            let position = position?;
            let faces = context.read.faces(position);
            if !faces.is_empty() {
                let [face] = faces.as_slice() else {
                    return None;
                };
                let start = reader.faces(std::iter::once(face))?;
                reader.inferred("definition.operation.value.start");
                reader.out.hole_starts.push(reader.feature.id.clone());
                return Some(start);
            }
            let start = match context.read.hole_start_on_sketch(position)? {
                crate::design_v11::read::selections::HoleStartCandidate::Face { hops, owner } => {
                    let stored = crate::design_v11::read::selections::Stored {
                        hops: &hops,
                        path: String::new(),
                        owner: owner.as_deref(),
                        producers: &[],
                    };
                    reader.faces(std::iter::once(&stored))?
                }
                crate::design_v11::read::selections::HoleStartCandidate::Datum(datum_id) => {
                    let datum = crate::history::project::neutral_feature_id(&datum_id).ok()?;
                    super::Reader::picked(cadmpeg_ir::design::selection::PickTarget::Datum {
                        feature: datum,
                        part: None,
                    })
                }
            };
            reader.inferred("definition.operation.value.start");
            reader.out.hole_starts.push(reader.feature.id.clone());
            Some(start)
        });
    if start.is_none() {
        reader.unread("the start face of a hole");
    }
    let mut standard = None;
    let mut conflicting_standard = false;
    for lane in reader.context.read.lanes {
        let Some((start, end)) = crate::resolved_features::holes::feature_object_block(
            reader.context.read.histories,
            lane,
            reader.record,
        ) else {
            continue;
        };
        let Some(value) =
            crate::resolved_features::holes::catalog::read(&lane.native_payload[start..end])
        else {
            continue;
        };
        if standard.as_ref().is_some_and(|previous| previous != &value) {
            conflicting_standard = true;
        }
        standard = Some(value);
    }
    if conflicting_standard {
        standard = None;
    }
    if standard.is_none() {
        reader.unread("the catalogue designation of a hole");
    }
    if let Some(thread) = thread.as_mut() {
        thread.standard = standard.take();
    }
    let targets = context
        .read
        .objects
        .hole_bodies
        .get(&reader.record.id)
        .and_then(|ids| scope_bodies(ids))
        .map_or_else(
            || Targets::unread(Anchor::Input),
            |picks| Targets::Selected(reader.selection(picks)),
        );
    FeatureOperation::Hole(Box::new(Hole {
        positions,
        start,
        direction,
        shape,
        extent,
        standard,
        thread,
        targets: Some(targets),
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// The bodies a hole's feature scope lists, each by the identifier it stores.
/// The identifier names the body of the hole's input state, which the current
/// partition can hold under another one.
fn scope_bodies<O: MemberOrder>(ids: &[u32]) -> Option<Picks<O>> {
    if ids.is_empty() {
        return None;
    }
    super::picks::named(ids.iter().map(|&id| {
        (!matches!(id, 0 | u32::MAX)).then(|| {
            let mut picked = pick(PickTarget::Native { within: None });
            picked.native = Some(native(&[id]));
            picked
        })
    }))
}

const UNREAD_THREAD: ThreadSpec = ThreadSpec {
    standard: None,
    major_diameter: None,
    minor_diameter: None,
    pitch_diameter: None,
    pitch: None,
    hand: None,
    length: None,
    modeled: None,
};

/// A cosmetic thread: its diameter is the dimension shown as one, else that
/// of the one thread of the holes that made its faces, a value where several
/// holes show it; its length is its other dimension, else that of its face.
pub(super) fn thread(mut reader: Reader<'_>) -> FeatureOperation {
    let mut major_diameter = None;
    let mut length = Some(ThreadLength::Full);
    for name in reader.dimensions() {
        let text = &reader.record.parameters[name];
        if strip_diameter_modifier(text).is_some() {
            major_diameter = reader.named_size(name, &LENGTH, PositiveLength::new);
        } else if let Some(value) = reader.named_size(name, &LENGTH, PositiveLength::new) {
            length = Some(ThreadLength::Blind(value));
        }
    }
    let context = reader.context;
    let faces = context.read.faces(reader.record);
    if major_diameter.is_none() {
        let holes = faces.iter().filter_map(|face| {
            let record = context.read.record_of_id(face.owner?)?;
            (classify(record) == Some(FeatureClass::Hole)).then_some(record)
        });
        let mut threads = holes
            .filter_map(|hole| {
                let [_, sketch] = reader.hole_sketches(hole);
                let (major, _) = hole_profile(reader.context, sketch?)?.into_hole().thread?;
                Some((sketch?, major))
            })
            .collect::<Vec<_>>();
        threads.dedup_by(|(later, major), (kept, shown)| {
            let agree = major.value == shown.value;
            if agree && later.id != kept.id {
                shown.name = None;
            }
            agree
        });
        if let [(sketch, major)] = threads[..] {
            if let Some(owner) = context.features.get(&sketch.id) {
                let mut sizes = Sizes::new(&mut reader, owner);
                major_diameter = Some(sizes.length(major));
                reader.inferred("definition.operation.value.spec.major_diameter");
            }
        }
    }
    if major_diameter.is_none() {
        reader.unread("the diameter of a thread");
    }
    reader.unread("the standard, the pitch and the hand of a thread");
    let one = faces.first().filter(|first| {
        faces.iter().all(|face| {
            face.hops == first.hops
                && face.path == first.path
                && face.owner == first.owner
                && face.producers == first.producers
        })
    });
    let face = one
        .and_then(|face| reader.faces(std::slice::from_ref(face)))
        .unwrap_or_else(|| reader.unread_picks("the face of a thread"));
    FeatureOperation::Thread(Box::new(Thread {
        face,
        start: None,
        spec: ThreadSpec {
            major_diameter,
            length,
            modeled: Some(Dimension::Literal(false)),
            ..UNREAD_THREAD
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::selection::{PickTarget, Picks, Unordered};

    use super::{native, scope_bodies};

    #[test]
    fn scope_bodies_names_each_stored_identifier_and_refuses_sentinels() {
        let Some(Picks::Named(picks)) = scope_bodies::<Unordered>(&[101, 107]) else {
            panic!("named picks")
        };
        let [first, second] = picks.as_slice() else {
            panic!("two bodies")
        };
        for (picked, id) in [(first, 101), (second, 107)] {
            assert_eq!(picked.target, PickTarget::Native { within: None });
            assert_eq!(picked.native, Some(native(&[id])));
        }

        assert!(scope_bodies::<Unordered>(&[]).is_none());
        assert!(scope_bodies::<Unordered>(&[101, 0]).is_none());
        assert!(scope_bodies::<Unordered>(&[u32::MAX]).is_none());
    }
}
