// SPDX-License-Identifier: Apache-2.0
//! Holes and cosmetic threads.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    Thread, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOptions, Targets};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Members, PickTarget, Picks};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

use super::super::names::native;
use super::super::read::selections::Stored;
use super::super::sketch::pick;
use super::super::swept::Context;
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::design_v11::sketch::{model_point, off_plane, surface_distance};
use crate::history::literals::{
    parse_length_mm, parse_point3_mm, parse_vector3, strip_diameter_modifier, valid_direction,
};
use crate::records;
use crate::resolved_features::hole_profile::{
    drawn_hole, DrawnHole, HoleHead as Head, HoleTip, Shown,
};
use crate::resolved_features::holes::catalog::{self, EndCondition, Family, HoleData, TypeEnd};
use crate::resolved_features::holes::{axial_hole_profile, ProfileGeometry};
use crate::resolved_features::transforms::Frame;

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
    /// The data records of the hole in every lane, merged field by field.
    fn hole_data(&self) -> HoleData {
        self.hole_data_of(self.record)
    }

    /// The data record of `record`.
    fn hole_data_of(&self, record: &records::Feature) -> HoleData {
        let read = self.context.read;
        read.lanes
            .iter()
            .filter_map(|lane| {
                let (start, end) =
                    crate::resolved_features::holes::hole_data_block(read.histories, lane, record)?;
                lane.native_payload.get(start..end).map(catalog::read)
            })
            .fold(HoleData::UNSTATED, HoleData::merge)
            .checked()
    }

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

    /// The position sketch, unless an indexed point marker of it names more
    /// than one of its points. A marker that names none does not leave the
    /// positions unread.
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
        let mut helpers = HashSet::new();
        for entity in self.context.entities {
            if self.context.helper_points.contains_key(&entity.id) {
                helpers.extend(
                    entity
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str),
                );
                continue;
            }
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
            if marker.object_index().is_none() || helpers.contains(marker.id()) {
                continue;
            }
            if points.get(marker.id()).is_some_and(|count| *count != 1) {
                return None;
            }
        }
        self.sketch(&position.id)
    }

    /// What the stored solid shows of the point entities of the planar
    /// position sketch of `position`, where it drills some but not all of
    /// them. A point is drilled where the axis of a hole face of the solid
    /// lies along the sketch normal through it. The hole faces are those
    /// that the operation made, else the concave cylinders. The test runs
    /// only when the sketch is of the configuration of the stored solid.
    fn drilled_points(&self, position: &records::Feature) -> Option<Drilled> {
        use crate::design_v11::sketch::{cylinder_through, model_point};
        use cadmpeg_ir::topology::Sense;

        let context = self.context;
        let sketch = self.sketch_of(&position.id)?;
        let stored = context.stored.get(&sketch)?;
        let slot = stored
            .configuration
            .as_deref()
            .and_then(|configuration| configuration.parse::<usize>().ok());
        if slot != context.read.active_slot() {
            return None;
        }
        let frame = stored.frame?;
        let (_, normal, _) = frame;
        let normal = [normal.x, normal.y, normal.z];
        let own = context.names.wizard_hole_faces(&self.feature.id);
        let surfaces = context
            .surfaces
            .iter()
            .map(|surface| (&surface.id, surface))
            .collect::<HashMap<_, _>>();
        let bores = context
            .faces
            .iter()
            .filter(|face| {
                if own.is_empty() {
                    face.sense == Sense::Reversed
                } else {
                    own.contains(&face.id)
                }
            })
            .filter_map(|face| surfaces.get(&face.surface).copied())
            .collect::<Vec<_>>();
        let (mut points, mut drilled) = (0usize, 0usize);
        for entity in context.entities {
            if entity.sketch != sketch
                || entity.construction == Some(true)
                || context.helper_points.contains_key(&entity.id)
            {
                continue;
            }
            let (EntityDefinition::Free(PlanarCurve::Point(point))
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Point(point)),
                ..
            }) = &entity.definition
            else {
                continue;
            };
            points += 1;
            let point = point.get();
            let at = model_point(frame, [point.u, point.v]);
            if bores
                .iter()
                .any(|surface| cylinder_through(surface, normal, at).is_some())
            {
                drilled += 1;
            }
        }
        if drilled == 0 || drilled == points {
            return None;
        }
        Some(
            if !own.is_empty() && context.last_body.as_ref() == Some(&self.feature.id) {
                Drilled::Undrilled
            } else {
                Drilled::Unsure
            },
        )
    }

    /// The explicitly owned points of a spatial position sketch, other than
    /// the points of its records that are no position
    /// ([`crate::design_read::sketches::Helper::no_position`]).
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
        let mut helpers = HashSet::new();
        for entity in &spatial.entities {
            if spatial.helper_points.contains_key(&entity.id) {
                helpers.extend(
                    entity
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str),
                );
                continue;
            }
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
            if marker.object_index().is_none() || helpers.contains(marker.id()) {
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
        let selection = cadmpeg_ir::design::selection::Selection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(selected).ok()?),
            native: None,
        };
        Some(selection)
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

/// A hole start from `candidate`. A face whose walk stopped inside the
/// placement sketch is kept only when its hop list is a stored face
/// identity, it is not the off-plane hop `rejected`, and it holds the
/// placement of that sketch. Any other unfinished face yields to the
/// plane-face marker. The decoder tests no bore, so a face it measures against
/// the placement is the start under the untested-input clause of Rule H1
/// (`cadir-v11.md` §3.1) and charges no loss, and a face it cannot measure
/// keeps `design.hole-start-assumed`.
fn sketch_hole_start(
    reader: &mut Reader<'_>,
    position: &records::Feature,
    candidate: crate::design_v11::read::selections::HoleStartCandidate,
    rejected: Option<&[u32]>,
) -> Option<cadmpeg_ir::design::selection::SetSelection> {
    use crate::design_v11::read::selections::{HoleStartCandidate, Stored};
    match candidate {
        HoleStartCandidate::Face {
            hops,
            owner,
            stopped_inside,
        } => {
            let rejected_hop =
                rejected.is_some_and(|hop| hops.first().map(Vec::as_slice) == Some(hop));
            let stored_identity = hops.first().is_some_and(|list| {
                let names = &reader.context.names;
                names
                    .identities()
                    .iter()
                    .any(|identity| identity.values == *list)
                    || names
                        .wrapped()
                        .iter()
                        .any(|identity| identity.values == *list)
            });
            let holds = on_placement(reader, position, &hops);
            if !rejected_hop && (!stopped_inside || stored_identity) && holds != Some(false) {
                let stored = Stored {
                    hops: &hops,
                    path: String::new(),
                    owner: owner.as_deref(),
                    producers: &[],
                };
                if let Some(start) = reader.faces(std::iter::once(&stored)) {
                    if holds.is_none() {
                        reader
                            .out
                            .unmeasured_hole_starts
                            .push(reader.feature.id.clone());
                    }
                    return Some(start);
                }
            }
            if !stopped_inside {
                return None;
            }
            let marker = reader.context.read.hole_start_plane_marker(position)?;
            sketch_hole_start(reader, position, marker, rejected)
        }
        HoleStartCandidate::Datum(datum_id) => {
            let datum = crate::history::project::neutral_feature_id(&datum_id).ok()?;
            reader.out.datum_hole_starts.push(reader.feature.id.clone());
            Some(super::Reader::picked(
                cadmpeg_ir::design::selection::PickTarget::Datum {
                    feature: datum,
                    part: None,
                },
            ))
        }
    }
}

/// Whether the face that the first hop list of `hops` names holds the
/// placement of `position`: a plane is a plane of that sketch, and any other
/// surface holds every point the sketch states. `None` where the decoder cannot
/// measure the face: a hop list that names no face of the part or more than
/// one, the surface of a face the part does not hold, a surface it does not
/// solve a distance for, an unread frame, and a sketch with no point.
fn on_placement(
    reader: &Reader<'_>,
    position: &records::Feature,
    hops: &[Vec<u32>],
) -> Option<bool> {
    let context = reader.context;
    let list = hops.first()?;
    let mut named = context
        .names
        .identities()
        .iter()
        .chain(context.names.wrapped())
        .filter(|identity| &identity.values == list)
        .map(|identity| &identity.target);
    let face = named.next()?;
    if !named.all(|other| other == face) {
        return None;
    }
    let surface = context
        .faces
        .iter()
        .find(|held| &held.id == face)
        .and_then(|held| {
            context
                .surfaces
                .iter()
                .find(|surface| surface.id == held.surface)
        })?;
    let sketch = reader.sketch_of(&position.id)?;
    let frame = context
        .stored
        .get(&sketch)
        .and_then(|stored| stored.frame)?;
    match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(_)) => Some(!off_plane(surface, frame)),
        Some(geometry) => {
            let points = placement_points(context, &sketch, frame);
            surface_distance(geometry, *points.first()?)?;
            Some(points.iter().all(|at| {
                surface_distance(geometry, *at)
                    .is_some_and(|distance| distance <= LINEAR_RESOLUTION_MM)
            }))
        }
        None => None,
    }
}

/// The points that the placement sketch `sketch` states, in model space, in
/// the frame `frame`: its point entities, other than construction points and
/// the records that are no position of a hole.
fn placement_points(context: &Context<'_>, sketch: &SketchId, frame: Frame) -> Vec<[f64; 3]> {
    context
        .entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter(|entity| entity.construction != Some(true))
        .filter(|entity| !context.helper_points.contains_key(&entity.id))
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Point(point))
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Point(point)),
                ..
            } => {
                let at = point.get();
                Some(model_point(frame, [at.u, at.v]))
            }
            _ => None,
        })
        .collect()
}

/// Whether the plane of `surface` is the plane of the sketch frame `frame`: the
/// normals are parallel, either way, and the origin of the frame lies on it.
fn on_sketch_plane(surface: &cadmpeg_ir::geometry::Surface, frame: Frame) -> bool {
    if off_plane(surface, frame) {
        return false;
    }
    let (origin, _, _) = frame;
    let at = [origin.x, origin.y, origin.z];
    surface
        .geometry
        .solved()
        .and_then(|geometry| surface_distance(geometry, at))
        .is_some_and(|distance| distance <= LINEAR_RESOLUTION_MM)
}

/// The stored `FACE_ID_2001` list of `face`, which names it as a pick.
fn face_list(context: &Context<'_>, face: &cadmpeg_ir::ids::FaceId) -> Option<Vec<u32>> {
    let names = context.names;
    names
        .identities()
        .iter()
        .chain(names.wrapped())
        .find(|identity| &identity.target == face)
        .map(|identity| identity.values.clone())
}

/// A hole start that names `face` through its stored `FACE_ID_2001` list, and
/// resolves to that face: the face the reading stands on is the entity the
/// pick stands for.
fn named_face_start(
    reader: &mut Reader<'_>,
    face: &cadmpeg_ir::ids::FaceId,
) -> Option<cadmpeg_ir::design::selection::SetSelection> {
    use crate::design_v11::read::selections::Stored;

    let hops = [face_list(reader.context, face)?];
    let stored = Stored {
        hops: &hops,
        path: String::new(),
        owner: None,
        producers: &[],
    };
    let mut start = reader.faces(std::iter::once(&stored))?;
    let Picks::Named(members) = &mut start.picks else {
        return None;
    };
    let mut picks = members.as_slice().to_vec();
    picks.first_mut()?.resolved = Some(vec![cadmpeg_ir::design::refs::EntityRef::Face(
        face.clone(),
    )]);
    *members = Members::new(picks).ok()?;
    Some(start)
}

/// A hole start from the plane of the placement sketch of `position`: the one
/// face of the stored body that lies on that plane, named by a stored list
/// whose producer precedes the hole. A placement sketch states no surface
/// selection and no walked face on some saves, and the operation record holds
/// no reference to its start face; the stored body then shows the face the hole
/// begins on. The decoder tests no bore, so the reading is stated under the
/// untested-input clause of Rule H1 (`cadir-v11.md` §3.1) and charges
/// `design.hole-start-plane-face`. The start names that face as resolved: the
/// face it read is the entity the pick stands for.
fn plane_start(
    reader: &mut Reader<'_>,
    position: &records::Feature,
) -> Option<cadmpeg_ir::design::selection::SetSelection> {
    let context = reader.context;
    let sketch = reader.sketch_of(&position.id)?;
    let frame = context.stored.get(&sketch)?.frame?;
    let mut on_plane = context.faces.iter().filter(|face| {
        context
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .is_some_and(|surface| on_sketch_plane(surface, frame))
    });
    let face = on_plane.next()?;
    if on_plane.next().is_some() {
        return None;
    }
    let id = face.id.clone();
    if !made_before(context, &id, &reader.feature.id) {
        return None;
    }
    named_face_start(reader, &id)
}

/// The points that the 3D position sketch of `position` states, in model space,
/// other than its construction points and the records that are no position of a
/// hole. `None` where that feature holds no single 3D sketch before `hole`.
fn spatial_points(
    context: &Context<'_>,
    position: &records::Feature,
    hole: &FeatureId,
) -> Option<Vec<[f64; 3]>> {
    use cadmpeg_ir::design::ops::sketch::SpatialCurve;

    let feature = context.features.get(&position.id)?;
    if !context.precedes(feature, hole) {
        return None;
    }
    let mut spatial = context
        .spatial
        .iter()
        .filter(|sketch| &sketch.sketch.owner == feature);
    let first = spatial.next()?;
    if spatial.next().is_some() {
        return None;
    }
    let points = first
        .entities
        .iter()
        .filter(|entity| entity.construction != Some(true))
        .filter(|entity| !first.helper_points.contains_key(&entity.id))
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(SpatialCurve::Point(point))
            | EntityDefinition::Defined {
                solved: Some(SpatialCurve::Point(point)),
                ..
            } => {
                let at = point.get();
                Some([at.x, at.y, at.z])
            }
            _ => None,
        })
        .collect::<Vec<[f64; 3]>>();
    (!points.is_empty()).then_some(points)
}

/// Whether the stored `FACE_ID_2001` list of `face` names a feature that
/// precedes `hole`. The reading stamps no pick of its own, so the comparison
/// states no name relation.
fn made_before(context: &Context<'_>, face: &cadmpeg_ir::ids::FaceId, hole: &FeatureId) -> bool {
    let Some(producer) = face_list(context, face).and_then(|list| list.get(1).copied()) else {
        return false;
    };
    let Some(maker) = context.names.producer_feature(producer) else {
        return false;
    };
    let (Some(made), Some(hole)) = (context.order.get(maker), context.order.get(hole)) else {
        return false;
    };
    made < hole
}

/// A hole start from the points of the 3D position sketch of `position`, which
/// states no placement plane: the one planar face of the stored body that holds
/// every point of that sketch, named by a stored list whose producer precedes
/// the hole, supplies the start. A face that is no plane is no candidate,
/// because CADIR states the drilling direction as the start face's normal and
/// the stored points name no side of a curved surface. So is a face that holds
/// only some of the points. A second planar face that holds every point leaves
/// the start unread, and so does a face that a later feature made: a face that a
/// later feature made is no surface the hole began on. The decoder tests no
/// bore, so the reading is stated under the untested-input clause of Rule H1
/// (`cadir-v11.md` §3.1) and charges `design.hole-start-point-face`.
fn point_start(
    reader: &mut Reader<'_>,
    position: &records::Feature,
) -> Option<cadmpeg_ir::design::selection::SetSelection> {
    let context = reader.context;
    let points = spatial_points(context, position, &reader.feature.id)?;
    let mut holding = context.faces.iter().filter(|face| {
        context
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .and_then(|surface| surface.geometry.solved())
            .filter(|geometry| matches!(geometry, SolvedSurfaceGeometry::Plane(_)))
            .is_some_and(|geometry| {
                points.iter().all(|at| {
                    surface_distance(geometry, *at)
                        .is_some_and(|distance| distance <= LINEAR_RESOLUTION_MM)
                })
            })
    });
    let face = holding.next()?;
    if holding.next().is_some() {
        return None;
    }
    let id = face.id.clone();
    if !made_before(context, &id, &reader.feature.id) {
        return None;
    }
    named_face_start(reader, &id)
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
            match position
                .filter(|_| sketched.is_some())
                .and_then(|position| reader.drilled_points(position))
            {
                Some(Drilled::Undrilled) => {
                    reader.out.hole_positions.push(reader.feature.id.clone());
                }
                Some(Drilled::Unsure) => {
                    reader.unread("which points of the position sketch are holes");
                }
                None => {}
            }
            let centers = sketched
                .is_some()
                .then(|| BTreeSet::from([CenterSource::Points]));
            let points = match sketched {
                Some(sketched) => sketched,
                None => match position.and_then(|position| reader.spatial_hole_points(position)) {
                    Some(points) => points,
                    None => reader.unread_picks("the positions of a hole"),
                },
            };
            (HolePositions::Points { points, centers }, None)
        }
    };
    let HoleData {
        end: stated_end,
        type_end,
        family,
        designation,
    } = reader.hole_data();
    let family = family.value();
    let type_end = type_end.value();
    let drawn = profile
        .and_then(|profile| hole_profile(reader.context, profile).map(ProfileEvidence::into_hole))
        .map(|hole| match family {
            Some(Family::Counterbore | Family::CounterboreSlot) => {
                hole.counterbored().unwrap_or(hole)
            }
            _ => hole,
        });
    let owner = profile.and_then(|profile| reader.context.features.get(&profile.id));
    let explicit_diameter = reader.named_size("Diameter", &LENGTH, PositiveLength::new);
    let mut extent = None;
    let mut drawn_through = false;
    let mut thread = None;
    let shape = match (drawn, owner, profile) {
        (Some(hole), Some(owner), _) => {
            let mut sizes = Sizes::new(&mut reader, owner);
            extent = hole.depth.map(|depth| Limit::Amount(sizes.length(depth)));
            drawn_through = hole.depth.is_none();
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
            head: family.map(head),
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
    let property = reader
        .record
        .properties
        .get("EndCondition")
        .map(String::as_str);
    let end = match property {
        Some("ThroughAll") => Some(EndCondition::ThroughAll),
        Some("ThroughNext") => Some(EndCondition::UpToNext),
        Some("Blind") => Some(EndCondition::Blind),
        Some(_) => None,
        None => stated_end.value(),
    };
    match end {
        Some(EndCondition::ThroughAll) => extent = Some(Limit::ThroughAll),
        Some(EndCondition::UpToNext) => extent = Some(Limit::Next),
        Some(EndCondition::Blind) => {
            extent = named_depth(&mut reader).map(Limit::Amount).or(extent);
            if extent.is_none() {
                reader.unread("the depth of a hole");
            }
        }
        None if property.is_some() => extent = None,
        None => {
            match type_end {
                Some(TypeEnd::Through) => extent = Some(Limit::ThroughAll),
                Some(TypeEnd::Stops) => {
                    if let Some(depth) = named_depth(&mut reader) {
                        extent = Some(Limit::Amount(depth));
                    }
                }
                None if drawn_through => extent = Some(Limit::ThroughAll),
                None => {}
            }
            if extent.is_some() {
                reader.unread("the end condition of a hole");
                reader.inferred("definition.operation.value.extent");
            }
            if type_end.is_none() {
                if let Some(depth) = named_depth(&mut reader) {
                    extent = Some(Limit::Amount(depth));
                }
            }
        }
    }
    if extent.is_none() && end != Some(EndCondition::Blind) {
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
            let rejected = match faces.as_slice() {
                [face] => {
                    let off_plane = match face.hops {
                        [list] => {
                            let mut faces = context
                                .names
                                .identities()
                                .iter()
                                .filter(|identity| identity.values == *list)
                                .map(|identity| &identity.target);
                            let frame = reader
                                .sketch_of(&position.id)
                                .and_then(|sketch| context.stored.get(&sketch)?.frame);
                            match (faces.next(), frame) {
                                (Some(id), Some(frame)) if faces.all(|other| other == id) => {
                                    context
                                        .faces
                                        .iter()
                                        .find(|face| &face.id == id)
                                        .and_then(|face| {
                                            context
                                                .surfaces
                                                .iter()
                                                .find(|surface| surface.id == face.surface)
                                        })
                                        .is_some_and(|surface| {
                                            crate::design_v11::sketch::off_plane(surface, frame)
                                        })
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    };
                    // The single surface selection states the start face, which the
                    // decoder tests no bore for: the reading stands under the
                    // untested-input clause of Rule H1 (`cadir-v11.md` §3.1).
                    if !off_plane {
                        let start = reader.faces(std::iter::once(face))?;
                        reader.inferred("definition.operation.value.start");
                        return Some(start);
                    }
                    face.hops.first().cloned()
                }
                // Several stored faces are not themselves the start. The sketch's
                // plane-face marker can still name one.
                _ => None,
            };
            let start = context
                .read
                .hole_start_on_sketch(position)
                .and_then(|candidate| {
                    sketch_hole_start(&mut reader, position, candidate, rejected.as_deref())
                });
            let start = match start {
                Some(start) => start,
                None => {
                    let start = plane_start(&mut reader, position).inspect(|_| {
                        reader.out.plane_starts.push(reader.feature.id.clone());
                    });
                    match start {
                        Some(start) => start,
                        None => {
                            let start = point_start(&mut reader, position)?;
                            reader.out.point_starts.push(reader.feature.id.clone());
                            start
                        }
                    }
                }
            };
            reader.inferred("definition.operation.value.start");
            Some(start)
        });
    if start.is_none() {
        reader.unread("the start face of a hole");
    }
    if family.is_some_and(Family::is_slot) {
        reader.unread("the length and the direction of a slot");
    }
    if family == Some(Family::Tapped) && thread.is_none() {
        let hole = reader.record.id.clone();
        thread = attached_thread(&mut reader, &hole);
        if thread.is_none() {
            reader.unread("the sizes of the thread of a hole");
            thread = Some(UNREAD_THREAD);
        }
    }
    let mut standard = designation.value();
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

/// What the stored solid shows of the points of a position sketch that it
/// drills in part. Every point stays a position of the hole.
enum Drilled {
    /// The solid is the result of the hole, and no face that the hole made
    /// passes through some points.
    Undrilled,
    /// A bore passes through some points, but the faces of the hole or the
    /// result of the hole are not stored.
    Unsure,
}

/// The depth that the record's `Depth` dimension states.
fn named_depth(reader: &mut Reader<'_>) -> Option<Dimension<cadmpeg_ir::scalar::Length>> {
    reader.named_size("Depth", &LENGTH, |value| {
        PositiveLength::new(value).map(cadmpeg_ir::scalar::Length::from)
    })
}

/// The recess of a hole of `family`, its sizes unread.
fn head(family: Family) -> HoleHead {
    match family {
        Family::Drilled | Family::Tapped | Family::Slot => HoleHead::Plain,
        Family::Counterbore | Family::CounterboreSlot => HoleHead::Counterbore {
            diameter: None,
            depth: None,
        },
        Family::Countersink => HoleHead::Countersink(Cone {
            diameter: None,
            depth: None,
            angle: None,
        }),
    }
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

/// The holes whose records lie on the path of `faces`, each once, in path
/// order (`sldprt.md` §2).
fn holes_on_path<'a>(context: &Context<'a>, faces: &[Stored<'a>]) -> Vec<&'a records::Feature> {
    let mut holes = Vec::new();
    for face in faces {
        let named = face.producers.iter().map(String::as_str).chain(face.owner);
        for owner in named {
            let Some(record) = context.read.record_of_id(owner) else {
                continue;
            };
            if classify(record) != Some(FeatureClass::Hole) {
                continue;
            }
            if !holes
                .iter()
                .any(|hole: &&records::Feature| hole.id == record.id)
            {
                holes.push(record);
            }
        }
    }
    holes
}

/// The one hole that the path of `faces` names (`sldprt.md` §2).
fn producing_hole<'a>(context: &Context<'a>, faces: &[Stored<'a>]) -> Option<&'a records::Feature> {
    let holes = holes_on_path(context, faces);
    let [hole] = holes[..] else {
        return None;
    };
    Some(hole)
}

/// The length that the dimension `name` of `record` states, as the parameter
/// of that record where the lane states one.
fn other_length(
    reader: &mut Reader<'_>,
    record: &records::Feature,
    name: &str,
) -> Option<Dimension<PositiveLength>> {
    let text = record.parameters.get(name)?;
    let owner = reader.context.features.get(&record.id).cloned();
    let parameter = owner.and_then(|owner| {
        let entries = reader.context.entries;
        entries.owned(&owner, name).cloned()
    });
    if let Some(parameter) = parameter {
        let entries = reader.context.entries;
        match entries.held(&parameter) {
            Some((kind, _)) if *kind == LENGTH => {
                reader.out.bound.push((parameter.clone(), LENGTH));
                return Some(Dimension::Parameter(parameter));
            }
            Some((kind, _)) if !matches!(kind, ValueKind::Native(_)) => return None,
            _ => {}
        }
    }
    let text = strip_diameter_modifier(text).unwrap_or(text);
    if let Some(value) =
        parse_length_mm(text).and_then(|value| PositiveLength::try_from(value).ok())
    {
        return Some(Dimension::Literal(value));
    }
    let factor = match reader.context.entries.length_unit {
        Some(unit) => {
            let (factor, quantity) = unit.canonical();
            (quantity == cadmpeg_ir::design::units::Quantity::LENGTH).then_some(factor)?
        }
        None => 1.0,
    };
    let number = super::super::parameters::bare_display_number(text)?;
    PositiveLength::new(number * factor).map(Dimension::Literal)
}

/// The names of the dimensions that a cosmetic-thread record states as its
/// nominal diameter and as its blind length, the later one of each winning
/// (`sldprt.md` §2).
fn thread_dimensions(record: &records::Feature) -> (Option<&str>, Option<&str>) {
    let mut diameter = None;
    let mut blind = None;
    for content in &record.content {
        let records::FeatureContent::Dimension(name) = content else {
            continue;
        };
        let Some(text) = record.parameters.get(name.as_str()) else {
            continue;
        };
        if strip_diameter_modifier(text).is_some() {
            diameter = Some(name.as_str());
        } else {
            blind = Some(name.as_str());
        }
    }
    (diameter, blind)
}

/// The thread of the hole `hole`: its nominal diameter and its thread length
/// (`sldprt.md` §2). The thread whose face component terminates at the hole
/// is the hole's thread; where no thread's face component does, the hole takes
/// the one thread whose face path traverses it.
fn attached_thread(reader: &mut Reader<'_>, hole: &str) -> Option<ThreadSpec> {
    let thread = {
        let context = reader.context;
        let mut terminated = Vec::new();
        let mut traversed = Vec::new();
        for record in context
            .read
            .histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|record| classify(record) == Some(FeatureClass::CosmeticThread))
        {
            let mut terminates = false;
            let mut names = false;
            for face in context.read.faces(record) {
                terminates |= face.owner == Some(hole);
                names |= face.producers.iter().any(|producer| producer == hole);
            }
            if terminates {
                terminated.push(record.id.clone());
            } else if names {
                traversed.push(record.id.clone());
            }
        }
        match (terminated.as_slice(), traversed.as_slice()) {
            ([thread], _) | ([], [thread]) => Some(thread.clone()),
            _ => None,
        }
    }?;
    let context = reader.context;
    let record = context.read.record_of_id(&thread)?;
    let (diameter, blind) = thread_dimensions(record);
    let major_diameter = other_length(reader, record, diameter?)?;
    // A thread that states no other length dimension is a through thread.
    let length = match blind {
        None => Some(ThreadLength::Full),
        Some(name) => other_length(reader, record, name).map(ThreadLength::Blind),
    };
    let pitch = reader.named_size("ThreadPitch", &LENGTH, PositiveLength::new);
    reader.inferred("definition.operation.value.thread.major_diameter");
    reader.inferred("definition.operation.value.thread.length");
    Some(ThreadSpec {
        major_diameter: Some(major_diameter),
        length,
        pitch,
        ..UNREAD_THREAD
    })
}

/// A cosmetic thread: its diameter is the dimension shown as one, else that
/// of the one thread of the holes on the path of its face, a value where
/// several holes show it; its length is its other dimension, else that of its
/// face.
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
        let mut threads = holes_on_path(context, &faces)
            .into_iter()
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
    let hole = producing_hole(context, &faces);
    let standard = hole.and_then(|hole| reader.hole_data_of(hole).designation.value());
    if standard.is_some() {
        reader.inferred("definition.operation.value.spec.standard");
    }
    let pitch = hole.and_then(|hole| other_length(&mut reader, hole, "ThreadPitch"));
    if pitch.is_some() {
        reader.inferred("definition.operation.value.spec.pitch");
    }
    reader.unread(match (standard.is_some(), pitch.is_some()) {
        (false, false) => "the standard, the pitch and the hand of a thread",
        (false, true) => "the standard and the hand of a thread",
        (true, false) => "the pitch and the hand of a thread",
        (true, true) => "the hand of a thread",
    });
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
            standard,
            major_diameter,
            length,
            pitch,
            modeled: Some(Dimension::Literal(false)),
            ..UNREAD_THREAD
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A thread that the body holds as helical geometry (`moSweepThread_c`).
pub(super) fn modeled_thread(mut reader: Reader<'_>) -> FeatureOperation {
    let face = reader.unread_picks("the face of a modeled thread");
    let start = reader.unread_picks("the start edge of a modeled thread");
    reader.unread("the profile, the pitch, the length and the hand of a modeled thread");
    FeatureOperation::Thread(Box::new(Thread {
        face,
        start: Some(start),
        spec: ThreadSpec {
            modeled: Some(Dimension::Literal(true)),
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
