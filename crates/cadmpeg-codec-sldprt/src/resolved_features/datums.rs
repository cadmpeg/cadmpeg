// SPDX-License-Identifier: Apache-2.0
//! The reference planes, axes, points and coordinate systems of a part, read
//! from their feature-input objects, and the plane each offset plane is
//! offset from.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact_reference_planes::principal_sketch_frame;
use super::reference_geometry::{
    coordinate_systems, reference_axes, reference_planes, reference_points,
};
use super::stream_votes::StreamVotes;
use crate::classification::FeatureClass;
use crate::history::classify::{HistoryMetadata, HistoryRoles, PrincipalPlanes};
use crate::history::literals::{format_length_mm, parse_dimension_display_length};
use crate::history::project::{feature_ordinal, neutral_feature_id, source_ordered};
use crate::records::classify;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use cadmpeg_core::decode::unique_index;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use std::collections::{HashMap, HashSet};

pub(crate) type PlaneFrame = (Point3, Vector3, Vector3);

pub(crate) type AxesFrame = (Point3, Vector3, Vector3, Vector3);

#[derive(Debug, Default)]
pub(crate) struct Datums {
    pub(crate) planes: HashMap<String, Plane>,
    pub(crate) offsets: HashMap<String, Offset>,
    pub(crate) placed: HashMap<String, PlaneFrame>,
    pub(crate) axes: HashMap<String, Axis>,
    pub(crate) points: HashMap<String, Point3>,
    pub(crate) frames: HashMap<String, AxesFrame>,
    pub(crate) offset_sides: OffsetSideReport,
}

/// What the object of a reference plane stores (`sldprt.md` §2).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Plane {
    pub(crate) fixed: bool,
    pub(crate) frame: Option<PlaneFrame>,
    pub(crate) constructed: bool,
    pub(crate) head: Option<(Point3, Vector3)>,
    pub(crate) d1: Option<Length>,
    pub(crate) displayed: bool,
    pub(crate) support: Option<PlaneFrame>,
    pub(crate) source: Option<String>,
    pub(crate) face: Option<PlaneFace>,
    pub(crate) face_owner: Option<String>,
    pub(crate) frame_form: PlaneDataForm,
}

/// How the frame of a plane-data object written as a class token reads
/// (`sldprt.md` §2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaneDataForm {
    #[default]
    Agreed,
    /// The 121-byte matrix form and the 97-byte fixed form read different
    /// frames, and the matrix frame owns the fixed form's bytes.
    MatrixAssumed,
    /// Frame records were read, but the streams disagreed or could not settle.
    Disagreed,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlaneFace {
    Alias { identity: u32, owner: u32 },
    Components(Vec<u32>),
}

impl Plane {
    pub(crate) fn axes(&self) -> Option<(Vector3, Vector3)> {
        self.frame.map(|(_, normal, u_axis)| (normal, u_axis))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offset {
    pub(crate) distance: Length,
    pub(crate) reference: Option<OffsetReference>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OffsetReference {
    Plane(String),
    Support(PlaneFrame),
    Face(PlaneFace),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Axis {
    pub(crate) line: Option<(Point3, Vector3)>,
    pub(crate) planes: Option<[u32; 2]>,
}

#[derive(Debug, Default)]
pub(crate) struct OffsetSideReport {
    pub(crate) unstated: NamedCount,
    pub(crate) contradicted: NamedCount,
    pub(crate) displayed: NamedCount,
}

impl OffsetSideReport {
    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let Self {
            unstated,
            contradicted,
            displayed,
        } = self;
        let mut losses = Vec::new();
        if !unstated.is_empty() {
            losses.push(
                crate::loss::SldprtLossCode::FeatureOffsetPlaneSideAssumed.note(format!(
                    "{} offset reference plane(s) ({unstated}) keep the side of the source plane \
                     that the sign of D1 gives: D1 is a magnitude, and neither a stored frame of \
                     the object nor the point and normal of its plane-data object states the \
                     side, or the plane's reference is a face whose plane the decoder does not \
                     read.",
                    unstated.count(),
                )),
            );
        }
        if !contradicted.is_empty() {
            losses.push(
                crate::loss::SldprtLossCode::FeatureOffsetPlaneFrameConflict.note(format!(
                    "{} offset reference plane(s) ({contradicted}) store a frame, or a point and \
                     normal, that is not the plane placed from the source plane at D1; each \
                     entry names what differs and the side the plane keeps, on the source \
                     plane's normal.",
                    contradicted.count(),
                )),
            );
        }
        if !displayed.is_empty() {
            losses.push(
                crate::loss::SldprtLossCode::FeatureOffsetPlaneDistanceDisplayed.note(format!(
                    "{} offset reference plane(s) ({displayed}) take their distance from the D1 \
                     display, rounded to the display precision: the decoder reads no value of \
                     the plane's D1 parameter object that the display shows. A bare display is \
                     read in the part's length unit, or in millimetres where the part states \
                     none.",
                    displayed.count(),
                )),
            );
        }
        losses
    }
}

impl Datums {
    pub(crate) fn plane_form_losses(&self) -> Vec<LossNote> {
        let mut planes = self
            .planes
            .iter()
            .filter(|(_, plane)| plane.frame_form == PlaneDataForm::MatrixAssumed)
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>();
        if planes.is_empty() {
            return Vec::new();
        }
        planes.sort_unstable();
        let mut named = NamedCount::default();
        for plane in planes {
            named.push(plane);
        }
        vec![
            crate::loss::SldprtLossCode::FeaturePlaneDataMatrixFormAssumed.note(format!(
                "{} reference plane(s) ({named}) store a plane-data object written as a class \
                 token whose bytes read as a 121-byte matrix frame and as a 97-byte fixed frame \
                 with different axes; each plane takes the matrix frame, which owns the bytes \
                 that the fixed form reads.",
                named.count(),
            )),
        ]
    }

    pub(crate) fn read(
        histories: &[FeatureHistory],
        lanes: &[FeatureInputLane],
        length_unit: Option<UnitSymbol>,
        votes: &mut StreamVotes,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            planes: reference_planes(histories, lanes, length_unit, votes)?,
            points: reference_points(histories, lanes, votes),
            frames: coordinate_systems(histories, lanes, votes),
            ..Self::default()
        })
    }

    pub(crate) fn state_distances(&self, histories: &mut [FeatureHistory]) {
        for feature in histories
            .iter_mut()
            .flat_map(|history| &mut history.features)
        {
            let Some(distance) = self.planes.get(&feature.id).and_then(|plane| plane.d1) else {
                continue;
            };
            feature.parameters.insert(
                cadmpeg_core::nonblank_literal!("D1"),
                format_length_mm(distance),
            );
        }
    }

    pub(crate) fn place(
        &mut self,
        histories: &[FeatureHistory],
        lanes: &[FeatureInputLane],
        votes: &mut StreamVotes,
    ) -> Result<(), CodecError> {
        let mut nodes = Nodes::new(histories, &self.planes)?;
        self.offset_sides = nodes.resolve();
        self.offsets = nodes.offsets();
        let placed = nodes.placements();
        let by_source = unique_index(nodes.0.iter().zip(&placed).filter_map(|(node, frame)| {
            Some(((node.history, node.record.source_value()?), *frame))
        }));
        let by_source = by_source
            .into_iter()
            .filter_map(|(source, frame)| Some((source, frame??)))
            .collect();
        self.axes = reference_axes(histories, lanes, &by_source, votes);
        self.placed = nodes
            .0
            .iter()
            .zip(placed)
            .filter_map(|(node, frame)| Some((node.record.id.clone(), frame?)))
            .collect();
        Ok(())
    }
}

pub(super) fn plane_distance(feature: &Feature, plane: Option<&Plane>) -> Option<Length> {
    plane.and_then(|plane| plane.d1).or_else(|| {
        feature
            .parameters
            .get("D1")
            .and_then(|text| parse_dimension_display_length(text))
    })
}

const EPS_OFFSET_AXES_NORMAL: f64 = 1.0e-8;
const EPS_OFFSET_AXES_U: f64 = 1.0e-9;

/// The frame of the plane at `distance` from the plane `source`, along its
/// normal. The normal and the u axis `stored` in the object of the offset
/// plane give the u axis, where the stored normal points the way of the source
/// normal and the axis lies in the plane; the source gives it otherwise
/// (`sldprt.md` §2).
pub(crate) fn offset_frame(
    (origin, normal, u_axis): PlaneFrame,
    distance: Length,
    stored: Option<(Vector3, Vector3)>,
) -> PlaneFrame {
    let length = normal.norm();
    let own = stored.filter(|(own_normal, own_u)| {
        let lengths = [length, own_normal.norm(), own_u.norm()];
        lengths
            .iter()
            .all(|length| length.is_finite() && *length > f64::EPSILON)
            && normal.dot(*own_normal) >= (1.0 - EPS_OFFSET_AXES_NORMAL) * lengths[0] * lengths[1]
            && normal.dot(*own_u).abs() <= EPS_OFFSET_AXES_U * lengths[0] * lengths[2]
    });
    let step = normal.scale(distance.get() / length);
    (
        Point3::new(origin.x + step.x, origin.y + step.y, origin.z + step.z),
        normal,
        own.map_or(u_axis, |(_, own_u)| own_u),
    )
}

pub(crate) fn place_chains<F: Copy>(
    frames: &mut [Option<F>],
    parent: impl Fn(usize) -> Option<usize>,
    step: impl Fn(usize, F) -> Option<F>,
) {
    let mut children = HashMap::<usize, Vec<usize>>::new();
    let mut placed = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        if frame.is_some() {
            placed.push(index);
        } else if let Some(parent) = parent(index) {
            children.entry(parent).or_default().push(index);
        }
    }
    while let Some(index) = placed.pop() {
        let Some(frame) = frames[index] else {
            continue;
        };
        for child in children.remove(&index).into_iter().flatten() {
            frames[child] = step(child, frame);
            placed.push(child);
        }
    }
}

const OFFSET_FRAME_TOLERANCE: f64 = 1.0e-8;
pub(super) const PARALLEL_NORMAL_SINE: f64 = 1.414_213_558_837_556e-4;

fn same_scalar(left: f64, right: f64) -> bool {
    (left - right).abs() <= OFFSET_FRAME_TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

pub(super) fn parallel_plane_offset(
    source: (Point3, Vector3),
    plane: (Point3, Vector3),
    sine: f64,
) -> Option<(f64, f64)> {
    let normal = UnitVector3::normalized(source.1)?;
    let (_, signed) = parallel::planes(
        (source.0, normal),
        (plane.0, UnitVector3::normalized(plane.1)?),
        sine,
    )?;
    let displacement = plane.0.vector_from(source.0);
    Some((signed, normal.perpendicular_part(displacement).norm()))
}

/// Whether two planes are one plane: parallel, and no farther apart than the
/// larger of `floor` and `relative` times the largest coordinate of their
/// points, which counts as at least 1.
pub(super) fn coplanar(
    left: (Point3, Vector3),
    right: (Point3, Vector3),
    [floor, relative]: [f64; 2],
) -> bool {
    let scale = [left.0, right.0]
        .into_iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    parallel_plane_offset(left, right, PARALLEL_NORMAL_SINE)
        .is_some_and(|(distance, _)| distance.abs() <= floor.max(relative * scale))
}

pub(crate) fn same_plane(
    (origin, normal, _): PlaneFrame,
    (other, other_normal, _): PlaneFrame,
) -> bool {
    coplanar(
        (origin, normal),
        (other, other_normal),
        [0.0, OFFSET_FRAME_TOLERANCE],
    )
}

/// What an offset reference plane's stored frame says of the plane the decoder
/// places from its source plane and `D1` (`sldprt.md` §2).
#[derive(Debug, PartialEq)]
enum StoredOffsetSide {
    Stated(Length),
    Unstated,
    Contradicted(&'static str),
}

/// `D1` is a magnitude. A stored frame parallel to the source plane at the
/// absolute `D1` from it states the side, wherever its origin lies in that
/// plane; a stored frame in the source plane is the source plane's frame and
/// states none (`sldprt.md` §2).
fn stored_offset_side(
    stored: Option<(Point3, Vector3)>,
    source: (Point3, Vector3),
    distance: Length,
) -> StoredOffsetSide {
    let Some(stored) = stored else {
        return StoredOffsetSide::Unstated;
    };
    let Some((signed, _)) = parallel_plane_offset(source, stored, PARALLEL_NORMAL_SINE) else {
        return StoredOffsetSide::Contradicted("normal not parallel to the source plane");
    };
    if same_scalar(signed.abs(), distance.get().abs()) {
        return Length::new(distance.get().abs().copysign(signed))
            .map_or(StoredOffsetSide::Unstated, StoredOffsetSide::Stated);
    }
    if same_scalar(signed, 0.0) {
        return StoredOffsetSide::Unstated;
    }
    StoredOffsetSide::Contradicted("parallel at a distance other than D1")
}

#[derive(Clone, Debug)]
enum Reference {
    Node(usize),
    Support(PlaneFrame),
    Face(PlaneFace),
}

struct Node<'a> {
    record: &'a Feature,
    label: String,
    history: usize,
    ordinal: u64,
    principal: bool,
    base: Option<PlaneFrame>,
    offset: Option<(Length, Option<Reference>)>,
    plane: Option<&'a Plane>,
}

impl Node<'_> {
    fn frame(&self) -> Option<PlaneFrame> {
        self.plane?.frame
    }

    fn axes(&self) -> Option<(Vector3, Vector3)> {
        self.plane?.axes()
    }

    fn support(&self) -> Option<PlaneFrame> {
        self.plane?.support
    }

    fn stored(&self) -> Option<(Point3, Vector3)> {
        let plane = self.plane?;
        plane
            .frame
            .map(|(origin, normal, _)| (origin, normal))
            .or(plane.head)
    }

    fn side(
        &self,
        source: (Point3, Vector3),
        distance: Length,
        report: &mut OffsetSideReport,
    ) -> Length {
        let label = self.label.as_str();
        let frame = stored_offset_side(
            self.frame().map(|(origin, normal, _)| (origin, normal)),
            source,
            distance,
        );
        let head = self.plane.and_then(|plane| plane.head);
        match (frame, stored_offset_side(head, source, distance)) {
            (StoredOffsetSide::Stated(stated), StoredOffsetSide::Stated(other))
                if !same_scalar(distance.get(), 0.0)
                    && other.get().signum() != stated.get().signum() =>
            {
                report.contradicted.push(format!(
                    "{label}: plane-data point on the other side of the stored frame; the \
                     frame's side kept"
                ));
                stated
            }
            (StoredOffsetSide::Stated(stated), _) => stated,
            (frame, StoredOffsetSide::Stated(stated)) => {
                if let StoredOffsetSide::Contradicted(difference) = frame {
                    report.contradicted.push(format!(
                        "{label}: stored frame {difference}; the plane-data point's side kept"
                    ));
                }
                stated
            }
            (StoredOffsetSide::Contradicted(difference), _) => {
                report.contradicted.push(format!(
                    "{label}: stored frame {difference}; D1's sign kept"
                ));
                distance
            }
            (StoredOffsetSide::Unstated, StoredOffsetSide::Contradicted(difference)) => {
                report.contradicted.push(format!(
                    "{label}: plane-data point {difference}; D1's sign kept"
                ));
                distance
            }
            (StoredOffsetSide::Unstated, StoredOffsetSide::Unstated) => {
                if !same_scalar(distance.get(), 0.0) {
                    report.unstated.push(label);
                }
                distance
            }
        }
    }
}

struct Nodes<'a>(Vec<Node<'a>>);

impl<'a> Nodes<'a> {
    fn new(
        histories: &'a [FeatureHistory],
        planes: &'a HashMap<String, Plane>,
    ) -> Result<Self, CodecError> {
        let mut nodes = Vec::new();
        for (history_index, history) in histories.iter().enumerate() {
            let roles = HistoryRoles::new(&history.features);
            let metadata = HistoryMetadata::new(&history.features);
            let source_ordered = source_ordered(history);
            let principal_planes = PrincipalPlanes::new(&history.features);
            for feature in &history.features {
                if metadata.contains(feature) {
                    continue;
                }
                let plane = planes.get(&feature.id);
                let reference_plane = classify(feature) == Some(FeatureClass::ReferencePlane)
                    && roles.role(feature).is_none();
                let distance = reference_plane
                    .then(|| plane_distance(feature, plane))
                    .flatten();
                let principal = if distance.is_none() {
                    principal_planes.of(feature)
                } else {
                    None
                };
                let base = principal.map(principal_sketch_frame).or_else(|| {
                    plane
                        .filter(|_| reference_plane && distance.is_none())
                        .and_then(|plane| plane.frame)
                });
                nodes.push(Node {
                    record: feature,
                    label: if feature.name.is_empty() {
                        neutral_feature_id(&feature.id)?.as_str().to_owned()
                    } else {
                        feature.name.clone()
                    },
                    history: history_index,
                    ordinal: feature_ordinal(feature, source_ordered),
                    principal: principal.is_some(),
                    base,
                    offset: distance.map(|distance| (distance, None)),
                    plane,
                });
            }
        }
        let index = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.record.id.as_str(), index))
            .collect::<HashMap<_, _>>();
        let mut references = Vec::new();
        for node in &nodes {
            references.push(node.plane.and_then(|plane| {
                if let Some(source) = &plane.source {
                    return index
                        .get(source.as_str())
                        .copied()
                        .filter(|named| {
                            classify(nodes[*named].record) == Some(FeatureClass::ReferencePlane)
                        })
                        .map(Reference::Node);
                }
                plane
                    .support
                    .map(Reference::Support)
                    .or_else(|| plane.face.clone().map(Reference::Face))
            }));
        }
        for (node, stated) in nodes.iter_mut().zip(references) {
            if let Some((_, reference)) = &mut node.offset {
                *reference = stated;
            }
        }
        Ok(Self(nodes))
    }

    fn resolve(&mut self) -> OffsetSideReport {
        let mut report = OffsetSideReport::default();
        for node in &self.0 {
            if node.offset.is_some() && node.plane.is_some_and(|plane| plane.displayed) {
                report.displayed.push(&node.label);
            }
        }
        let mut aliases = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(index, node)| match node.offset {
                Some((distance, Some(Reference::Node(reference))))
                    if same_scalar(distance.get(), 0.0) =>
                {
                    Some((index, reference))
                }
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        for index in 0..self.0.len() {
            if matches!(self.0[index].offset, Some((_, Some(Reference::Node(_)))))
                && !self.compatible(index)
            {
                if let Some((_, reference)) = &mut self.0[index].offset {
                    *reference = None;
                }
            }
        }
        let mut frames = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(index, node)| Some((index, node.base?)))
            .collect::<HashMap<_, _>>();
        let mut dependents = self.dependents();
        let mut unbound = self.unbound();
        let mut placed = (0..self.0.len())
            .filter(|index| frames.contains_key(index))
            .collect::<Vec<_>>();
        // it, so the binding does not depend on the listing order. A plane that
        // no chain places, as one that is offset from a face, counts by its own
        // stored frame. It can be the source once the chains grow no more.
        let mut chains_end = false;
        loop {
            self.place_chains(&mut placed, &dependents, &mut frames, &mut report);
            let mut candidates = HashMap::<usize, Vec<usize>>::new();
            for index in placed.drain(..) {
                candidates
                    .entry(self.0[index].history)
                    .or_default()
                    .push(index);
            }
            let before = unbound.len();
            unbound.retain_mut(|plane| {
                let history = self.0[plane.index].history;
                for &candidate in candidates.get(&history).into_iter().flatten() {
                    let Some(&frame) = frames.get(&candidate) else {
                        continue;
                    };
                    if let Some(distance) = self.binding_distance(plane, candidate, frame) {
                        plane.placed.push((candidate, distance));
                    }
                }
                let Some((reference, distance)) =
                    self.binding(plane, &frames, &aliases, chains_end)
                else {
                    return true;
                };
                self.0[plane.index].offset = Some((distance, Some(Reference::Node(reference))));
                if same_scalar(distance.get(), 0.0) {
                    aliases.insert(plane.index, reference);
                }
                dependents.entry(reference).or_default().push(plane.index);
                if self.place(plane.index, reference, &mut frames, &mut report) {
                    placed.push(plane.index);
                }
                false
            });
            if unbound.len() == before {
                if chains_end {
                    break;
                }
                chains_end = true;
            }
        }
        // The other planes stand on their support, or where their own frame is,
        // and so do the chains on them.
        for index in 0..self.0.len() {
            if frames.contains_key(&index) {
                continue;
            }
            let node = &self.0[index];
            let support = match &node.offset {
                Some((_, Some(Reference::Node(_)))) => continue,
                Some((distance, None)) => node.support().map(|support| (*distance, support)),
                Some((distance, Some(Reference::Support(support)))) => Some((*distance, *support)),
                Some((_, Some(Reference::Face(_)))) | None => None,
            };
            let frame = if let Some((distance, support)) = support {
                let sided = node.side((support.0, support.1), distance, &mut report);
                let frame = offset_frame(support, sided, node.axes());
                self.0[index].offset = Some((sided, Some(Reference::Support(support))));
                Some(frame)
            } else {
                node.frame()
            };
            if let Some(frame) = frame {
                frames.insert(index, frame);
                placed.push(index);
            }
        }
        self.place_chains(&mut placed, &dependents, &mut frames, &mut report);
        for node in &self.0 {
            if let Some((distance, Some(Reference::Face(_)))) = &node.offset {
                if !same_scalar(distance.get(), 0.0) {
                    report.unstated.push(&node.label);
                }
            }
        }
        report
    }

    fn compatible(&self, index: usize) -> bool {
        let node = &self.0[index];
        let Some((distance, Some(Reference::Node(named)))) = node.offset else {
            return false;
        };
        let Some(reference) = self.0.get(named).filter(|_| named != index) else {
            return false;
        };
        if reference.ordinal < node.ordinal {
            return true;
        }
        if reference.principal && node.support().is_none() {
            return true;
        }
        let Some((frame, own)) = reference
            .base
            .or_else(|| {
                reference.offset.as_ref()?;
                reference.frame()
            })
            .zip(node.frame())
        else {
            return false;
        };
        let parallel =
            parallel_plane_offset((frame.0, frame.1), (own.0, own.1), PARALLEL_NORMAL_SINE);
        parallel.is_some_and(|(signed, tangent)| {
            same_scalar(tangent, 0.0) && same_scalar(signed.abs(), distance.get().abs())
        }) || (reference.base.is_some()
            && parallel.is_some()
            && node
                .support()
                .is_none_or(|support| same_plane(support, frame)))
    }

    fn dependents(&self) -> HashMap<usize, Vec<usize>> {
        let mut dependents = HashMap::<usize, Vec<usize>>::new();
        for (index, node) in self.0.iter().enumerate() {
            if let Some((_, Some(Reference::Node(reference)))) = node.offset {
                dependents.entry(reference).or_default().push(index);
            }
        }
        dependents
    }

    /// Whether the plane `index` is `target`, or is offset from it through the
    /// planes that the offsets name.
    fn depends_on(&self, mut index: usize, target: usize) -> bool {
        let mut visited = HashSet::new();
        while visited.insert(index) {
            if index == target {
                return true;
            }
            match self.0[index].offset {
                Some((_, Some(Reference::Node(reference)))) => index = reference,
                _ => return false,
            }
        }
        false
    }

    /// one: the frame of the source plane, or an own frame apart from it.
    fn unbound(&self) -> Vec<UnboundPlane> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                let (distance, None | Some(Reference::Support(_))) = node.offset.as_ref()? else {
                    return None;
                };
                let stored = node.stored();
                if node.support().is_none()
                    && (stored.is_none() || same_scalar(distance.get(), 0.0))
                {
                    return None;
                }
                let mut plane = UnboundPlane {
                    index,
                    distance: distance.get(),
                    stored,
                    placed: Vec::new(),
                    unplaced: Vec::new(),
                };
                for (candidate, other) in self.0.iter().enumerate() {
                    if other.history != node.history || other.base.is_some() {
                        continue;
                    }
                    let distance = other
                        .frame()
                        .and_then(|frame| self.binding_distance(&plane, candidate, frame));
                    plane
                        .unplaced
                        .extend(distance.map(|distance| (candidate, distance)));
                }
                Some(plane)
            })
            .collect()
    }

    /// The only plane that the stored frames of `plane` show, and the signed
    /// distance from it. A plane outside `frames` counts by its own stored
    /// frame, and is a source only when the `chains_end`.
    fn binding(
        &self,
        plane: &UnboundPlane,
        frames: &HashMap<usize, PlaneFrame>,
        aliases: &HashMap<usize, usize>,
        chains_end: bool,
    ) -> Option<(usize, Length)> {
        if plane.placed.is_empty() && !chains_end {
            return None;
        }
        let unplaced = plane
            .unplaced
            .iter()
            .filter(|(candidate, _)| !frames.contains_key(candidate));
        let mut bound: Option<(usize, usize, f64)> = None;
        for &(candidate, distance) in plane.placed.iter().chain(unplaced) {
            if self.depends_on(candidate, plane.index) {
                continue;
            }
            let source = root(candidate, aliases);
            bound = match bound {
                Some((other, ..)) if other != source => return None,
                Some((_, first, _)) if first < candidate => bound,
                _ => Some((source, candidate, distance)),
            };
        }
        let (source, _, distance) = bound?;
        Some((source, Length::new(distance)?))
    }

    /// The signed distance of `plane` from the plane `candidate` on `frame`,
    /// when its stored frames show it to be offset from that plane. A distance
    /// whose side they do not show keeps its sign.
    fn binding_distance(
        &self,
        plane: &UnboundPlane,
        candidate: usize,
        frame: PlaneFrame,
    ) -> Option<f64> {
        let node = &self.0[plane.index];
        let other = &self.0[candidate];
        let support = node.support();
        if other.ordinal >= node.ordinal && !(support.is_some() && other.principal) {
            return None;
        }
        if support.is_some_and(|support| !same_plane(support, frame)) {
            return None;
        }
        let sided = plane.stored.and_then(|stored| {
            let (signed, tangent) =
                parallel_plane_offset((frame.0, frame.1), stored, PARALLEL_NORMAL_SINE)?;
            (same_scalar(tangent, 0.0) && same_scalar(signed.abs(), plane.distance.abs()))
                .then(|| plane.distance.abs().copysign(signed))
        });
        sided.or_else(|| support.map(|_| plane.distance))
    }

    /// Places the offset planes on the planes `placed`, those on them, and so
    /// on, and adds them to `placed`.
    fn place_chains(
        &mut self,
        placed: &mut Vec<usize>,
        dependents: &HashMap<usize, Vec<usize>>,
        frames: &mut HashMap<usize, PlaneFrame>,
        report: &mut OffsetSideReport,
    ) {
        let mut next = 0_usize;
        while let Some(&reference) = placed.get(next) {
            let Some(following) = next.checked_add(1) else {
                break;
            };
            next = following;
            for &index in dependents.get(&reference).into_iter().flatten() {
                if self.place(index, reference, frames, report) {
                    placed.push(index);
                }
            }
        }
    }

    fn place(
        &mut self,
        index: usize,
        reference: usize,
        frames: &mut HashMap<usize, PlaneFrame>,
        report: &mut OffsetSideReport,
    ) -> bool {
        let node = &mut self.0[index];
        let (false, Some(&source), Some((stated, _))) = (
            frames.contains_key(&index),
            frames.get(&reference),
            &node.offset,
        ) else {
            return false;
        };
        let sided = node.side((source.0, source.1), *stated, report);
        if let Some((distance, _)) = &mut node.offset {
            *distance = sided;
        }
        frames.insert(index, offset_frame(source, sided, node.axes()));
        true
    }

    fn offsets(&self) -> HashMap<String, Offset> {
        self.0
            .iter()
            .filter_map(|node| {
                let (distance, reference) = node.offset.as_ref()?;
                let reference = reference.as_ref().map(|reference| match reference {
                    Reference::Node(node) => {
                        OffsetReference::Plane(self.0[*node].record.id.clone())
                    }
                    Reference::Support(frame) => OffsetReference::Support(*frame),
                    Reference::Face(face) => OffsetReference::Face(face.clone()),
                });
                Some((
                    node.record.id.clone(),
                    Offset {
                        distance: *distance,
                        reference,
                    },
                ))
            })
            .collect()
    }

    fn placements(&self) -> Vec<Option<PlaneFrame>> {
        let mut frames = self
            .0
            .iter()
            .map(|node| {
                node.base.or(match &node.offset {
                    Some((distance, Some(Reference::Support(frame)))) => {
                        Some(offset_frame(*frame, *distance, node.axes()))
                    }
                    _ => None,
                })
            })
            .collect::<Vec<_>>();
        place_chains(
            &mut frames,
            |index| match self.0[index].offset {
                Some((_, Some(Reference::Node(reference)))) => Some(reference),
                _ => None,
            },
            |index, source| {
                let node = &self.0[index];
                let (distance, _) = node.offset.as_ref()?;
                Some(offset_frame(source, *distance, node.axes()))
            },
        );
        frames
    }
}

/// show it to be offset from and its signed distance from each.
struct UnboundPlane {
    index: usize,
    /// Its stored distance.
    distance: f64,
    /// The point and normal of its own frame.
    stored: Option<(Point3, Vector3)>,
    /// The planes that a chain places.
    placed: Vec<(usize, f64)>,
    /// The offset planes where their own stored frames are.
    unplaced: Vec<(usize, f64)>,
}

fn root(mut index: usize, aliases: &HashMap<usize, usize>) -> usize {
    let mut visited = HashSet::new();
    while visited.insert(index) {
        match aliases.get(&index) {
            Some(&parent) => index = parent,
            None => break,
        }
    }
    index
}

#[cfg(test)]
mod tests;
