// SPDX-License-Identifier: Apache-2.0
//! Holes and cosmetic threads.

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    Thread, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOptions, Targets};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picks};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};
use cadmpeg_ir::units::UnitVector3;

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
            let mut drawn = children
                .iter()
                .filter(|child| position.is_none_or(|position| position.id != child.id))
                .filter(|child| drawn(child));
            profile = drawn.next().copied().filter(|_| drawn.next().is_none());
        }
        if let (None, Some(profile)) = (position, profile) {
            let mut others = children.iter().filter(|child| child.id != profile.id);
            position = others.next().copied().filter(|_| others.next().is_none());
            if children.len() < 2 && position.is_none() {
                position = read.beside(hole, profile);
            }
        }
        [position, profile]
    }

    /// A bore size shared by the axes of every authored point in the position
    /// sketch. Refuse a partial or ambiguous point roster.
    fn topological_bore(&self, position: &records::Feature) -> Option<(f64, f64)> {
        use crate::records::SketchInputKind;
        let sketch = self.sketch_of(&position.id)?;
        let stored = self.context.stored.get(&sketch)?;
        let (origin, normal, u_axis) = stored.frame?;
        let (origin, normal, u_axis) = (origin.get(), normal.get(), u_axis.get());
        let v_axis = normal.cross(u_axis);
        let axis = *cadmpeg_ir::units::UnitVector3::normalized(normal)?.as_raw();
        let markers = self
            .context
            .read
            .lanes
            .iter()
            .filter(|lane| lane.configuration == stored.configuration)
            .flat_map(|lane| &lane.sketch_entities)
            .filter(|marker| {
                marker.feature_ref.as_deref() == Some(position.id.as_str())
                    && marker.object_index().is_some()
                    && matches!(
                        marker.kind(),
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                    )
            })
            .collect::<Vec<_>>();
        if markers.is_empty() || markers.iter().any(|marker| marker.coordinates_m.is_none()) {
            return None;
        }
        let points = self
            .context
            .entities
            .iter()
            .filter(|entity| entity.sketch == sketch)
            .filter_map(|entity| {
                let curve = match &entity.definition {
                    EntityDefinition::Free(curve)
                    | EntityDefinition::Defined {
                        solved: Some(curve),
                        ..
                    } => curve,
                    EntityDefinition::Defined { solved: None, .. } => return None,
                };
                let PlanarCurve::Point(point) = curve else {
                    return None;
                };
                Some((
                    entity
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str),
                    point.get(),
                ))
            })
            .collect::<Vec<_>>();
        if points.len() != markers.len() {
            return None;
        }
        let mut axes = Vec::new();
        let mut seen = BTreeSet::new();
        for marker in markers {
            if !seen.insert(marker.id()) {
                return None;
            }
            let mut matches = points
                .iter()
                .filter(|(native, _)| *native == Some(marker.id()));
            let (_, point) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            let world = origin
                .translated(u_axis, point.u)
                .translated(v_axis, point.v);
            axes.push((world, axis));
        }
        crate::resolved_features::hole_bores::common(self.context.hole_bores, &axes)
    }

    /// The explicitly owned points of a spatial position sketch.
    fn spatial_hole_points(
        &self,
        position: &records::Feature,
    ) -> Option<cadmpeg_ir::design::selection::OrderedSelection> {
        use crate::design_v11::sketch::pick;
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
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        for marker in markers {
            let point_marker = matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            );
            if marker.object_index().is_none() && !point_marker {
                continue;
            }
            let mut entities = spatial.entities.iter().filter(|entity| {
                entity
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(marker.id())
                    && (marker.object_index().is_some() || entity.construction != Some(true))
                    && matches!(
                        &entity.definition,
                        EntityDefinition::Free(SpatialCurve::Point(_))
                            | EntityDefinition::Defined {
                                solved: Some(SpatialCurve::Point(_)),
                                ..
                            }
                    )
            });
            let Some(entity) = entities.next() else {
                if point_marker && marker.object_index().is_some() {
                    return None;
                }
                continue;
            };
            if entities.next().is_some() || !seen.insert(&entity.id) {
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

    /// The hole that the dimensions of the sketch `profile` and what it draws
    /// state.
    fn hole_profile(&self, profile: &'a records::Feature) -> Option<DrawnHole<'a>> {
        if let Some(hole) = drawn_hole(profile) {
            return Some(hole);
        }
        let context = self.context;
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
        axial_hole_profile(profile, &geometry)
    }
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
            let sketched = position.and_then(|position| reader.sketch(&position.id));
            let centers = sketched
                .is_some()
                .then(|| BTreeSet::from([CenterSource::Points]));
            let points = sketched
                .or_else(|| position.and_then(|position| reader.spatial_hole_points(position)))
                .unwrap_or_else(|| reader.unread_picks("the positions of a hole"));
            (HolePositions::Points { points, centers }, None)
        }
    };
    let drawn = profile.and_then(|profile| reader.hole_profile(profile));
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
        let direct = explicit_diameter.clone();
        let geometry = direct
            .is_none()
            .then(|| position.and_then(|position| reader.topological_bore(position)))
            .flatten();
        let diameter = direct.or_else(|| {
            geometry.and_then(|(diameter, depth)| {
                let diameter = PositiveLength::new(diameter)?;
                let depth = cadmpeg_ir::scalar::Length::new(depth)?;
                reader.inferred("definition.operation.value.shape.value.diameter");
                reader.inferred("definition.operation.value.extent");
                extent = Some(Limit::Amount(Dimension::Literal(depth)));
                Some(Dimension::Literal(diameter))
            })
        });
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
    match reader
        .record
        .properties
        .get("EndCondition")
        .map(String::as_str)
    {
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
    let start = reader
        .record
        .properties
        .get("Face")
        .and_then(|name| super::picks::text(name, None))
        .and_then(|pick| super::picks::named(std::iter::once(Some(pick))))
        .map(|picks| reader.selection(picks));
    if start.is_none() {
        reader.unread("the start face of a hole");
    }
    FeatureOperation::Hole(Box::new(Hole {
        positions,
        start,
        direction,
        shape,
        extent,
        standard: None,
        thread,
        targets: Some(Targets::unread(Anchor::Input)),
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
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
                let (major, _) = reader.hole_profile(sketch?)?.thread?;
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
    let face = reader
        .faces(&faces)
        .filter(|selection| matches!(&selection.picks, Picks::Named(picks) if picks.as_slice().len() == 1))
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
