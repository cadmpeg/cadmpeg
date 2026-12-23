//! Sketch profile projection from marker and compact records.

use super::assembly::is_supplemental_config_lane;
use super::bindings::history_metadata_ids;
use super::compact_reference_planes::CompactReferencePlaneIndex;
use super::compact_reference_planes::{PlaneBinding, PlaneBindings};
use super::curves::{
    closed_marker_profiles, closed_marker_profiles_allowing_shared_endpoints,
    compact_bounded_curve_tangent, compact_legacy_rectangle_line_endpoints,
    compact_line_chain_addresses, compact_line_region_addresses,
    complete_ordered_compact_line_profile, current_compact_rectangle_line_endpoints,
    current_wide_rectangle_line_endpoints, indexed_rectangle_from_line_cycle,
    lane_sketch_plane_frames, legacy_extended_rectangle_diagonal_endpoint,
    legacy_extended_rectangle_line_endpoints, ordered_rectangle_corners,
    resolve_connected_marker_arcs, resolve_slot_marker_arcs, resolve_two_center_semicircle_profile,
    tangent_bounded_curve, unique_dimensioned_rectangle_markers,
};
use super::endpoints::{
    auxiliary_profile_record, compact_legacy_code_one_line_endpoint_indices,
    compact_legacy_curve_endpoint_indices, compact_legacy_profile_full_circle,
    compact_legacy_terminal_diameter_circle, compact_profile_full_circle, coordinate_circle_radius,
    coordinate_ellipse_axes, coordinate_roster_arc_center, coordinate_roster_full_circle,
    current_compact_roster_selected_axis, current_indexed_arc_reverses_center_sweep,
    current_profile_circle_dimension, equal_index_coordinate_roster_full_circle,
    extended_declared_inline_line_endpoints, extended_geometry_full_circle,
    extended_identity_inline_line_endpoints, extended_linked_inline_line_endpoints,
    extended_wide_construction_line_roster_indices, implicit_coordinate_roster_curve_endpoints,
    indexed_arc_uses_coordinate_center, inferred_point_coordinates_by_index,
    legacy_compact_diameter_arc_center, legacy_coordinate_circle_radius,
    legacy_direct_compact_selected_axis_endpoint_indices, legacy_marker104_arc_center,
    legacy_profile_radial_circle, legacy_undetailed_profile_line, legacy_unlocated_geometry_handle,
    marker_is_selected_construction_line, marker_profile_curve_role, minor_arc_geometry,
    output_curve_endpoint_markers, packed_compact_legacy_curve_endpoint_indices,
    relation_reference_curve_record, terminal_relation_class_offset, unique_arc_center_marker,
    wide_coordinate_roster_full_circle,
};
use super::grid::quantize;
use super::holes::SupportFrame;
use super::markers::{
    compact_legacy_142_profile_curve_endpoints, inline_arc_coordinates,
    legacy_140_profile_point_variant_coordinates, marker_is_geometry_locus,
};
use super::projections::bind_circular_profile_by_dimension;
use super::reference_geometry::reference_plane_frame_key;
use super::relation_geometry::{declared_entity_handle_circular_marker, owned_relation_parameters};
use super::relation_loci::same_dimension_length;
use super::scalars::FeatureObjectNames;
use super::sketch_lists::{
    construction_record, external_record, helper_record, listed_entity, off_chord_arc,
    point_coordinates, unchecked_record_conflict, ChordConflict, FramedCurve, ListedEntity,
    SketchRecordLists, CURVE_RECORD_NOT_LISTED,
};
use super::sketch_projection::is_profile_stream_sketch;
use super::stream_readings::{
    addition, is_revolve_profile, marker_reading, note_dropped_reading, EntityIndex, MarkerReading,
    SolidEdges, UnboundMarkerReading, UnboundReason,
};
use super::transforms::{
    sketch_frame_marker_transform, MarkerTransform, COMPACT_SKETCH_KIND, LEGACY_CONFIG_SKETCH_KIND,
    MARKER_SKETCH_KIND,
};
use super::typed_relations::{
    current_undetailed_bounded_curve_is_line, marker_curve_endpoint_markers,
};
use super::{is_class_token, SKETCH_POINT_TOLERANCE};
use crate::classification::{native_object_class, NativeClassKind};
use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::relations::SketchConstraint;
use crate::design_read::sketches::{
    EllipseRadii, Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SketchGeometryDefinition,
    SketchGeometryKind, SketchPlacement, SketchTextSize,
};
use crate::records::{
    FeatureInputLane, FeatureInputRelationFamily, SketchInputEntity, SketchInputKind,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::u64_from_index;

/// The sketch arenas and their annotations, updated together by one binding.
pub(crate) struct SketchArenas<'a> {
    pub(crate) sketches: &'a mut Vec<Sketch>,
    pub(crate) sketch_entities: &'a mut Vec<SketchEntity>,
    pub(crate) sketch_constraints: &'a mut Vec<SketchConstraint>,
    pub(crate) annotations: &'a mut Annotations,
}

/// Node positions by record, in node order.
struct NodePositions(HashMap<String, Vec<usize>>);

impl NodePositions {
    fn new(nodes: &[Node]) -> Self {
        let mut positions = HashMap::<_, Vec<_>>::new();
        for (position, node) in nodes.iter().enumerate() {
            positions
                .entry(node.native_ref.clone())
                .or_default()
                .push(position);
        }
        Self(positions)
    }

    fn of(&self, native: &str) -> &[usize] {
        self.0.get(native).map_or(&[], Vec::as_slice)
    }

    fn first(&self, native: &str) -> Option<usize> {
        self.of(native).first().copied()
    }
}

/// Bit 15 of a class tag, set over the class's map index.
const CLASS_TAG_BIT: u16 = 0x8000;

/// The word that opens a long class tag, before a u32.
const LONG_TAG_WORD: u16 = 0x7fff;

/// The bit of that u32 that a class tag sets beside its class's map index.
const LONG_CLASS_TAG_BIT: u32 = 0x8000_0000;

/// The profile bodies and proved feature inputs of each lane (§2.3).
#[derive(Debug, Clone, Default)]
pub(crate) struct ExactProfiles {
    bodies: HashMap<String, Vec<crate::carchive::SketchProfile>>,
    planes: HashMap<String, Vec<crate::carchive::reader::SketchPlanePointer>>,
    /// The sketch texts the walk of each lane read, in stream order.
    pub(crate) texts: HashMap<String, Vec<crate::carchive::reader::WalkedText>>,
    face_refs: HashMap<String, Vec<crate::carchive::reader::WalkedFaceReference>>,
    plane_face_refs: HashMap<String, HashMap<usize, Vec<usize>>>,
    end_specs: HashMap<String, Vec<crate::carchive::reader::WalkedEndSpec>>,
    /// Where the walk of each lane read a thin wall spec, and its wall type, in
    /// stream order.
    thin_walls: HashMap<String, Vec<(usize, u32)>>,
    /// The chamfers that the walk of each lane read.
    chamfers: HashMap<String, Vec<crate::carchive::reader::WalkedChamfer>>,
    /// What the components of the references of each lane name, with the
    /// position after each, in stream order.
    entities: HashMap<String, Vec<(usize, Option<crate::carchive::reader::WalkedEntity>)>>,
    /// The lists of the edge references of each lane, by the place of their
    /// marker.
    edge_refs: HashMap<String, HashMap<u64, Vec<Vec<u32>>>>,
    /// The `moFromEndSpec_c` objects that start at a face, by lane id.
    starts: HashMap<String, Vec<crate::carchive::reader::WalkedStart>>,
    /// The length dimensions that the stream of each lane and its `Config-N` stream measure.
    measured_lengths: HashMap<String, Vec<super::setbacks::MeasuredLength>>,
    known_tags: HashMap<String, HashMap<u16, String>>,
    /// The classes that only a long class tag states, by map index.
    long_tags: HashMap<String, HashMap<u32, String>>,
    /// Where the walk of each lane stopped; a lane whose walk reached the
    /// end of its stream has no entry.
    stops: HashMap<String, crate::carchive::WalkStop>,
    /// The sweeps that the walk of each lane read.
    sweeps: HashMap<String, Vec<crate::carchive::reader::WalkedSweep>>,
    /// Where the walk of each lane read a component in an assembly context.
    contexts: HashMap<String, Vec<usize>>,
    hole_scopes: HashMap<String, Vec<(u32, Vec<u32>)>>,
    /// The modeled threads that the walk of each lane read.
    threads: HashMap<String, Vec<crate::carchive::reader::WalkedThread>>,
    pub(crate) inputs: HashMap<String, Vec<(String, String)>>,
    /// The suppression flag fields the walk of each lane read.
    pub(crate) flag_fields: HashMap<String, super::suppression::WalkedFields>,
}

impl ExactProfiles {
    /// Keep the suppression flag fields the walk of the lane `lane` read, in
    /// stream order; an identifier read more than once keeps its first field.
    pub(crate) fn insert_flag_fields(&mut self, lane: &str, fields: Vec<(u32, usize)>) {
        let mut walked = super::suppression::WalkedFields::new();
        for (id, at) in fields {
            walked.entry(id).or_insert(at);
        }
        self.flag_fields.insert(lane.to_owned(), walked);
    }

    /// Keep the profile bodies of the lane `lane`.
    pub(crate) fn insert(&mut self, lane: &str, profiles: Vec<crate::carchive::SketchProfile>) {
        self.bodies.insert(lane.to_owned(), profiles);
    }

    /// Keep the `sgSketch` plane pointers the walk of the lane `lane` read.
    pub(crate) fn insert_planes(
        &mut self,
        lane: &str,
        planes: Vec<crate::carchive::reader::SketchPlanePointer>,
    ) {
        self.planes.insert(lane.to_owned(), planes);
    }

    /// Keep walked `moFaceRef_c` face references, `moCompRefPlane_c` mappings,
    /// and tag-to-class declarations for `lane`.
    pub(crate) fn insert_face_details(
        &mut self,
        lane: &str,
        face_refs: Vec<crate::carchive::reader::WalkedFaceReference>,
        plane_face_refs: HashMap<usize, Vec<usize>>,
        known_tags: HashMap<u16, String>,
    ) {
        self.face_refs.insert(lane.to_owned(), face_refs);
        self.plane_face_refs
            .insert(lane.to_owned(), plane_face_refs);
        self.known_tags.insert(lane.to_owned(), known_tags);
    }

    /// Keep the length dimensions that the streams of the lane `lane` measure.
    pub(crate) fn insert_measured_lengths(
        &mut self,
        lane: &str,
        lengths: Vec<super::setbacks::MeasuredLength>,
    ) {
        self.measured_lengths.insert(lane.to_owned(), lengths);
    }

    /// The length dimensions that the streams of the lane `lane` measure.
    pub(crate) fn measured_lengths(&self, lane: &str) -> &[super::setbacks::MeasuredLength] {
        self.measured_lengths.get(lane).map_or(&[], Vec::as_slice)
    }

    /// Keep the thin wall specs that the walk of the lane `lane` read.
    pub(crate) fn insert_thin_walls(&mut self, lane: &str, walls: Vec<(usize, u32)>) {
        self.thin_walls.insert(lane.to_owned(), walls);
    }

    /// The wall type of the one thin wall spec in `span` of the lane `lane`.
    pub(crate) fn thin_wall(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<u32> {
        let walls = self.thin_walls.get(lane)?.iter();
        let mut walls = walls.filter(|(at, _)| span.contains(at));
        let (_, wall) = walls.next()?;
        walls.next().is_none().then_some(*wall)
    }

    /// Keep the chamfers that the walk of the lane `lane` read.
    pub(crate) fn insert_chamfers(
        &mut self,
        lane: &str,
        chamfers: Vec<crate::carchive::reader::WalkedChamfer>,
    ) {
        self.chamfers.insert(lane.to_owned(), chamfers);
    }

    /// The one chamfer named `name` that the walk of the lane `lane` read.
    pub(crate) fn chamfer(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedChamfer> {
        let chamfers = self.chamfers.get(lane)?.iter();
        let mut named = chamfers.filter(|chamfer| chamfer.name == name);
        named.next().filter(|_| named.next().is_none())
    }

    /// Keep what the components that the walk of the lane `lane` read name.
    pub(crate) fn insert_entities(
        &mut self,
        lane: &str,
        entities: Vec<(usize, Option<crate::carchive::reader::WalkedEntity>)>,
    ) {
        self.entities.insert(lane.to_owned(), entities);
    }

    /// Whether the walk of the lane `lane` stopped before the end of `span`.
    fn stopped_in(&self, lane: &str, span: &std::ops::Range<usize>) -> bool {
        self.walk_stop(lane).is_some_and(|stop| stop.at < span.end)
    }

    /// The distinct bodies that the first run of body components in `span` of
    /// the lane `lane` names, each by the list of a face of it. `None` where a
    /// component of the run names no body of this part, and where the walk
    /// stopped before the end of the span, which can hold more components.
    pub(crate) fn bodies(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&Vec<u32>>> {
        use crate::carchive::reader::WalkedEntity;
        if self.stopped_in(lane, span) {
            return None;
        }
        let entities = self.entities.get(lane)?;
        let first = entities.partition_point(|(end, _)| *end <= span.start);
        let mut bodies = Vec::new();
        let run = entities[first..]
            .iter()
            .take_while(|(end, _)| *end <= span.end)
            .map(|(_, entity)| entity)
            .skip_while(|entity| !matches!(entity, Some(WalkedEntity::Body(_))));
        for entity in run {
            let Some(WalkedEntity::Body(list)) = entity else {
                break;
            };
            let list = list.as_ref()?;
            if !bodies.contains(&list) {
                bodies.push(list);
            }
        }
        (!bodies.is_empty()).then_some(bodies)
    }

    /// Keep the lists of the edge references that the walk of the lane `lane`
    /// read, each with the place of its marker.
    pub(crate) fn insert_edge_refs(&mut self, lane: &str, refs: Vec<(usize, Vec<Vec<u32>>)>) {
        let refs = refs.into_iter();
        let by_marker = refs.map(|(marker, lists)| (u64_from_index(marker), lists));
        self.edge_refs.insert(lane.to_owned(), by_marker.collect());
    }

    /// The lists of the edge reference of the lane `lane` whose marker stands
    /// at `marker`.
    pub(crate) fn edge_ref(&self, lane: &str, marker: u64) -> Option<&Vec<Vec<u32>>> {
        self.edge_refs.get(lane)?.get(&marker)
    }

    /// Keep the `moEndSpec_c` objects the walk of the lane `lane` read, in stream order.
    pub(crate) fn insert_end_specs(
        &mut self,
        lane: &str,
        specs: Vec<crate::carchive::reader::WalkedEndSpec>,
    ) {
        self.end_specs.insert(lane.to_owned(), specs);
    }

    /// The `moEndSpec_c` objects that the walk of each lane read, by lane id.
    pub(crate) fn end_specs(
        &self,
    ) -> &HashMap<String, Vec<crate::carchive::reader::WalkedEndSpec>> {
        &self.end_specs
    }

    /// Keep the `moFromEndSpec_c` objects that start at a face in the lane `lane`.
    pub(crate) fn insert_starts(
        &mut self,
        lane: &str,
        starts: Vec<crate::carchive::reader::WalkedStart>,
    ) {
        self.starts.insert(lane.to_owned(), starts);
    }

    /// The `moFromEndSpec_c` objects that start at a face, by lane id.
    pub(crate) fn starts(&self) -> &HashMap<String, Vec<crate::carchive::reader::WalkedStart>> {
        &self.starts
    }

    /// Keep the classes that only a long class tag states in the lane `lane`.
    pub(crate) fn insert_long_tags(&mut self, lane: &str, long_tags: HashMap<u32, String>) {
        self.long_tags.insert(lane.to_owned(), long_tags);
    }

    /// The class that the walk of the lane `lane` gives the class tag that ends at `end` of
    /// `payload`: a u16 with bit 15 set, or u16 `0x7fff` and a u32 with bit 31 set.
    pub(crate) fn class_of_tag_before(
        &self,
        lane: &str,
        payload: &[u8],
        end: usize,
    ) -> Option<&str> {
        let long = end
            .checked_sub(6)
            .filter(|&at| View::u16_le_at(payload, at) == Some(LONG_TAG_WORD))
            .and_then(|at| View::u32_le_at(payload, at + 2))
            .filter(|index| index & LONG_CLASS_TAG_BIT != 0)
            .and_then(|index| {
                self.long_tags
                    .get(lane)?
                    .get(&(index & !LONG_CLASS_TAG_BIT))
            });
        if let Some(class) = long {
            return Some(class);
        }
        let token = View::u16_le_at(payload, end.checked_sub(2)?)?;
        let index = is_class_token(token).then_some(token & !CLASS_TAG_BIT)?;
        self.known_tags.get(lane)?.get(&index).map(String::as_str)
    }

    /// Keep the sweeps the walk of the lane `lane` read.
    pub(crate) fn insert_sweeps(
        &mut self,
        lane: &str,
        sweeps: Vec<crate::carchive::reader::WalkedSweep>,
    ) {
        self.sweeps.insert(lane.to_owned(), sweeps);
    }

    /// The one sweep named `name` that the walk of the lane `lane` read.
    pub(crate) fn sweep(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedSweep> {
        let mut sweeps = self
            .sweeps
            .get(lane)?
            .iter()
            .filter(|sweep| sweep.name == name);
        sweeps.next().filter(|_| sweeps.next().is_none())
    }

    /// Keep the modeled threads the walk of the lane `lane` read.
    pub(crate) fn insert_threads(
        &mut self,
        lane: &str,
        threads: Vec<crate::carchive::reader::WalkedThread>,
    ) {
        self.threads.insert(lane.to_owned(), threads);
    }

    /// The one modeled thread named `name` that the walk of the lane `lane` read.
    pub(crate) fn thread(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedThread> {
        let threads = self.threads.get(lane)?;
        let mut threads = threads.iter().filter(|thread| thread.name == name);
        threads.next().filter(|_| threads.next().is_none())
    }

    /// Keep where the walk of the lane `lane` read components in an assembly
    /// context.
    pub(crate) fn insert_contexts(&mut self, lane: &str, contexts: Vec<usize>) {
        self.contexts.insert(lane.to_owned(), contexts);
    }

    /// The `FACE_ID_2001` list of the one face that the face references of the
    /// lane `lane` in `span` name: a face of this part, so a span that holds a
    /// component in an assembly context gives none.
    pub(crate) fn sole_face(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<Vec<u32>> {
        let contexts = self.contexts.get(lane).map_or(&[][..], Vec::as_slice);
        if contexts.iter().any(|at| span.contains(at)) {
            return None;
        }
        let mut lists = self
            .face_refs(lane)
            .iter()
            .filter(|face| span.contains(&face.start))
            .map(|face| face.hops.first()?.list());
        let first = lists.next()??;
        lists
            .all(|list| list.as_ref() == Some(&first))
            .then_some(first)
    }

    /// Keep the hole wizard body scopes the walk of the lane `lane` read.
    pub(crate) fn insert_hole_scopes(&mut self, lane: &str, scopes: Vec<(u32, Vec<u32>)>) {
        self.hole_scopes.insert(lane.to_owned(), scopes);
    }

    /// The body identifiers the hole wizard `object` cuts in the lane `lane`,
    /// where the walk read one scope for it.
    pub(crate) fn hole_scope(&self, lane: &str, object: u32) -> Option<&[u32]> {
        let mut matches = self
            .hole_scopes
            .get(lane)?
            .iter()
            .filter(|(oid, _)| *oid == object);
        let (_, ids) = matches.next()?;
        matches.next().is_none().then_some(ids.as_slice())
    }

    /// The `sgSketch` plane pointers the walk of the lane `lane` read.
    pub(crate) fn planes(&self, lane: &str) -> &[crate::carchive::reader::SketchPlanePointer] {
        self.planes.get(lane).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn face_refs(&self, lane: &str) -> &[crate::carchive::reader::WalkedFaceReference] {
        self.face_refs.get(lane).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn plane_face_refs(&self, lane: &str, plane_start: usize) -> Option<&[usize]> {
        self.plane_face_refs
            .get(lane)
            .and_then(|by_plane| by_plane.get(&plane_start))
            .map(Vec::as_slice)
    }

    pub(crate) fn known_tags(&self, lane: &str) -> Option<&HashMap<u16, String>> {
        self.known_tags.get(lane)
    }

    /// Keep where the walk of the lane `lane` stopped, if it stopped.
    pub(crate) fn insert_walk_stop(&mut self, lane: &str, stop: Option<crate::carchive::WalkStop>) {
        if let Some(stop) = stop {
            self.stops.insert(lane.to_owned(), stop);
        }
    }

    /// Where the walk of the lane `lane` stopped.
    pub(crate) fn walk_stop(&self, lane: &str) -> Option<crate::carchive::WalkStop> {
        self.stops.get(lane).copied()
    }

    /// The class tags that the walk of each lane gives the class `class`, by
    /// lane id: bit 15 set over the class's map index.
    pub(crate) fn class_tags(&self, class: &str) -> HashMap<String, Vec<u16>> {
        self.known_tags
            .iter()
            .map(|(lane, known)| {
                let tags = known
                    .iter()
                    .filter(|(&index, name)| name.as_str() == class && index & CLASS_TAG_BIT == 0)
                    .map(|(&index, _)| index | CLASS_TAG_BIT)
                    .collect();
                (lane.clone(), tags)
            })
            .collect()
    }

    fn of(&self, lane: &str) -> Option<&[crate::carchive::SketchProfile]> {
        self.bodies.get(lane).map(Vec::as_slice)
    }
}

/// A profile-family object of a whole walk, and the lane sketch of the
/// profile body it holds when that body is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holder {
    start: u64,
    end: u64,
    sketch: Option<usize>,
}

/// The holders of `profiles`, with the lane sketches of `offsets` their
/// bodies are.
fn holders(offsets: &[(u64, usize)], profiles: &[crate::carchive::SketchProfile]) -> Vec<Holder> {
    let sketches = offsets.iter().copied().collect::<HashMap<_, _>>();
    profiles
        .iter()
        .filter_map(|profile| {
            let stream = u64::try_from(profile.stream).ok()?;
            Some(Holder {
                start: u64::try_from(profile.owner_start).ok()?,
                end: u64::try_from(profile.owner_end).ok()?,
                sketch: sketches.get(&stream).copied(),
            })
        })
        .collect()
}

/// The position in `offsets` bound to the name at `start`: the profile body of
/// the innermost holder that holds the name. A holder that holds two bodies,
/// or whose body is no lane sketch, binds none. Without a whole walk, or when
/// no holder holds the name, the only position strictly inside the span.
fn profile_position(
    offsets: &[(u64, usize)],
    holders: Option<&[Holder]>,
    start: u64,
    end: Option<u64>,
) -> Option<usize> {
    if let Some(holders) = holders {
        let holding = |holder: &&Holder| holder.start <= start && start < holder.end;
        if let Some(innermost) = holders
            .iter()
            .filter(holding)
            .max_by_key(|holder| holder.start)
        {
            let bodies = holders
                .iter()
                .filter(|holder| (holder.start, holder.end) == (innermost.start, innermost.end))
                .count();
            if bodies > 1 {
                return None;
            }
            return innermost.sketch;
        }
    }
    only_enclosed(offsets, start, end)
}

/// The only position of `offsets`, sorted by offset, strictly inside the span.
fn only_enclosed(offsets: &[(u64, usize)], start: u64, end: Option<u64>) -> Option<usize> {
    let first = offsets.partition_point(|&(offset, _)| offset <= start);
    let last = end.map_or(offsets.len(), |end| {
        offsets.partition_point(|&(offset, _)| offset < end)
    });
    match offsets.get(first..last)? {
        [(_, position)] => Some(*position),
        _ => None,
    }
}

/// Offsets sorted for span queries.
struct SortedOffsets(Vec<u64>);

/// The lane a check of unread curve records reads.
struct UnreadRecords<'a> {
    payload: &'a [u8],
    lists: &'a SketchRecordLists,
    /// The offsets of the lane's sketch markers.
    markers: &'a SortedOffsets,
    /// The classes of the lane's archive by index.
    classes: Option<&'a HashMap<u16, String>>,
}

/// The loss naming the curve records at `offsets` of the sketch that `owner`
/// names, which no marker stands on and which give no sketch curve; none
/// when none remains past external, text and helper records and splines,
/// which their own loss names. A record whose curve reads on point records
/// that markers of other feature objects stand on is told apart from one
/// whose point records no marker stands on.
fn unread_curve_records_loss(
    lane: &UnreadRecords<'_>,
    offsets: impl IntoIterator<Item = usize>,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    owner: &str,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let records = offsets
        .into_iter()
        .filter(|&offset| {
            !external_record(lane.payload, offset)
                && helper_record(lane.payload, lane.lists, offset, lane.classes).is_none()
        })
        .filter_map(|offset| {
            let reason = match listed_entity(
                lane.payload,
                lane.lists,
                offset,
                &|_| true,
                project,
                lane.classes,
            ) {
                Some(Err(ChordConflict::SplineUnread(_))) => return None,
                Some(Ok(listed)) => {
                    let marked = listed
                        .endpoints
                        .into_iter()
                        .flatten()
                        .chain(listed.center)
                        .all(|point| lane.markers.contains(u64_from_index(point)));
                    if marked {
                        "point-record-of-another-feature-object"
                    } else {
                        "point-record-without-marker"
                    }
                }
                _ => super::sketch_lists::unresolved_handle_reason(
                    lane.payload,
                    lane.lists,
                    offset,
                    lane.classes,
                ),
            };
            Some(format!("{offset} ({reason})"))
        })
        .collect::<Vec<_>>();
    (!records.is_empty()).then(|| {
        crate::loss::SldprtLossCode::SketchCurveRecordUnread.note(format!(
            "{owner}: curve records that no marker stands on give no sketch curve, at {}",
            records.join(", "),
        ))
    })
}

impl SortedOffsets {
    fn new(offsets: impl IntoIterator<Item = u64>) -> Self {
        let mut offsets = offsets.into_iter().collect::<Vec<_>>();
        offsets.sort_unstable();
        Self(offsets)
    }

    /// The offsets in `start..end`.
    fn within(&self, start: u64, end: u64) -> &[u64] {
        let first = self.0.partition_point(|&offset| offset < start);
        let last = self.0.partition_point(|&offset| offset < end);
        self.0.get(first..last).unwrap_or_default()
    }

    /// Whether `offset` is one of the offsets.
    fn contains(&self, offset: u64) -> bool {
        self.0.binary_search(&offset).is_ok()
    }

    /// Whether an offset lies strictly between `start` and `end`.
    fn any_strictly_between(&self, start: u64, end: u64) -> bool {
        let first = self.0.partition_point(|&offset| offset <= start);
        self.0.get(first).is_some_and(|&offset| offset < end)
    }
}

/// The driving dimension values, in IR units, of each feature's non-angular,
/// non-diameter relations in `lane`, in relation order. A relation's
/// parameter scalar is the first scalar with its id.
fn compact_linear_dimensions(
    lane: &FeatureInputLane,
    native_to_ir: f64,
) -> HashMap<&str, Vec<f64>> {
    let mut scalars = HashMap::new();
    for scalar in &lane.scalars {
        scalars.entry(scalar.id.as_str()).or_insert(scalar);
    }
    let mut dimensions = HashMap::<&str, Vec<f64>>::new();
    for relation in &lane.relation_instances {
        if matches!(
            relation.family,
            FeatureInputRelationFamily::Angle | FeatureInputRelationFamily::CircleDiameter
        ) {
            continue;
        }
        let Some(scalar) = relation
            .parameter_scalar_ref()
            .and_then(|scalar| scalars.get(scalar))
        else {
            continue;
        };
        let Some(value) = scalar.value else { continue };
        dimensions
            .entry(relation.feature_ref.as_str())
            .or_default()
            .push(value.get() * native_to_ir);
    }
    dimensions
}

/// Lane markers grouped by owning feature, in lane order.
pub(crate) fn markers_by_owner(
    markers: &[SketchInputEntity],
) -> HashMap<&str, Vec<&SketchInputEntity>> {
    let mut owned = HashMap::<_, Vec<_>>::new();
    for marker in markers {
        if let Some(owner) = marker.feature_ref.as_deref() {
            owned.entry(owner).or_default().push(marker);
        }
    }
    owned
}

fn enclosed_general_curve_profile(
    native: &str,
    lane: &FeatureInputLane,
    start: u64,
    end: Option<u64>,
) -> bool {
    let Some((owner, offset)) = native
        .strip_prefix("sldprt:feature-input:general-curve-ref:")
        .and_then(|reference| reference.rsplit_once(':'))
    else {
        return false;
    };
    let lane_key = lane
        .id
        .rsplit_once('#')
        .map_or(lane.id.as_str(), |(_, key)| key);
    owner == lane_key
        && offset.parse::<u64>().is_ok_and(|offset| {
            offset > start
                && offset < end.unwrap_or_else(|| u64_from_index(lane.native_payload.len()))
        })
}
/// Reconcile profile streams with uniquely enclosing sketch feature records.
pub(crate) fn bind_sketch_profiles(
    nodes: &mut [Node],
    arenas: SketchArenas<'_>,
    parameters: &[crate::design_read::parameters::Parameter],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
) {
    let SketchArenas {
        sketches,
        sketch_entities,
        sketch_constraints,
        annotations,
    } = arenas;

    let declared_carriers = declared_entity_handle_circular_carriers(nodes, parameters, lanes);
    let mut superseded = HashSet::new();
    let metadata_ids = history_metadata_ids(histories);
    let native_features = crate::records::HistoryFeatures::new(histories);
    let node_positions = NodePositions::new(nodes);
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let mut lane_sketches = Vec::new();
        for (position, sketch) in sketches.iter().enumerate() {
            if sketch.native_ref.as_deref() != Some(lane.id.as_str()) {
                continue;
            }
            if let Some(offset) = annotations
                .provenance
                .get(sketch.id.as_str())
                .and_then(|source| source.offset)
            {
                lane_sketches.push((offset, position));
            }
        }
        lane_sketches.sort_unstable();
        let lane_holders = exact
            .of(lane.id.as_str())
            .map(|profiles| holders(&lane_sketches, profiles));
        let mut starts = Vec::<(u64, usize, &crate::records::Feature)>::new();
        for feature in native_features.iter() {
            if metadata_ids.contains(feature.id.as_str()) {
                continue;
            }
            let Some(name) = names.of(feature) else {
                continue;
            };
            let ordinal = starts.len();
            starts.push((name.offset, ordinal, feature));
        }
        starts.sort_unstable_by_key(|left| (left.0, left.1));
        for (index, &(start, _, native_feature)) in starts.iter().enumerate() {
            let Some(node) = node_positions
                .first(native_feature.id.as_str())
                .and_then(|position| nodes.get_mut(position))
            else {
                continue;
            };
            let end = starts.get(index + 1).map(|next| next.0);
            let Some(sketch) =
                profile_position(&lane_sketches, lane_holders.as_deref(), start, end)
                    .and_then(|position| sketches.get_mut(position))
            else {
                continue;
            };
            if declared_carriers
                .get(native_feature.id.as_str())
                .is_some_and(|carriers| {
                    !nested_profile_contains_declared_circular_carriers(
                        sketch,
                        sketch_entities,
                        carriers,
                    )
                })
            {
                superseded.insert(sketch.id.as_str().to_owned());
                continue;
            }
            match &mut node.role {
                Role::Sketch(bound) => {
                    sketch.name = Some(native_feature.name.clone());
                    *bound = Some(sketch.id.clone());
                }
                Role::Sweep { profile, .. }
                    if lanes.iter().all(|candidate| candidate.id == lane.id)
                        && match &*profile {
                            Profile::Unread => true,
                            Profile::Record(native) => {
                                enclosed_general_curve_profile(native, lane, start, end)
                            }
                            Profile::Sketch(_) => false,
                        } =>
                {
                    *profile = Profile::Sketch(sketch.id.clone());
                }
                Role::Extrude(profile) if *profile == Profile::Unread => {
                    *profile = Profile::Sketch(sketch.id.clone());
                }
                _ => {}
            }
        }
    }
    let mut removed = HashSet::new();
    for id in superseded
        .iter()
        .map(String::as_str)
        .chain(
            sketch_entities
                .iter()
                .filter(|entity| superseded.contains(entity.sketch.as_str()))
                .map(|entity| entity.id().as_str()),
        )
        .chain(
            sketch_constraints
                .iter()
                .filter(|constraint| superseded.contains(constraint.sketch.as_str()))
                .map(|constraint| constraint.id.as_str()),
        )
    {
        removed.insert(id.to_owned());
    }
    sketches.retain(|sketch| !superseded.contains(sketch.id.as_str()));
    sketch_entities.retain(|entity| !superseded.contains(entity.sketch.as_str()));
    sketch_constraints.retain(|constraint| !superseded.contains(constraint.sketch.as_str()));
    let mut keep = |id: &str| !removed.contains(id);
    annotations.retain_provenance(&mut keep);
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    builder.retain_exactness(keep);
    *annotations = builder.build();
    bind_circular_profile_by_dimension(nodes, sketches, sketch_entities, parameters, |sketch| {
        annotations.provenance.contains_key(sketch.id.as_str())
    });
}

#[derive(Debug)]
pub(super) struct CircleCarrier(pub [f64; 2], pub f64);

fn declared_entity_handle_circular_carriers(
    nodes: &[Node],
    parameters: &[crate::design_read::parameters::Parameter],
    lanes: &[FeatureInputLane],
) -> HashMap<String, Vec<CircleCarrier>> {
    let ownership = owned_relation_parameters(nodes, parameters, lanes);
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        parameters_by_id.insert(&parameter.id, parameter);
    }
    let mut carriers = HashMap::<String, Vec<CircleCarrier>>::new();
    for lane in lanes {
        for relation in lane
            .relation_instances
            .iter()
            .filter(|relation| relation.family == FeatureInputRelationFamily::CircleDiameter)
        {
            let [operand] = relation.operands.as_slice() else {
                continue;
            };
            let Some(parameter) = ownership
                .get(&relation.id)
                .and_then(Option::as_ref)
                .and_then(|id| parameters_by_id.get(id))
            else {
                continue;
            };
            let Some(crate::design_read::parameters::ParameterValue::Length(value)) =
                &parameter.value
            else {
                continue;
            };
            let radius = match parameter.display {
                Some(crate::design_read::parameters::DimensionDisplay::Radius) => value.get(),
                Some(crate::design_read::parameters::DimensionDisplay::Diameter) => {
                    value.get() * 0.5
                }
                None => continue,
            };
            let Some((center, encoded_radius)) = declared_entity_handle_circular_marker(
                lanes,
                relation.feature_ref.as_str(),
                operand,
                radius,
            ) else {
                continue;
            };
            let Some(coordinates) = center.coordinates_m else {
                continue;
            };
            carriers
                .entry(relation.feature_ref.clone())
                .or_default()
                .push(CircleCarrier(coordinates.get(), encoded_radius));
        }
    }
    carriers
}

pub(super) fn nested_profile_contains_declared_circular_carriers(
    sketch: &Sketch,
    entities: &[SketchEntity],
    declared: &[CircleCarrier],
) -> bool {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;

    let Some(transform) = sketch_frame_marker_transform(sketch, QUANTUM) else {
        return true;
    };
    declared.iter().all(|CircleCarrier([u, v], radius)| {
        let native = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
        let Some((center_u, center_v)) = transform.apply(native) else {
            return true;
        };
        let center = (center_u, center_v);
        entities.iter().any(|entity| {
            entity.sketch == sketch.id
                && match entity.geometry.definition() {
                    SketchGeometryDefinition::Circle {
                        center: existing,
                        radius: existing_radius,
                    }
                    | SketchGeometryDefinition::Arc {
                        center: existing,
                        radius: existing_radius,
                        ..
                    } => {
                        quantize(existing.get(), QUANTUM) == center
                            && same_dimension_length(existing_radius.get(), *radius)
                    }
                    _ => false,
                }
        })
    })
}

#[cfg(test)]
pub(crate) fn project_compact_sketch_profiles(
    ctx: &DecodeContext<'_>,
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneBindings, CodecError> {
    project_compact_sketch_profiles_with_cache(
        ctx,
        nodes,
        sketches,
        CompactSketchEntities {
            projected: sketch_entities,
            texts: &mut Vec::new(),
        },
        histories,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext::default(),
        },
        losses,
    )
}

/// The entities and texts [`project_compact_sketch_profiles_with_cache`]
/// states for the sketches it keeps.
pub(crate) struct CompactSketchEntities<'a> {
    pub(crate) projected: &'a mut Vec<SketchEntity>,
    /// The texts of the kept sketches, shared with the marker pass, which
    /// places each text once.
    pub(crate) texts: &'a mut Vec<crate::design_read::sketches::SketchText>,
}

pub(crate) fn project_compact_sketch_profiles_with_cache(
    ctx: &DecodeContext<'_>,
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    entities: CompactSketchEntities<'_>,
    histories: &[crate::records::FeatureHistory],
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneBindings, CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;
    let CompactSketchEntities {
        projected: sketch_entities,
        texts,
    } = entities;
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;
    let shared_plane_frames = input_lanes.context.plane_frames;
    let mut plane_bindings = PlaneBindings::default();
    let metadata_ids = history_metadata_ids(histories);

    let native_features = crate::records::HistoryFeatures::new(histories);
    let node_positions = NodePositions::new(nodes);
    for lane in lanes {
        let cached = cache.and_then(|cache| cache.get(lane));
        let owned_plane_frames;
        let plane_frames = if let Some(frames) =
            shared_plane_frames.and_then(|map| map.get(&std::ptr::from_ref(lane).addr()))
        {
            frames
        } else {
            owned_plane_frames = lane_sketch_plane_frames(nodes, histories, lane);
            &owned_plane_frames
        };
        let owned_plane_index;
        let plane_index = if let Some(cached) = cached {
            cached.plane_index()
        } else {
            owned_plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
            &owned_plane_index
        };
        let owned_names;
        let names = if let Some(cached) = cached {
            cached.names()
        } else {
            owned_names = FeatureObjectNames::new(&lane.names);
            &owned_names
        };
        let owned_markers_by_feature;
        let markers_by_feature = if let Some(cached) = cached {
            cached.markers_by_feature()
        } else {
            owned_markers_by_feature = markers_by_owner(&lane.sketch_entities);
            &owned_markers_by_feature
        };
        let dimensions_by_feature = compact_linear_dimensions(lane, NATIVE_TO_IR);
        let class_offsets = |name: &str| {
            SortedOffsets::new(
                lane.classes
                    .iter()
                    .filter(|class| class.name == name)
                    .map(|class| class.offset),
            )
        };
        let line_class_offsets = class_offsets("sgLineHandle");
        let arc_class_offsets = class_offsets("sgArcHandle");
        let walked_texts = walked_texts(input_lanes.context, lane);
        let mut objects = native_features
            .iter()
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
            .filter(|feature| feature.input_class.as_deref() != Some("moSketchBitmap_c"))
            .filter_map(|feature| {
                let start = names.of(feature).map(|name| name.offset).or_else(|| {
                    markers_by_feature
                        .get(feature.id.as_str())?
                        .iter()
                        .map(|marker| marker.offset())
                        .min()
                })?;
                Some((start, feature))
            })
            .enumerate()
            .map(|(ordinal, (offset, feature))| (offset, ordinal, feature))
            .collect::<Vec<_>>();
        objects.sort_unstable_by(
            |(left_offset, left_ordinal, _), (right_offset, right_ordinal, _)| {
                (left_offset, left_ordinal).cmp(&(right_offset, right_ordinal))
            },
        );
        for (object_index, &(start, _, native_feature)) in objects.iter().enumerate() {
            let Some(feature_index) = node_positions
                .of(native_feature.id.as_str())
                .iter()
                .copied()
                .find(|&position| nodes[position].is_unbound_sketch())
            else {
                continue;
            };
            let end = objects.get(object_index + 1).map_or(
                u64_from_index(lane.native_payload.len()),
                |(offset, _, _)| *offset,
            );
            let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
                continue;
            };
            let Some(interval) = lane.native_payload.get(start..end) else {
                continue;
            };
            let region_addresses = compact_line_region_addresses(ctx, interval)?;
            let chain_addresses = compact_line_chain_addresses(ctx, interval)?;
            let addresses = region_addresses.as_ref().or(chain_addresses.as_ref());
            let owned_markers = markers_by_feature
                .get(native_feature.id.as_str())
                .cloned()
                .unwrap_or_default();
            let dimensions = dimensions_by_feature
                .get(native_feature.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            let dimensioned_rectangle = if addresses.is_none() {
                unique_dimensioned_rectangle_markers(&owned_markers, dimensions)
            } else {
                None
            };
            let markers = if let Some(rectangle) = dimensioned_rectangle {
                rectangle.to_vec()
            } else if region_addresses.is_some() {
                let span = (u64_from_index(start), u64_from_index(end));
                let [line_class_offset] = line_class_offsets.within(span.0, span.1) else {
                    continue;
                };
                if !arc_class_offsets.within(span.0, span.1).is_empty() {
                    continue;
                }
                let Some(first_marker) = owned_markers
                    .iter()
                    .copied()
                    .filter(|marker| marker.offset() <= *line_class_offset)
                    .max_by_key(|marker| marker.offset())
                else {
                    continue;
                };
                owned_markers
                    .iter()
                    .copied()
                    .skip_while(|marker| marker.offset() < first_marker.offset())
                    .take_while(|marker| marker.coordinates_m.is_some())
                    .collect::<Vec<_>>()
            } else {
                let runs = owned_markers
                    .split(|marker| {
                        marker.coordinates_m.is_none()
                            || !matches!(
                                marker.kind(),
                                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                            )
                    })
                    .filter(|run| addresses.is_some_and(|addresses| run.len() == addresses.len()))
                    .collect::<Vec<_>>();
                let [run] = runs.as_slice() else {
                    continue;
                };
                run.to_vec()
            };
            if addresses.is_some_and(|addresses| markers.len() != addresses.len())
                || markers.len() < 3
            {
                continue;
            }
            let context_start = object_index
                .checked_sub(1)
                .and_then(|index| objects.get(index))
                .and_then(|(offset, _, _)| usize::try_from(*offset).ok())
                .unwrap_or(0);
            let Some(SupportFrame {
                frame: (origin, normal, u_axis),
                binding,
            }) = super::holes::feature_input_support_frame_with_cache(
                cached,
                &lane.native_payload,
                plane_frames,
                plane_index,
                input_lanes.context.walk(lane),
                [context_start, start, end],
            )
            else {
                continue;
            };
            let lane_key = lane
                .id
                .rsplit_once('#')
                .map_or(lane.id.as_str(), |(_, key)| key);
            let Some(sketch_id) = compact_sketch_id(lane_key, native_feature.ordinal) else {
                continue;
            };
            // A configuration pass after the main pass meets the sketch that
            // pass read, from the feature's marker records where they replaced
            // this reading, and binds it instead of reading the records again.
            if let Some(read) = [
                marker_sketch_id(lane_key, native_feature.ordinal),
                Some(sketch_id.clone()),
            ]
            .into_iter()
            .flatten()
            .find(|id| sketches.iter().any(|sketch| sketch.id == *id))
            {
                nodes[feature_index].role = Role::Sketch(Some(read));
                continue;
            }
            let sketch = Sketch {
                id: sketch_id.clone(),
                name: Some(native_feature.name.clone()),
                configuration: lane.configuration.clone(),
                placement: match crate::design_read::sketches::SketchPlacement::try_resolved(
                    origin, normal, u_axis,
                ) {
                    Ok(placement) => placement.with_inward_normal(
                        plane_index
                            .inward_normal([context_start, start, end], (origin, normal, u_axis)),
                    ),
                    Err(_) => continue,
                },
                profiles: crate::design_read::sketches::SketchProfiles::default(),
                native_ref: Some(lane.id.clone()),
            };
            let transform = MarkerTransform::identity();
            let span = start..end;
            let project_point = |[u, v]: [f64; 2]| {
                let native = quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                let point = transform.apply(native)?;
                Some(Point2::new(
                    f64_from_i64(point.0)? * QUANTUM,
                    f64_from_i64(point.1)? * QUANTUM,
                ))
            };
            let mut place_texts = || {
                place_walked_texts(
                    walked_texts,
                    lane,
                    span.clone(),
                    &sketch_id,
                    &project_point,
                    texts,
                );
            };
            if dimensioned_rectangle.is_some() {
                let entity_start = sketch_entities.len();
                let points = markers
                    .iter()
                    .filter_map(|marker| project_point(marker.coordinates_m?.get()))
                    .collect::<Vec<_>>();
                let Some(corners) = ordered_rectangle_corners(&points) else {
                    continue;
                };
                let Some(corner_markers) = corners
                    .iter()
                    .map(|corner| {
                        points
                            .iter()
                            .position(|point| point == corner)
                            .and_then(|index| markers.get(index).copied())
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                let mut profile = Vec::new();
                for (index, start) in corners.iter().enumerate() {
                    let end = corners[(index + 1) % corners.len()];
                    let start_marker = corner_markers[index];
                    let end_marker = corner_markers[(index + 1) % corner_markers.len()];
                    let Ok(entity_id) = SketchEntityId::mint(format!(
                        "sldprt:model:sketch-entity#compact:{lane_key}:{}:{index}",
                        native_feature.ordinal
                    )) else {
                        continue;
                    };
                    let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: *start,
                        end,
                    }) else {
                        continue;
                    };
                    profile.push(SketchEntityUse {
                        entity: entity_id.clone(),
                        reversed: false,
                    });
                    let entity = profile_entity(
                        entity_id,
                        &sketch_id,
                        geometry,
                        Some(start_marker.id()),
                        Some([start_marker.id(), end_marker.id()]),
                    );
                    sketch_entities.push(entity);
                }
                let mut sketch = sketch;
                if profile.is_empty() {
                    let error = "sketch profile chain must be nonempty";
                    sketch_entities.truncate(entity_start);
                    losses.push(
                        crate::loss::SldprtLossCode::SketchProfileRejected.note(format!(
                            "Sketch {sketch_id} profile was not transferred: {error}"
                        )),
                    );
                    continue;
                }
                let profiles = vec![profile];
                sketch.profiles = profiles.try_into().map_err(CodecError::malformed)?;
                place_texts();
                sketches.push(sketch);
                plane_bindings.record(&sketch_id, binding);
                nodes[feature_index].role = Role::Sketch(Some(sketch_id));
                continue;
            }
            if let (Some(curves), Some(vertices)) =
                (region_addresses.as_deref(), chain_addresses.as_deref())
            {
                let project =
                    |marker: &SketchInputEntity| project_point(marker.coordinates_m?.get());
                let mut lines = Vec::new();
                for (index, (curve, vertex)) in curves.iter().zip(vertices).enumerate() {
                    let Some((curve, vertex, start, end)) = (|| {
                        let curve = markers.get(usize::from(*curve).checked_sub(1)?)?;
                        let vertex = markers.get(usize::from(*vertex).checked_sub(1)?)?;
                        let start = project(curve)?;
                        let end = project(vertex)?;
                        (start != end).then_some((*curve, *vertex, start, end))
                    })() else {
                        continue;
                    };
                    let Ok(entity_id) = SketchEntityId::mint(format!(
                        "sldprt:model:sketch-entity#compact:{lane_key}:{}:{index}",
                        native_feature.ordinal,
                    )) else {
                        continue;
                    };
                    lines.push((entity_id, curve, vertex, start, end));
                }
                let mut crossing = false;
                let profile = if let Some(profile) =
                    complete_ordered_compact_line_profile(ctx, &lines, markers.len())?
                {
                    let segments = lines
                        .iter()
                        .map(|line| (line.3, line.4))
                        .collect::<Vec<_>>();
                    let shape = compact_loop(&segments);
                    let projected_start = sketch_entities.len();
                    for (entity_id, marker, vertex, start, end) in lines {
                        let Ok(geometry) =
                            SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end })
                        else {
                            continue;
                        };
                        sketch_entities.push(profile_entity(
                            entity_id,
                            &sketch_id,
                            geometry,
                            Some(marker.id()),
                            Some([marker.id(), vertex.id()]),
                        ));
                    }
                    if shape != CompactLoop::Rejected
                        && sketch_entities.len() - projected_start == segments.len()
                    {
                        crossing = shape == CompactLoop::Crossing;
                        profile
                    } else {
                        Vec::new()
                    }
                } else {
                    let Some(points) = markers
                        .iter()
                        .map(|marker| project(marker))
                        .collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    let Some(corners) = ordered_rectangle_corners(&points) else {
                        continue;
                    };
                    let Some(corner_markers) = corners
                        .iter()
                        .map(|corner| {
                            points
                                .iter()
                                .position(|point| point == corner)
                                .and_then(|index| markers.get(index).copied())
                        })
                        .collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    let entity_start = sketch_entities.len();
                    let segments = corners
                        .iter()
                        .enumerate()
                        .map(|(index, start)| (*start, corners[(index + 1) % corners.len()]))
                        .collect::<Vec<_>>();
                    let shape = compact_loop(&segments);
                    let mut profile = Vec::new();
                    for (index, start) in corners.iter().enumerate() {
                        let end = corners[(index + 1) % corners.len()];
                        let start_marker = corner_markers[index];
                        let end_marker = corner_markers[(index + 1) % corner_markers.len()];
                        let Ok(entity_id) = SketchEntityId::mint(format!(
                            "sldprt:model:sketch-entity#compact:{lane_key}:{}:{index}",
                            native_feature.ordinal
                        )) else {
                            continue;
                        };
                        let Ok(geometry) =
                            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                                start: *start,
                                end,
                            })
                        else {
                            continue;
                        };
                        profile.push(SketchEntityUse {
                            entity: entity_id.clone(),
                            reversed: false,
                        });
                        let entity = profile_entity(
                            entity_id,
                            &sketch_id,
                            geometry,
                            Some(start_marker.id()),
                            Some([start_marker.id(), end_marker.id()]),
                        );
                        sketch_entities.push(entity);
                    }
                    if profile.is_empty() {
                        sketch_entities.truncate(entity_start);
                        losses.push(crate::loss::SldprtLossCode::SketchProfileRejected.note(
                            format!("Sketch {sketch_id} profile is not a simple closed line loop"),
                        ));
                        continue;
                    }
                    if profile.len() != corners.len() || shape == CompactLoop::Rejected {
                        profile.clear();
                    } else {
                        crossing = shape == CompactLoop::Crossing;
                    }
                    profile
                };
                let mut sketch = sketch;
                if profile.is_empty() {
                    losses.push(
                        crate::loss::SldprtLossCode::SketchProfileRejected.note(format!(
                            "Sketch {sketch_id} profile is not a simple closed line loop"
                        )),
                    );
                } else {
                    if crossing {
                        losses.push(crate::loss::SldprtLossCode::SketchProfileCrossingKept.note(
                            format!("Sketch {sketch_id} profile crosses itself and is kept"),
                        ));
                    }
                    sketch.profiles = vec![profile].try_into().map_err(CodecError::malformed)?;
                }
                place_texts();
                sketches.push(sketch);
                plane_bindings.record(&sketch_id, binding);
                nodes[feature_index].role = Role::Sketch(Some(sketch_id));
                continue;
            }
            let Some(addresses) = addresses else {
                continue;
            };
            let points = addresses
                .iter()
                .filter_map(|address| {
                    let marker = markers.get(usize::from(*address).checked_sub(1)?)?;
                    Some((*marker, project_point(marker.coordinates_m?.get())?))
                })
                .collect::<Vec<_>>();
            if points.len() != addresses.len()
                || points
                    .iter()
                    .enumerate()
                    .any(|(index, (_, point))| *point == points[(index + 1) % points.len()].1)
            {
                continue;
            }
            let segments = points
                .iter()
                .enumerate()
                .map(|(index, (_, start))| (*start, points[(index + 1) % points.len()].1))
                .collect::<Vec<_>>();
            let shape = compact_loop(&segments);
            let mut profile = Vec::new();
            for (index, (marker, start)) in points.iter().enumerate() {
                let end = points[(index + 1) % points.len()].1;
                let Ok(entity_id) = SketchEntityId::mint(format!(
                    "sldprt:model:sketch-entity#compact:{lane_key}:{}:{index}",
                    native_feature.ordinal
                )) else {
                    continue;
                };
                let Ok(geometry) =
                    SketchGeometry::try_from(SketchGeometryDefinition::Line { start: *start, end })
                else {
                    continue;
                };
                profile.push(SketchEntityUse {
                    entity: entity_id.clone(),
                    reversed: false,
                });
                let entity =
                    profile_entity(entity_id, &sketch_id, geometry, Some(marker.id()), None);
                sketch_entities.push(entity);
            }
            let mut sketch = sketch;
            if profile.len() != points.len() || shape == CompactLoop::Rejected {
                losses.push(
                    crate::loss::SldprtLossCode::SketchProfileRejected.note(format!(
                        "Sketch {sketch_id} profile is not a simple closed line loop"
                    )),
                );
            } else {
                if shape == CompactLoop::Crossing {
                    losses.push(crate::loss::SldprtLossCode::SketchProfileCrossingKept.note(
                        format!("Sketch {sketch_id} profile crosses itself and is kept"),
                    ));
                }
                sketch.profiles = vec![profile].try_into().map_err(CodecError::malformed)?;
            }
            place_texts();
            sketches.push(sketch);
            plane_bindings.record(&sketch_id, binding);
            nodes[feature_index].role = Role::Sketch(Some(sketch_id));
        }
    }
    Ok(plane_bindings)
}

/// How a closed compact line loop reads from its stored segments.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactLoop {
    /// Fewer than three segments, or a segment without finite length.
    Rejected,
    Simple,
    /// A closed loop whose stored coordinates cross; the record states the
    /// segments and their order, so the profile is kept.
    Crossing,
}

fn compact_loop(segments: &[(Point2, Point2)]) -> CompactLoop {
    const CROSSING_DISTANCE_TOLERANCE: f64 = 1.0e-8;
    let side = |a: Point2, b: Point2, p: Point2| {
        let du = b.u - a.u;
        let dv = b.v - a.v;
        let length = du.hypot(dv);
        ((du * (p.v - a.v) - dv * (p.u - a.u)) / length, length)
    };
    let opposite = |a: f64, b: f64| {
        (a > CROSSING_DISTANCE_TOLERANCE && b < -CROSSING_DISTANCE_TOLERANCE)
            || (b > CROSSING_DISTANCE_TOLERANCE && a < -CROSSING_DISTANCE_TOLERANCE)
    };
    if segments.len() < 3
        || !segments.iter().all(|&(a, b)| {
            let (_, length) = side(a, b, a);
            length.is_finite() && length > CROSSING_DISTANCE_TOLERANCE
        })
    {
        return CompactLoop::Rejected;
    }
    let crossing = segments.iter().enumerate().any(|(index, &(a, b))| {
        segments[index + 1..].iter().any(|&(c, d)| {
            opposite(side(a, b, c).0, side(a, b, d).0) && opposite(side(c, d, a).0, side(c, d, b).0)
        })
    });
    if crossing {
        CompactLoop::Crossing
    } else {
        CompactLoop::Simple
    }
}

fn profile_entity(
    id: SketchEntityId,
    sketch: &SketchId,
    geometry: SketchGeometry,
    native: Option<&str>,
    endpoints: Option<[&str; 2]>,
) -> SketchEntity {
    let mut entity =
        SketchEntity::new(id, sketch.clone(), geometry).with_native_ref(native.map(str::to_owned));
    if let Some(endpoints) = endpoints {
        entity = entity.with_endpoint_refs(endpoints.map(str::to_owned).into());
    }
    entity
}

enum MarkerGeometryFailure {
    Absent,
    Codec(CodecError),
}

/// Native-kind prefix of a marker entity without admitted geometry, until
/// [`finalize_unread_marker_entities`] replaces it after the last sketch
/// geometry pass.
const MARKER_GEOMETRY_PLACEHOLDER: &str = "sldprt:marker-geometry:";
const DEGENERATE_LINE_PLACEHOLDER: &str = "sldprt:marker-geometry:degenerate-line";
/// Native kind of an arc handle whose inline center and endpoints define no
/// minor arc. The entity is held out of the sketch-geometry passes and joins
/// its sketch in [`finalize_unread_marker_entities`].
const ARC_POINTS_PLACEHOLDER: &str = "sldprt:marker-geometry:arc-points";

#[derive(Debug)]
struct HeldListedEntity {
    record: ListedEntity,
    endpoint_refs: Vec<String>,
    center_ref: Option<String>,
    charges: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl HeldListedEntity {
    fn new(
        record: ListedEntity,
        marker_at: impl Fn(usize) -> Option<String>,
        charges: Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Self {
        Self {
            endpoint_refs: record
                .endpoints
                .and_then(|[start, end]| Some(vec![marker_at(start)?, marker_at(end)?]))
                .unwrap_or_default(),
            center_ref: record.center.and_then(marker_at),
            record,
            charges,
        }
    }
}

/// Marker geometry that waits for the last sketch-geometry pass.
#[derive(Debug, Default)]
pub(crate) struct HeldMarkerGeometry {
    /// Arc handles whose inline points define no minor arc.
    handles: Vec<SketchEntity>,
    /// The entity the `sgSketch` record of a marker gives by point-record
    /// position when the marker reading leaves the marker unread, with the
    /// losses the marker charges when it takes that entity, by sketch and
    /// marker reference: a point record the record indexes is no marker of the
    /// marker's feature object, or the record's arc ends off its endpoint
    /// point records.
    listed: HashMap<(SketchId, String), HeldListedEntity>,
    /// Why the `sgSketch` curve record of a line's marker gives no entity
    /// although it states another form, by sketch and marker reference.
    chord_conflicts: HashMap<(SketchId, String), ChordConflict>,
    /// The conflict of each marker's `sgSketch` curve record with a line
    /// that a later reading gives the marker, by marker reference.
    unchecked: HashMap<String, ChordConflict>,
    /// The spline that each marker's `sgSketch` spline record gives in the
    /// coordinates of a marker sketch, with its start and end there, by
    /// marker reference: it replaces a line that a later reading gives the
    /// marker between those two points.
    splines: HashMap<String, (HeldListedEntity, [Point2; 2])>,
    unresolved_reasons: HashMap<String, &'static str>,
    /// The lines an earlier finalize pass examined.
    finalized: HashSet<SketchEntityId>,
    /// Each marker that the marker layouts skip and only its `sgSketch`
    /// record admits, whose record then gives no entity in its sketch, by
    /// sketch and marker reference, with the record's conflict where it
    /// states one.
    unread_admitted: Vec<((SketchId, String), Option<ChordConflict>)>,
    /// Each feature's marker sketch that stays unbound beside the stream
    /// circle bound to the feature.
    unbound_readings: Vec<UnboundMarkerReading>,
    /// The entities of the kept marker sketches read from a curve record of
    /// state `0`.
    outside_profile: HashSet<SketchEntityId>,
}

impl HeldMarkerGeometry {
    /// Held geometry for a projection over `sketch_entities` after an
    /// earlier finalize pass over them.
    pub(crate) fn after_finalized(sketch_entities: &[SketchEntity]) -> Self {
        Self {
            finalized: sketch_entities
                .iter()
                .filter(|entity| {
                    entity.native_ref.is_some()
                        && matches!(
                            entity.geometry.definition(),
                            SketchGeometryDefinition::Line { .. }
                        )
                })
                .map(|entity| entity.id().clone())
                .collect(),
            ..Self::default()
        }
    }
}

/// What [`finalize_unread_marker_entities`] hands to the later passes.
pub(crate) struct Finalized {
    /// The unbound marker readings, which the model pass notes once every
    /// binding is made.
    pub(crate) unbound_readings: Vec<UnboundMarkerReading>,
    /// The entities read from a curve record of state `0`: curves outside
    /// their sketch's profile.
    pub(crate) outside_profile: HashSet<SketchEntityId>,
}

/// Adds the held arc handles, gives every marker entity that no recovery
/// pass resolved its held `sgSketch` record geometry and construction mark
/// where it has them, and otherwise the marker role as its native kind with
/// one loss per entity, gives a line whose marker's spline record reads the
/// spline where the line joins the spline's endpoint point records, run in
/// the line's direction so that the profile loops built on the line still
/// close, charges
/// one loss for each other line whose curve record states another form, and
/// one for each marker that only its record admits and whose record gives no
/// entity. A spline record that gives no curve is charged once, by
/// [`super::sketch_lists::report_unread_splines`].
pub(crate) fn finalize_unread_marker_entities(
    sketch_entities: &mut Vec<SketchEntity>,
    held: HeldMarkerGeometry,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Finalized {
    use crate::loss::SldprtLossCode;
    let HeldMarkerGeometry {
        handles,
        mut listed,
        chord_conflicts,
        unchecked,
        splines,
        unresolved_reasons,
        finalized,
        unread_admitted,
        unbound_readings,
        mut outside_profile,
    } = held;
    sketch_entities.extend(handles);
    for entity in sketch_entities.iter_mut() {
        let SketchGeometryDefinition::Native { native_kind } = entity.geometry.definition() else {
            continue;
        };
        let Some(placeholder) = native_kind
            .as_str()
            .strip_prefix(MARKER_GEOMETRY_PLACEHOLDER)
        else {
            continue;
        };
        if let Some(read) = entity
            .native_ref
            .clone()
            .and_then(|marker| listed.remove(&(entity.sketch.clone(), marker)))
        {
            entity.geometry = read.record.geometry;
            entity.construction = read.record.construction.unwrap_or(false);
            if let Some(construction) = read.record.construction {
                entity.read_construction(construction);
            }
            entity.endpoint_refs = read.endpoint_refs;
            entity.center_ref = read.center_ref;
            if read.record.outside_profile {
                outside_profile.insert(entity.id().clone());
            }
            losses.extend(read.charges);
            continue;
        }
        let (role, code) = match placeholder {
            "1" => ("line-or-circle", SldprtLossCode::SketchHandleUnresolved),
            "2" | "arc-points" => ("arc", SldprtLossCode::SketchHandleUnresolved),
            _ if native_kind.as_str() == DEGENERATE_LINE_PLACEHOLDER => {
                ("line-or-circle", SldprtLossCode::SketchLineDegenerate)
            }
            _ => continue,
        };
        let marker = entity
            .native_ref
            .as_deref()
            .unwrap_or("without a native reference");
        if unresolved_reasons.get(marker).copied() == Some(CURVE_RECORD_NOT_LISTED) {
            entity.helper = Some(crate::design_read::sketches::Helper::Unlisted);
            entity.geometry =
                SketchGeometry::native(cadmpeg_core::nonblank_literal!("sldprt:{role}-handle"));
            continue;
        }
        losses.push(code.note(match code {
            SldprtLossCode::SketchLineDegenerate => format!(
                "sketch {} entity {}: the two read endpoints of {role} handle {marker} coincide; the entity keeps its marker role",
                entity.sketch,
                entity.id()
            ),
            _ => format!(
                "sketch {} entity {}: no line, circle, or arc geometry was admitted for {role} handle {marker}; record reason {}; the entity keeps its marker role",
                entity.sketch,
                entity.id(),
                unresolved_reasons.get(marker).copied().unwrap_or("sketch-record-unavailable")
            ),
        }));
        entity.geometry =
            SketchGeometry::native(cadmpeg_core::nonblank_literal!("sldprt:{role}-handle"));
    }
    for entity in sketch_entities.iter_mut() {
        let SketchGeometryDefinition::Line { start, end } = *entity.geometry.definition() else {
            continue;
        };
        if finalized.contains(entity.id()) {
            continue;
        }
        let Some(marker) = entity.native_ref.clone() else {
            continue;
        };
        if let Some((spline, ends)) = splines.get(&marker) {
            let near = |left: Point2, right: Point2| {
                (left.u - right.u).hypot(left.v - right.v) <= LINEAR_RESOLUTION_MM
            };
            let (start, end) = (start.get(), end.get());
            let along = near(start, ends[0]) && near(end, ends[1]);
            let against = near(start, ends[1]) && near(end, ends[0]);
            let geometry = match spline.record.geometry.definition() {
                SketchGeometryDefinition::Nurbs { curve } if against && !along => {
                    let mut curve = curve.clone();
                    curve.reverse_parameterization();
                    Some(SketchGeometry::nurbs(curve))
                }
                _ => along.then(|| spline.record.geometry.clone()),
            };
            if let Some(geometry) = geometry {
                entity.geometry = geometry;
                if let Some(construction) = spline.record.construction {
                    entity.construction = construction;
                    entity.read_construction(construction);
                }
                if entity.endpoint_refs.is_empty() {
                    entity.endpoint_refs.clone_from(&spline.endpoint_refs);
                    if !along {
                        entity.endpoint_refs.reverse();
                    }
                }
                entity.center_ref = None;
                if spline.record.outside_profile {
                    outside_profile.insert(entity.id().clone());
                }
                continue;
            }
        }
        let marker = marker.as_str();
        let Some(conflict) = chord_conflicts
            .get(&(entity.sketch.clone(), marker.to_owned()))
            .or_else(|| unchecked.get(marker))
        else {
            continue;
        };
        if matches!(conflict, ChordConflict::SplineUnread(_)) {
            continue;
        }
        losses.push(SldprtLossCode::SketchArcRecordConflict.note(format!(
            "sketch {} entity {}: the sgSketch curve record of marker {marker} {conflict}; the entity keeps the line its marker reading gives",
            entity.sketch,
            entity.id(),
        )));
    }
    for ((sketch, marker), conflict) in unread_admitted {
        let reason = match conflict {
            Some(conflict) => format!("its sgSketch curve record {conflict}"),
            None => {
                "its sgSketch record gives no point or curve in the sketch's coordinates".to_owned()
            }
        };
        if matches!(conflict, Some(ChordConflict::SplineUnread(_))) {
            continue;
        }
        losses.push(SldprtLossCode::SketchMarkerRecordUnread.note(format!(
            "sketch {sketch}: marker {marker}, which the marker layouts skip, gives no entity: {reason}"
        )));
    }
    Finalized {
        unbound_readings,
        outside_profile,
    }
}

/// Whether every one of a marker sketch's `entities`, held arc handles
/// among them, has planar geometry once [`finalize_unread_marker_entities`]
/// runs: geometry now, or a placeholder whose marker has `sgSketch` record
/// geometry that `listed` holds.
fn finalizes_planar<'a>(
    entities: impl IntoIterator<Item = &'a SketchEntity>,
    listed: impl Fn(&str) -> bool,
) -> bool {
    entities
        .into_iter()
        .all(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Native { native_kind } => {
                native_kind
                    .as_str()
                    .starts_with(MARKER_GEOMETRY_PLACEHOLDER)
                    && entity.native_ref.as_deref().is_some_and(&listed)
            }
            _ => true,
        })
}

impl From<CodecError> for MarkerGeometryFailure {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

fn collect_marker_arc_centers(
    markers: &[&SketchInputEntity],
    first: &str,
    second: &str,
    scale: f64,
) -> Vec<Point2> {
    let mut candidates = Vec::new();
    for marker in markers {
        if marker.id() == first || marker.id() == second {
            continue;
        }
        let Some([u, v]) = marker
            .coordinates_m
            .map(cadmpeg_ir::units::FiniteVector::get)
        else {
            continue;
        };
        candidates.push(Point2::new(u * scale, v * scale));
    }
    candidates
}

/// The classes and relation instances of one lane, indexed to recognize the
/// markers that carry a terminal relation's display.
pub(crate) struct TerminalRelationCarriers<'a> {
    lane: &'a FeatureInputLane,
    /// The first class at each offset.
    classes_by_offset: HashMap<u64, &'a str>,
    /// The `(feature, class)` of every relation instance.
    relations: HashSet<(&'a str, &'a str)>,
}

impl<'a> TerminalRelationCarriers<'a> {
    pub(crate) fn new(lane: &'a FeatureInputLane) -> Self {
        let mut classes_by_offset = HashMap::new();
        for class in &lane.classes {
            classes_by_offset
                .entry(class.offset)
                .or_insert(class.id.as_str());
        }
        let relations = lane
            .relation_instances
            .iter()
            .map(|relation| (relation.feature_ref.as_str(), relation.class_ref.as_str()))
            .collect();
        Self {
            lane,
            classes_by_offset,
            relations,
        }
    }

    fn carries(&self, marker: &SketchInputEntity) -> bool {
        if !matches!(
            marker.kind(),
            SketchInputKind::LineOrCircle | SketchInputKind::Arc
        ) || marker.coordinates_m.is_some()
        {
            return false;
        }
        let Some(feature_ref) = marker.feature_ref.as_deref() else {
            return false;
        };
        let Some(offset) = index_from_u64(marker.offset()) else {
            return false;
        };
        let Some(class_offset) = terminal_relation_class_offset(&self.lane.native_payload, offset)
        else {
            return false;
        };
        let Some(&class) = self.classes_by_offset.get(&u64_from_index(class_offset)) else {
            return false;
        };
        self.relations.contains(&(feature_ref, class))
    }
}

/// Whether the sketch marker or record at `offset` with `geometry` is
/// construction geometry.
/// `record_construction` is the selector-bit-3 reading of the `sgSketch`
/// record that gave the geometry ([`listed_entity`]), `None` when another
/// reading gave it. A record's geometry is construction when its selector
/// has bit 3 set. Another reading's geometry is construction when the marker
/// is a selected construction line, a selected compact roster axis, or a list
/// curve with selector bit 3. A full circle with profile role `1` is never
/// construction, also where selector bit 3 is set: the decoder reads such a
/// circle as profile geometry on every projection path and states no loss for
/// that reading, and open item DI-77 asks what its construction state is.
fn marker_is_construction(
    payload: &[u8],
    record_lists: &SketchRecordLists,
    offset: usize,
    geometry: &SketchGeometry,
    record_construction: Option<bool>,
) -> bool {
    let listed_kind = record_lists.listed_curve_kind(payload, offset);
    let role_one = marker_profile_curve_role(payload, offset) == Some(1);
    let role_one_circle = role_one
        && (matches!(
            geometry.definition(),
            SketchGeometryDefinition::Circle { .. }
        ) || listed_kind == Some(FramedCurve::Circle));
    match record_construction {
        Some(bit) => bit && !role_one_circle,
        None => {
            let listed = listed_kind.is_some() && construction_record(payload, offset);
            !role_one_circle
                && (marker_is_selected_construction_line(payload, offset)
                    || current_compact_roster_selected_axis(payload, offset)
                    || listed)
        }
    }
}

pub(crate) struct MarkerSketchEntities<'a> {
    pub(crate) projected: &'a mut Vec<SketchEntity>,
    pub(crate) held: &'a mut HeldMarkerGeometry,
    /// The texts of the marker sketches the pass keeps.
    pub(crate) texts: &'a mut Vec<crate::design_read::sketches::SketchText>,
}

/// The records and the solid that [`project_marker_backed_sketches`] reads.
#[derive(Clone, Copy)]
pub(crate) struct MarkerSources<'a> {
    pub(crate) histories: &'a [crate::records::FeatureHistory],
    pub(crate) lanes: &'a [FeatureInputLane],
    /// The decoded solid's edges, the witness between a feature's marker
    /// sketch and the stream circle bound to it.
    pub(crate) solid: &'a SolidEdges,
}

#[cfg(test)]
pub(crate) fn project_marker_backed_sketches(
    ctx: &DecodeContext<'_>,
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    entities: MarkerSketchEntities<'_>,
    sources: MarkerSources<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneBindings, CodecError> {
    project_marker_backed_sketches_with_cache(
        super::lane_cache::CachedLaneContext::default(),
        ctx,
        nodes,
        sketches,
        entities,
        sources,
        losses,
    )
}

/// The sketch texts the archive walk of `lane` read.
fn walked_texts<'a>(
    context: super::lane_cache::CachedLaneContext<'_, 'a>,
    lane: &FeatureInputLane,
) -> &'a [crate::carchive::reader::WalkedText] {
    context
        .exact
        .and_then(|exact| exact.texts.get(&lane.id))
        .map_or(&[], Vec::as_slice)
}

/// The identifier of the text whose tag starts at `at` in `lane`.
fn walked_text_id(lane: &FeatureInputLane, at: usize) -> Option<SketchEntityId> {
    let lane_key = lane
        .id
        .rsplit_once('#')
        .map_or(lane.id.as_str(), |(_, key)| key);
    SketchEntityId::mint(format!(
        "sldprt:model:sketch-entity#markers:{lane_key}:text:{at}"
    ))
    .ok()
}

/// Places in the sketch `sketch` each text of `lane` the archive walk read
/// (`walked`) whose tag lies in `span` and that no pass placed, its anchor
/// at its position and its outline by `project`.
fn place_walked_texts(
    walked: &[crate::carchive::reader::WalkedText],
    lane: &FeatureInputLane,
    span: std::ops::Range<usize>,
    sketch: &SketchId,
    project: &dyn Fn([f64; 2]) -> Option<Point2>,
    texts: &mut Vec<crate::design_read::sketches::SketchText>,
) {
    const NATIVE_TO_IR: f64 = 1000.0;
    for text in walked.iter().filter(|text| span.contains(&text.at)) {
        let Some(id) = walked_text_id(lane, text.at) else {
            continue;
        };
        if texts.iter().any(|placed| placed.id == id) {
            continue;
        }
        let format = text.format.as_ref().map(|format| {
            let size = match format.size {
                crate::carchive::reader::TextSize::CapHeight(metres) => {
                    cadmpeg_ir::scalar::PositiveLength::new(metres * NATIVE_TO_IR)
                        .map_or(SketchTextSize::Unread, SketchTextSize::CapHeight)
                }
                crate::carchive::reader::TextSize::Points(points) => {
                    std::num::NonZeroU32::new(points)
                        .map_or(SketchTextSize::Unread, SketchTextSize::Points)
                }
            };
            (format.font.clone(), size)
        });
        let [x, y, _] = text.position;
        let anchor = (!text.on_path).then_some([x, y]).and_then(project);
        texts.push(crate::design_read::sketches::SketchText {
            id,
            sketch: sketch.clone(),
            content: text.content.clone(),
            format,
            anchor,
            outline: super::text_outline::curves(text, walked, project),
        });
    }
}

pub(crate) fn project_marker_backed_sketches_with_cache(
    cached_context: super::lane_cache::CachedLaneContext<'_, '_>,
    ctx: &DecodeContext<'_>,
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    entities: MarkerSketchEntities<'_>,
    sources: MarkerSources<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<PlaneBindings, CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;
    let project_marker_point = |transform: &super::transforms::MarkerTransform,
                                [u, v]: [f64; 2]| {
        let point = transform.apply(quantize(
            Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR),
            QUANTUM,
        ))?;
        Some(Point2::new(
            f64_from_i64(point.0)? * QUANTUM,
            f64_from_i64(point.1)? * QUANTUM,
        ))
    };
    let cache = cached_context.cache;
    let shared_plane_frames = cached_context.plane_frames;
    let mut plane_bindings = PlaneBindings::default();
    let MarkerSketchEntities {
        projected: sketch_entities,
        held: held_geometry,
        texts,
    } = entities;
    let MarkerSources {
        histories,
        lanes,
        solid,
    } = sources;
    let metadata_ids = history_metadata_ids(histories);

    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut marker_owners = HashSet::new();
    let mut entity_owners = HashSet::new();
    let mut dropped_readings = Vec::new();
    for marker in lanes.iter().flat_map(|lane| &lane.sketch_entities) {
        let Some(owner) = marker.feature_ref.as_deref() else {
            continue;
        };
        marker_owners.insert(owner);
        if matches!(
            marker.kind(),
            SketchInputKind::Point
                | SketchInputKind::ConstrainedPoint
                | SketchInputKind::LineOrCircle
                | SketchInputKind::Arc
        ) {
            entity_owners.insert(owner);
        }
    }
    let owned_shared_frames;
    let resolved_plane_frames = if let Some(frames) = shared_plane_frames {
        frames
    } else {
        owned_shared_frames = lanes
            .iter()
            .map(|lane| {
                (
                    std::ptr::from_ref(lane).addr(),
                    lane_sketch_plane_frames(nodes, histories, lane),
                )
            })
            .collect::<HashMap<_, _>>();
        &owned_shared_frames
    };
    let super::holes::SketchFeatureFrames {
        all: feature_frames,
        main: main_lane_frames,
    } = super::holes::sketch_feature_frames_with_cache(
        super::lane_cache::CachedLaneContext {
            plane_frames: Some(resolved_plane_frames),
            ..cached_context
        },
        nodes,
        histories,
        lanes,
    );
    project_detached_legacy_config_sketches_with_cache(
        nodes,
        sketches,
        sketch_entities,
        &native_features,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext {
                plane_frames: None,
                ..cached_context
            },
        },
        &feature_frames,
        &mut plane_bindings,
    );
    let node_positions = NodePositions::new(nodes);
    let flat_sketches = crate::history::flat_sketches::sketch_ids(histories);
    for lane in lanes {
        let classes = cached_context
            .exact
            .and_then(|exact| exact.known_tags(&lane.id));
        let cached = cache.and_then(|cache| cache.get(lane));
        let lane_marker_ids = std::cell::OnceCell::new();
        let owned_plane_frames;
        let plane_frames =
            if let Some(frames) = resolved_plane_frames.get(&std::ptr::from_ref(lane).addr()) {
                frames
            } else {
                owned_plane_frames = lane_sketch_plane_frames(nodes, histories, lane);
                &owned_plane_frames
            };
        let owned_plane_index;
        let plane_index = if let Some(cached) = cached {
            cached.plane_index()
        } else {
            owned_plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
            &owned_plane_index
        };
        let owned_record_lists;
        let record_lists = if let Some(cached) = cached {
            cached.record_lists()
        } else {
            owned_record_lists = SketchRecordLists::new(&lane.native_payload);
            &owned_record_lists
        };
        let mut markers_by_id = HashMap::new();
        for marker in &lane.sketch_entities {
            markers_by_id.insert(marker.id(), marker);
        }
        let walked_texts = walked_texts(cached_context, lane);
        if let Some(cached) = cached {
            for (marker_id, conflict) in cached.unchecked_conflicts(classes) {
                held_geometry
                    .unchecked
                    .insert(marker_id.to_owned(), conflict);
            }
        } else {
            for marker in &lane.sketch_entities {
                if let Some(conflict) = index_from_u64(marker.offset()).and_then(|offset| {
                    unchecked_record_conflict(&lane.native_payload, record_lists, offset, classes)
                }) {
                    held_geometry
                        .unchecked
                        .insert(marker.id().to_owned(), conflict);
                }
            }
        }
        for marker in &lane.sketch_entities {
            if held_geometry.unchecked.get(marker.id()) != Some(&ChordConflict::Unchecked) {
                continue;
            }
            let project = |position| project_marker_point(&MarkerTransform::identity(), position);
            let Some((spline, ends)) = index_from_u64(marker.offset()).and_then(|offset| {
                let spline = listed_entity(
                    &lane.native_payload,
                    record_lists,
                    offset,
                    &|_| true,
                    &project,
                    classes,
                )?
                .ok()
                .filter(|read| {
                    matches!(
                        read.geometry.definition(),
                        SketchGeometryDefinition::Nurbs { .. }
                    )
                })?;
                let [start, end] = spline
                    .endpoints?
                    .map(|at| point_coordinates(&lane.native_payload, at).and_then(project));
                Some((spline, [start?, end?]))
            }) else {
                continue;
            };
            let marker_ids = lane_marker_ids.get_or_init(|| {
                lane.sketch_entities
                    .iter()
                    .map(|marker| (marker.offset(), marker.id()))
                    .collect::<HashMap<_, _>>()
            });
            let held = HeldListedEntity::new(
                spline,
                |offset| {
                    marker_ids
                        .get(&u64_from_index(offset))
                        .map(|id| (*id).to_owned())
                },
                Vec::new(),
            );
            held_geometry
                .splines
                .insert(marker.id().to_owned(), (held, ends));
        }
        let owned_names;
        let names = if let Some(cached) = cached {
            cached.names()
        } else {
            owned_names = FeatureObjectNames::new(&lane.names);
            &owned_names
        };
        let owned_markers_by_feature;
        let markers_by_feature = if let Some(cached) = cached {
            cached.markers_by_feature()
        } else {
            owned_markers_by_feature = markers_by_owner(&lane.sketch_entities);
            &owned_markers_by_feature
        };
        let marker_offsets =
            SortedOffsets::new(lane.sketch_entities.iter().map(SketchInputEntity::offset));
        let owned_terminal_carriers;
        let terminal_carriers = if let Some(cached) = cached {
            cached.terminal_carriers()
        } else {
            owned_terminal_carriers = TerminalRelationCarriers::new(lane);
            &owned_terminal_carriers
        };
        let mut objects = Vec::new();
        for feature in native_features
            .iter()
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()))
            .filter(|feature| feature.input_class.as_deref() != Some("moSketchBitmap_c"))
        {
            let Some((start, feature)) = (|| {
                let start = names
                    .of_flat_sketch(feature, &flat_sketches)
                    .map(|name| name.offset)
                    .or_else(|| {
                        markers_by_feature
                            .get(feature.id.as_str())?
                            .iter()
                            .map(|marker| marker.offset())
                            .min()
                    })?;
                Some((start, feature))
            })() else {
                continue;
            };
            objects.push((start, feature));
        }
        objects.sort_by_key(|left| left.0);
        for (object_index, &(start, native_feature)) in objects.iter().enumerate() {
            let Some((feature_index, bound_sketch, block_definition)) = node_positions
                .of(native_feature.id.as_str())
                .iter()
                .find_map(|&index| match &nodes[index].role {
                    Role::Sketch(sketch) => Some((index, sketch.clone(), false)),
                    Role::Block(sketch) => Some((index, sketch.clone(), true)),
                    _ => None,
                })
            else {
                continue;
            };
            let bound_role = |sketch| {
                if block_definition {
                    Role::Block(Some(sketch))
                } else {
                    Role::Sketch(Some(sketch))
                }
            };
            let end = objects
                .get(object_index + 1)
                .map_or(u64_from_index(lane.native_payload.len()), |(offset, _)| {
                    *offset
                });
            let mut object_markers = Vec::new();
            for &marker in markers_by_feature
                .get(native_feature.id.as_str())
                .into_iter()
                .flatten()
            {
                if marker.offset() < end {
                    object_markers.push(marker);
                }
            }
            let object_markers =
                super::endpoints::coordinate_rosters::CoordinateRosters::new(object_markers);
            let object_marker_ids = object_markers
                .iter()
                .map(|marker| (marker.offset(), marker.id()))
                .collect::<HashMap<_, _>>();
            let owns = |at: usize| object_marker_ids.contains_key(&u64_from_index(at));
            let reads_from_record = |marker: &SketchInputEntity| {
                index_from_u64(marker.offset())
                    .and_then(|offset| {
                        listed_entity(
                            &lane.native_payload,
                            record_lists,
                            offset,
                            &owns,
                            &|[u, v]: [f64; 2]| Some(Point2::new(u, v)),
                            classes,
                        )
                    })
                    .is_some_and(|read| read.is_ok())
            };
            let mut admitted_by_record = HashSet::new();
            let context_start = object_index
                .checked_sub(1)
                .and_then(|index| objects.get(index))
                .map_or(0, |(offset, _)| *offset);
            let (Ok(context_start), Ok(start), Ok(end)) = (
                usize::try_from(context_start),
                usize::try_from(start),
                usize::try_from(end),
            ) else {
                continue;
            };
            // A sketch in the configuration objects takes the one frame that
            // the objects of its feature in the `ResolvedFeatures` lanes state.
            let main_lane_support = is_supplemental_config_lane(lane)
                .then(|| main_lane_frames.get(native_feature.id.as_str()).copied())
                .flatten();
            let support = if let Some(support) = main_lane_support {
                Some(support)
            } else if block_definition {
                super::holes::reference_support_frame_with_cache(
                    cached,
                    &lane.native_payload,
                    plane_frames,
                    plane_index,
                    cached_context.walk(lane).classes,
                    [context_start, start, end],
                )
            } else {
                super::holes::feature_input_support_frame_with_cache(
                    cached,
                    &lane.native_payload,
                    plane_frames,
                    plane_index,
                    cached_context.walk(lane),
                    [context_start, start, end],
                )
            }
            .or_else(|| feature_frames.get(native_feature.id.as_str()).copied());
            // A sketch that holds no plane record and follows a plane object
            // lies on that plane, not on the plane's own reference.
            let support = match support {
                Some(SupportFrame {
                    binding: PlaneBinding::Borrowed { own_records: false },
                    ..
                }) => object_index
                    .checked_sub(1)
                    .and_then(|index| objects.get(index))
                    .and_then(|(_, preceding)| names.of(preceding)?.object_id?.value())
                    .and_then(|source| plane_frames.get(&source))
                    .map(|plane| SupportFrame {
                        frame: plane.as_tuple(),
                        binding: PlaneBinding::Stored,
                    })
                    .or(support),
                support => support,
            };
            let binding = support.map_or(PlaneBinding::Stored, |support| support.binding);
            let inward = support.is_some_and(|support| {
                plane_index.inward_normal([context_start, start, end], support.frame)
            });
            let frame = support.map(|support| support.frame).or_else(|| {
                block_definition.then_some((
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                ))
            });
            let lane_key = lane
                .id
                .rsplit_once('#')
                .map_or(lane.id.as_str(), |(_, key)| key);
            let Some(sketch_id) = marker_sketch_id(lane_key, native_feature.ordinal) else {
                continue;
            };
            let mut markers = Vec::new();
            for marker in object_markers.iter().copied() {
                let skipped = !matches!(
                    marker.kind(),
                    SketchInputKind::Point
                        | SketchInputKind::ConstrainedPoint
                        | SketchInputKind::LineOrCircle
                        | SketchInputKind::Arc
                ) || index_from_u64(marker.offset()).is_some_and(|offset| {
                    legacy_unlocated_geometry_handle(&lane.native_payload, offset)
                        || auxiliary_profile_record(&lane.native_payload, offset)
                        || relation_reference_curve_record(
                            &lane.native_payload,
                            marker,
                            &object_markers,
                        )
                        || terminal_carriers.carries(marker)
                });
                if skipped {
                    if !reads_from_record(marker) {
                        continue;
                    }
                    admitted_by_record.insert(marker.id());
                }
                markers.push(marker);
            }
            // A feature object whose markers in this lane give no entity
            // keeps the curves that its unmarked records read, unless another
            // feature's markers stand in its range or its markers are in
            // another lane.
            let foreign_marker = marker_offsets
                .within(u64_from_index(start), u64_from_index(end))
                .iter()
                .any(|&offset| {
                    offset != u64_from_index(start) && !object_marker_ids.contains_key(&offset)
                });
            let entity_marker = object_markers.iter().any(|marker| {
                matches!(
                    marker.kind(),
                    SketchInputKind::Point
                        | SketchInputKind::ConstrainedPoint
                        | SketchInputKind::LineOrCircle
                        | SketchInputKind::Arc
                )
            });
            let records_alone = markers.is_empty()
                && bound_sketch.is_none()
                && !block_definition
                && !foreign_marker
                && !entity_marker
                && !entity_owners.contains(native_feature.id.as_str())
                && record_lists
                    .curves_in(start..end)
                    .filter(|&offset| !marker_offsets.contains(u64_from_index(offset)))
                    .any(|offset| {
                        matches!(
                            listed_entity(
                                &lane.native_payload,
                                record_lists,
                                offset,
                                &owns,
                                &|[u, v]: [f64; 2]| Some(Point2::new(u, v)),
                                classes,
                            ),
                            Some(Ok(_))
                        )
                    });
            if markers.is_empty() && !records_alone {
                if bound_sketch.is_none() && !block_definition {
                    losses.extend(unread_curve_records_loss(
                        &UnreadRecords {
                            payload: &lane.native_payload,
                            lists: record_lists,
                            markers: &marker_offsets,
                            classes: cached_context
                                .exact
                                .and_then(|exact| exact.known_tags(&lane.id)),
                        },
                        record_lists
                            .curves_in(start..end)
                            .filter(|&offset| !marker_offsets.contains(u64_from_index(offset))),
                        &|[u, v]: [f64; 2]| Some(Point2::new(u, v)),
                        &format!("Sketch {sketch_id} (feature {})", native_feature.name),
                    ));
                }
                let has_unbound_marker =
                    marker_offsets.any_strictly_between(u64_from_index(start), u64_from_index(end));
                if object_markers.is_empty()
                    && !has_unbound_marker
                    && !marker_owners.contains(native_feature.id.as_str())
                    && bound_sketch.is_none()
                    && !block_definition
                {
                    if !sketches.iter().any(|sketch| sketch.id == sketch_id) {
                        let sketch = Sketch {
                            id: sketch_id.clone(),
                            name: Some(native_feature.name.clone()),
                            configuration: lane.configuration.clone(),
                            placement: match frame {
                                Some((origin, normal, u_axis)) => {
                                    match crate::design_read::sketches::SketchPlacement::try_resolved(
                                        origin, normal, u_axis,
                                    ) {
                                        Ok(placement) => placement.with_inward_normal(inward),
                                        Err(_) => continue,
                                    }
                                }
                                None => crate::design_read::sketches::SketchPlacement::Unresolved {},
                            },
                            profiles: crate::design_read::sketches::SketchProfiles::default(),
                            native_ref: Some(lane.id.clone()),
                        };
                        let transform = sketch_frame_marker_transform(&sketch, QUANTUM);
                        place_walked_texts(
                            walked_texts,
                            lane,
                            start..end,
                            &sketch_id,
                            &|position: [f64; 2]| {
                                project_marker_point(transform.as_ref()?, position)
                            },
                            texts,
                        );
                        sketches.push(sketch);
                        plane_bindings.record(&sketch_id, binding);
                    }
                    nodes[feature_index].role = Role::Sketch(Some(sketch_id));
                }
                continue;
            }
            let stream_reading = bound_sketch.clone().filter(is_profile_stream_sketch);
            if let Some(read) = sketches.iter().find(|sketch| sketch.id == sketch_id) {
                // A later pass over configuration states meets the marker
                // sketch the first pass read, and takes it in place of a
                // stream circle only where the first pass did.
                if stream_reading.is_some() && read.profiles.is_empty() {
                    continue;
                }
                let stream = stream_reading
                    .as_ref()
                    .and_then(|stream| sketches.iter().find(|sketch| sketch.id == *stream));
                if let Some(stream) = stream {
                    let entities =
                        EntityIndex::new(sketch_entities.iter().filter(|entity| {
                            entity.sketch == sketch_id || entity.sketch == stream.id
                        }));
                    let planar = finalizes_planar(
                        sketch_entities
                            .iter()
                            .filter(|entity| entity.sketch == sketch_id),
                        |_| false,
                    );
                    let revolve_profile =
                        is_revolve_profile(nodes, &nodes[feature_index], &stream.id);
                    if !matches!(
                        marker_reading(read, stream, &entities, planar, revolve_profile, solid),
                        MarkerReading::Binds(_)
                    ) {
                        continue;
                    }
                }
                nodes[feature_index].role = bound_role(sketch_id);
                continue;
            }
            if stream_reading.is_none()
                && bound_sketch
                    .as_ref()
                    .is_some_and(|sketch| !sketch.as_str().contains("sketch#compact:"))
            {
                continue;
            }
            let mut sketch = Sketch {
                id: sketch_id.clone(),
                name: Some(native_feature.name.clone()),
                configuration: lane.configuration.clone(),
                placement: match frame {
                    Some((origin, normal, u_axis)) => {
                        match crate::design_read::sketches::SketchPlacement::try_resolved(
                            origin, normal, u_axis,
                        ) {
                            Ok(placement) => placement.with_inward_normal(inward),
                            Err(_) => continue,
                        }
                    }
                    None => crate::design_read::sketches::SketchPlacement::Unresolved {},
                },
                profiles: crate::design_read::sketches::SketchProfiles::default(),
                native_ref: Some(lane.id.clone()),
            };
            let transform = MarkerTransform::identity();
            let encoded_rectangle =
                indexed_rectangle_from_line_cycle(&lane.native_payload, &object_markers);
            let inferred_points = std::cell::OnceCell::new();
            let mut projected = Vec::new();
            let mut held = Vec::new();
            let mut chord_conflicts = Vec::new();
            let mut listed_elsewhere = Vec::new();
            let mut listed_entities = HashMap::new();
            let mut outside_profile = HashSet::new();
            let mut unread_admitted = Vec::new();
            let projection_notes = losses.len();
            let project_coordinates =
                |position: [f64; 2]| project_marker_point(&transform, position);
            for marker in markers.iter().copied() {
                let native_kind = cadmpeg_core::nonblank_literal!(
                    "sldprt:marker-geometry:{}",
                    marker.kind().native_code()
                );
                let (listed, record_conflict) =
                    match index_from_u64(marker.offset()).and_then(|offset| {
                        listed_entity(
                            &lane.native_payload,
                            record_lists,
                            offset,
                            &owns,
                            &project_coordinates,
                            classes,
                        )
                    }) {
                        Some(Ok(listed)) => (Some(listed), None),
                        Some(Err(conflict)) => (None, Some(conflict)),
                        None => (None, None),
                    };
                if listed.is_none() && admitted_by_record.contains(marker.id()) {
                    unread_admitted.push((marker.id().to_owned(), record_conflict));
                    continue;
                }
                let entity = (|| -> Result<_, MarkerGeometryFailure> {
                    if let Some(listed) = &listed {
                        let construction = listed.construction.map(|bit| {
                            index_from_u64(marker.offset()).map_or(bit, |offset| {
                                marker_is_construction(
                                    &lane.native_payload,
                                    record_lists,
                                    offset,
                                    &listed.geometry,
                                    Some(bit),
                                )
                            })
                        });
                        return Ok((
                            listed.geometry.clone(),
                            (construction.unwrap_or_default(), construction.is_some()),
                        ));
                    }
                    let project = |endpoint: &SketchInputEntity| {
                        let [u, v] = endpoint.coordinates_m?.get();
                        let point = transform.apply(quantize(
                            Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR),
                            QUANTUM,
                        ))?;
                        Some(Point2::new(
                            f64_from_i64(point.0)? * QUANTUM,
                            f64_from_i64(point.1)? * QUANTUM,
                        ))
                    };
                    let is_recovered_legacy_profile_point = |endpoint: &SketchInputEntity| {
                        usize::try_from(endpoint.offset())
                            .ok()
                            .is_some_and(|offset| {
                                legacy_140_profile_point_variant_coordinates(
                                    &lane.native_payload,
                                    offset,
                                )
                                .is_some()
                            })
                    };
                    let geometry = match marker.kind() {
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint => {
                            let point = project(marker).ok_or(MarkerGeometryFailure::Absent)?;
                            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                                position: point,
                            })
                            .ok()
                            .ok_or(MarkerGeometryFailure::Absent)?
                        }
                        SketchInputKind::LineOrCircle => {
                            let mut circle_geometry = legacy_profile_radial_circle(
                                &lane.native_payload,
                                marker,
                                &object_markers,
                            );
                            if circle_geometry.is_none() {
                                circle_geometry = compact_profile_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = current_profile_circle_dimension(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = compact_legacy_terminal_diameter_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = compact_legacy_profile_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = extended_geometry_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = coordinate_roster_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = wide_coordinate_roster_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if let Some((center, radius)) = circle_geometry {
                                let point = transform
                                    .apply(quantize(
                                        Point2::new(
                                            center[0] * NATIVE_TO_IR,
                                            center[1] * NATIVE_TO_IR,
                                        ),
                                        QUANTUM,
                                    ))
                                    .ok_or(MarkerGeometryFailure::Absent)?;
                                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                                    center: Point2::new(
                                        f64_from_i64(point.0)
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            * QUANTUM,
                                        f64_from_i64(point.1)
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            * QUANTUM,
                                    ),
                                    radius: Length::new(radius * NATIVE_TO_IR)
                                        .ok_or(MarkerGeometryFailure::Absent)?,
                                })
                                .ok()
                                .ok_or(MarkerGeometryFailure::Absent)?
                            } else {
                                let endpoints = output_curve_endpoint_markers(
                                    &lane.native_payload,
                                    marker,
                                    &markers_by_id,
                                    &object_markers,
                                );
                                if let [start_marker, end_marker] = endpoints.as_slice() {
                                    let (Some(start), Some(end)) =
                                        (project(start_marker), project(end_marker))
                                    else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    if start == end {
                                        if is_recovered_legacy_profile_point(start_marker)
                                            || is_recovered_legacy_profile_point(end_marker)
                                        {
                                            // A zero-length line is not valid IR geometry. Preserve
                                            // the marker whose endpoint collapsed because a newly
                                            // recognized profile point supplied its coordinates.
                                            SketchGeometry::native(cadmpeg_core::nonblank_const!(
                                                DEGENERATE_LINE_PLACEHOLDER
                                            ))
                                        } else {
                                            return Err(MarkerGeometryFailure::Absent);
                                        }
                                    } else {
                                        SketchGeometry::try_from(SketchGeometryDefinition::Line {
                                            start,
                                            end,
                                        })
                                        .ok()
                                        .ok_or(MarkerGeometryFailure::Absent)?
                                    }
                                } else if let Some([start, end]) = {
                                    let mut endpoints = extended_declared_inline_line_endpoints(
                                        &lane.native_payload,
                                        marker,
                                        &object_markers,
                                    )
                                    .map(|endpoints| {
                                        endpoints.map(cadmpeg_ir::units::FiniteVector::get)
                                    })
                                    .or_else(|| {
                                        extended_linked_inline_line_endpoints(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                        )
                                        .map(|endpoints| {
                                            endpoints.map(cadmpeg_ir::units::FiniteVector::get)
                                        })
                                    })
                                    .or_else(|| {
                                        extended_identity_inline_line_endpoints(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                        )
                                        .map(|endpoints| {
                                            endpoints.map(cadmpeg_ir::units::FiniteVector::get)
                                        })
                                    });
                                    if endpoints.is_none() {
                                        let inferred = match inferred_points.get() {
                                            Some(inferred) => inferred,
                                            None => {
                                                let inferred = inferred_point_coordinates_by_index(
                                                    ctx,
                                                    lane,
                                                    native_feature.id.as_str(),
                                                )?;
                                                inferred_points.get_or_init(|| inferred)
                                            }
                                        };
                                        endpoints = implicit_coordinate_roster_curve_endpoints(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                            inferred,
                                        );
                                    }
                                    endpoints.or_else(|| {
                                        compact_legacy_142_profile_curve_endpoints(
                                            &lane.native_payload,
                                            index_from_u64(marker.offset())?,
                                        )
                                        .map(|endpoints| {
                                            endpoints.map(cadmpeg_ir::units::FiniteVector::get)
                                        })
                                    })
                                } {
                                    let (Some(start), Some(end)) =
                                        (project_coordinates(start), project_coordinates(end))
                                    else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    if start == end {
                                        return Err(MarkerGeometryFailure::Absent);
                                    }
                                    SketchGeometry::try_from(SketchGeometryDefinition::Line {
                                        start,
                                        end,
                                    })
                                    .ok()
                                    .ok_or(MarkerGeometryFailure::Absent)?
                                } else {
                                    SketchGeometry::native(native_kind)
                                }
                            }
                        }
                        SketchInputKind::Arc => {
                            let endpoints = marker_curve_endpoint_markers(
                                &lane.native_payload,
                                marker,
                                &markers_by_id,
                                &object_markers,
                            );
                            let mut circle_geometry = equal_index_coordinate_roster_full_circle(
                                &lane.native_payload,
                                marker,
                                &object_markers,
                            );
                            if circle_geometry.is_none() {
                                circle_geometry = compact_profile_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = coordinate_roster_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if circle_geometry.is_none() {
                                circle_geometry = wide_coordinate_roster_full_circle(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                );
                            }
                            if let Some((center, radius)) = circle_geometry {
                                let point = transform
                                    .apply(quantize(
                                        Point2::new(
                                            center[0] * NATIVE_TO_IR,
                                            center[1] * NATIVE_TO_IR,
                                        ),
                                        QUANTUM,
                                    ))
                                    .ok_or(MarkerGeometryFailure::Absent)?;
                                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                                    center: Point2::new(
                                        f64_from_i64(point.0)
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            * QUANTUM,
                                        f64_from_i64(point.1)
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            * QUANTUM,
                                    ),
                                    radius: Length::new(radius * NATIVE_TO_IR)
                                        .ok_or(MarkerGeometryFailure::Absent)?,
                                })
                                .ok()
                                .ok_or(MarkerGeometryFailure::Absent)?
                            } else if let (Some(point), Some(radius)) =
                                (marker.coordinates_m.and_then(|_| project(marker)), {
                                    let radius = coordinate_circle_radius(
                                        &lane.native_payload,
                                        marker,
                                        &object_markers,
                                    );
                                    if radius.is_some() {
                                        radius
                                    } else {
                                        legacy_coordinate_circle_radius(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                        )
                                    }
                                })
                            {
                                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                                    center: point,
                                    radius: Length::new(radius * NATIVE_TO_IR)
                                        .ok_or(MarkerGeometryFailure::Absent)?,
                                })
                                .ok()
                                .ok_or(MarkerGeometryFailure::Absent)?
                            } else if let (Some(center), Some((major_axis, major, minor))) = (
                                marker.coordinates_m.and_then(|_| project(marker)),
                                coordinate_ellipse_axes(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                ),
                            ) {
                                let axis = transform
                                    .apply_axes(quantize(
                                        Point2::new(major_axis[0], major_axis[1]),
                                        QUANTUM,
                                    ))
                                    .ok_or(MarkerGeometryFailure::Absent)?;
                                SketchGeometry::try_from(SketchGeometryDefinition::Ellipse {
                                    center,
                                    major_angle: Angle::new(
                                        (f64_from_i64(axis.1)
                                            .ok_or(MarkerGeometryFailure::Absent)?)
                                        .atan2(
                                            f64_from_i64(axis.0)
                                                .ok_or(MarkerGeometryFailure::Absent)?,
                                        ),
                                    )
                                    .ok_or(MarkerGeometryFailure::Absent)?,
                                    radii: crate::design_read::sketches::EllipseRadii {
                                        major_radius: Length::new(major * NATIVE_TO_IR)
                                            .ok_or(MarkerGeometryFailure::Absent)?,
                                        minor_radius: Length::new(minor * NATIVE_TO_IR)
                                            .ok_or(MarkerGeometryFailure::Absent)?,
                                    },
                                    bounds: None,
                                })
                                .ok()
                                .ok_or(MarkerGeometryFailure::Absent)?
                            } else if let Some([center, start, end]) =
                                index_from_u64(marker.offset()).and_then(|offset| {
                                    inline_arc_coordinates(&lane.native_payload, offset)
                                })
                            {
                                let (Some(center), Some(start), Some(end)) = (
                                    project_coordinates(center.get()),
                                    project_coordinates(start.get()),
                                    project_coordinates(end.get()),
                                ) else {
                                    return Err(MarkerGeometryFailure::Absent);
                                };
                                minor_arc_geometry(start, end, center, QUANTUM).unwrap_or_else(
                                    || {
                                        SketchGeometry::native(cadmpeg_core::nonblank_const!(
                                            ARC_POINTS_PLACEHOLDER
                                        ))
                                    },
                                )
                            } else if let ([start, end], Some(point)) = (
                                endpoints.as_slice(),
                                marker.coordinates_m.and_then(|_| project(marker)),
                            ) {
                                let (Some(start), Some(end)) = (project(start), project(end))
                                else {
                                    return Err(MarkerGeometryFailure::Absent);
                                };
                                minor_arc_geometry(start, end, point, QUANTUM)
                                    .unwrap_or_else(|| SketchGeometry::native(native_kind))
                            } else {
                                (|| -> Result<SketchGeometry, MarkerGeometryFailure> {
                                    let [start, end] = endpoints.as_slice() else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    let (start, end) = (
                                        project(start).ok_or(MarkerGeometryFailure::Absent)?,
                                        project(end).ok_or(MarkerGeometryFailure::Absent)?,
                                    );
                                    let offset = index_from_u64(marker.offset())
                                        .ok_or(MarkerGeometryFailure::Absent)?;
                                    if extended_wide_construction_line_roster_indices(
                                        &lane.native_payload,
                                        offset,
                                    )
                                    .is_some()
                                        || packed_compact_legacy_curve_endpoint_indices(
                                            &lane.native_payload,
                                            offset,
                                        )
                                        .is_some_and(
                                            |_| {
                                                marker_profile_curve_role(
                                                    &lane.native_payload,
                                                    offset,
                                                ) == Some(2)
                                            },
                                        )
                                        || legacy_direct_compact_selected_axis_endpoint_indices(
                                            &lane.native_payload,
                                            offset,
                                        )
                                        .is_some()
                                    {
                                        return SketchGeometry::try_from(
                                            SketchGeometryDefinition::Line { start, end },
                                        )
                                        .map_err(|_| MarkerGeometryFailure::Absent);
                                    }
                                    let legacy_center = match legacy_marker104_arc_center(
                                        &lane.native_payload,
                                        marker,
                                        &object_markers,
                                        [endpoints[0], endpoints[1]],
                                    ) {
                                        Some(center) => Some(center),
                                        None => legacy_compact_diameter_arc_center(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                            [endpoints[0], endpoints[1]],
                                        ),
                                    };
                                    if let Some([u, v]) = legacy_center {
                                        let center = transform
                                            .apply(quantize(
                                                Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR),
                                                QUANTUM,
                                            ))
                                            .ok_or(MarkerGeometryFailure::Absent)?;
                                        let center = Point2::new(
                                            f64_from_i64(center.0)
                                                .ok_or(MarkerGeometryFailure::Absent)?
                                                * QUANTUM,
                                            f64_from_i64(center.1)
                                                .ok_or(MarkerGeometryFailure::Absent)?
                                                * QUANTUM,
                                        );
                                        return minor_arc_geometry(start, end, center, QUANTUM)
                                            .ok_or(MarkerGeometryFailure::Absent);
                                    }
                                    if indexed_arc_uses_coordinate_center(
                                        &lane.native_payload,
                                        offset,
                                    ) {
                                        let [start_u, start_v] = endpoints[0]
                                            .coordinates_m
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            .get();
                                        let [end_u, end_v] = endpoints[1]
                                            .coordinates_m
                                            .ok_or(MarkerGeometryFailure::Absent)?
                                            .get();
                                        let roster_center = coordinate_roster_arc_center(
                                            &lane.native_payload,
                                            marker,
                                            &object_markers,
                                            [endpoints[0], endpoints[1]],
                                        )
                                        .map(|[u, v]| {
                                            Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR)
                                        });
                                        let roster_center_witness = roster_center.is_some();
                                        let candidates = collect_marker_arc_centers(
                                            &object_markers,
                                            endpoints[0].id(),
                                            endpoints[1].id(),
                                            NATIVE_TO_IR,
                                        );
                                        let (center_start, center_end) =
                                            if current_indexed_arc_reverses_center_sweep(
                                                &lane.native_payload,
                                                offset,
                                            ) {
                                                (
                                                    Point2::new(
                                                        end_u * NATIVE_TO_IR,
                                                        end_v * NATIVE_TO_IR,
                                                    ),
                                                    Point2::new(
                                                        start_u * NATIVE_TO_IR,
                                                        start_v * NATIVE_TO_IR,
                                                    ),
                                                )
                                            } else {
                                                (
                                                    Point2::new(
                                                        start_u * NATIVE_TO_IR,
                                                        start_v * NATIVE_TO_IR,
                                                    ),
                                                    Point2::new(
                                                        end_u * NATIVE_TO_IR,
                                                        end_v * NATIVE_TO_IR,
                                                    ),
                                                )
                                            };
                                        let center = match roster_center {
                                            Some(center) => Some(center),
                                            None => unique_arc_center_marker(
                                                center_start,
                                                center_end,
                                                &candidates,
                                                QUANTUM,
                                            ),
                                        };
                                        if let Some(center) = center {
                                            let center = transform
                                                .apply(quantize(center, QUANTUM))
                                                .ok_or(MarkerGeometryFailure::Absent)?;
                                            let center = Point2::new(
                                                f64_from_i64(center.0)
                                                    .ok_or(MarkerGeometryFailure::Absent)?
                                                    * QUANTUM,
                                                f64_from_i64(center.1)
                                                    .ok_or(MarkerGeometryFailure::Absent)?
                                                    * QUANTUM,
                                            );
                                            // The three transformed points are quantized independently.
                                            // Allow two quanta when the record supplies the center directly.
                                            let tolerance = if roster_center_witness {
                                                QUANTUM * 2.0
                                            } else {
                                                QUANTUM
                                            };
                                            let geometry =
                                                minor_arc_geometry(start, end, center, tolerance);
                                            return geometry.ok_or(MarkerGeometryFailure::Absent);
                                        }
                                    }
                                    let [start_marker, end_marker] = endpoints.as_slice() else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    let [start_u, start_v] = start_marker
                                        .coordinates_m
                                        .ok_or(MarkerGeometryFailure::Absent)?
                                        .get();
                                    let [end_u, end_v] = end_marker
                                        .coordinates_m
                                        .ok_or(MarkerGeometryFailure::Absent)?
                                        .get();
                                    let candidates = collect_marker_arc_centers(
                                        &object_markers,
                                        start_marker.id(),
                                        end_marker.id(),
                                        NATIVE_TO_IR,
                                    );
                                    if let Some(center) = unique_arc_center_marker(
                                        Point2::new(start_u * NATIVE_TO_IR, start_v * NATIVE_TO_IR),
                                        Point2::new(end_u * NATIVE_TO_IR, end_v * NATIVE_TO_IR),
                                        &candidates,
                                        QUANTUM,
                                    ) {
                                        let center = transform
                                            .apply(quantize(center, QUANTUM))
                                            .ok_or(MarkerGeometryFailure::Absent)?;
                                        let center = Point2::new(
                                            f64_from_i64(center.0)
                                                .ok_or(MarkerGeometryFailure::Absent)?
                                                * QUANTUM,
                                            f64_from_i64(center.1)
                                                .ok_or(MarkerGeometryFailure::Absent)?
                                                * QUANTUM,
                                        );
                                        return minor_arc_geometry(start, end, center, QUANTUM)
                                            .ok_or(MarkerGeometryFailure::Absent);
                                    }
                                    if let Some([tu, tv]) =
                                        compact_bounded_curve_tangent(&lane.native_payload, offset)
                                    {
                                        let (tu, tv) = transform
                                            .apply_axes(quantize(Point2::new(tu, tv), QUANTUM))
                                            .ok_or(MarkerGeometryFailure::Absent)?;
                                        return tangent_bounded_curve(
                                            start,
                                            end,
                                            [
                                                f64_from_i64(tu)
                                                    .ok_or(MarkerGeometryFailure::Absent)?
                                                    * QUANTUM,
                                                f64_from_i64(tv)
                                                    .ok_or(MarkerGeometryFailure::Absent)?
                                                    * QUANTUM,
                                            ],
                                            QUANTUM,
                                        )
                                        .ok_or(MarkerGeometryFailure::Absent);
                                    }
                                    (current_undetailed_bounded_curve_is_line(
                                        &lane.native_payload,
                                        offset,
                                    ) || legacy_undetailed_profile_line(
                                        &lane.native_payload,
                                        offset,
                                    ))
                                    .then_some(
                                        SketchGeometry::try_from(SketchGeometryDefinition::Line {
                                            start,
                                            end,
                                        })
                                        .ok()
                                        .ok_or(MarkerGeometryFailure::Absent)?,
                                    )
                                    .ok_or(MarkerGeometryFailure::Absent)
                                })()
                                .or_else(|failure| {
                                    match failure {
                                        MarkerGeometryFailure::Absent => {
                                            Ok(SketchGeometry::native(native_kind))
                                        }
                                        MarkerGeometryFailure::Codec(error) => {
                                            Err(MarkerGeometryFailure::Codec(error))
                                        }
                                    }
                                })?
                            }
                        }
                        SketchInputKind::Relation(_)
                        | SketchInputKind::Native(_)
                        | SketchInputKind::NativeHandle(_) => {
                            return Err(MarkerGeometryFailure::Absent)
                        }
                    };
                    if matches!(
                        geometry.definition(),
                        SketchGeometryDefinition::Native { .. }
                    ) && marker.coordinates_m.is_some()
                        && index_from_u64(marker.offset()).is_none_or(|offset| {
                            !marker_is_geometry_locus(&lane.native_payload, offset)
                        })
                    {
                        return Err(MarkerGeometryFailure::Absent);
                    }
                    if let (Some(conflict), SketchGeometryDefinition::Line { .. }) =
                        (record_conflict, geometry.definition())
                    {
                        chord_conflicts.push((marker.id().to_owned(), conflict));
                    }
                    let off_chord = record_conflict == Some(ChordConflict::MissesChord);
                    if matches!(
                        geometry.definition(),
                        SketchGeometryDefinition::Native { .. }
                    ) && (record_conflict.is_none() || off_chord)
                    {
                        if let Some((offset, mut read)) =
                            index_from_u64(marker.offset()).and_then(|offset| {
                                let read = if off_chord {
                                    off_chord_arc(
                                        &lane.native_payload,
                                        record_lists,
                                        offset,
                                        &project_coordinates,
                                        classes,
                                    )
                                } else {
                                    listed_entity(
                                        &lane.native_payload,
                                        record_lists,
                                        offset,
                                        &|_| true,
                                        &project_coordinates,
                                        classes,
                                    )?
                                    .ok()
                                };
                                Some((offset, read?))
                            })
                        {
                            read.construction = read.construction.map(|bit| {
                                marker_is_construction(
                                    &lane.native_payload,
                                    record_lists,
                                    offset,
                                    &read.geometry,
                                    Some(bit),
                                )
                            });
                            let mut charges = Vec::new();
                            if off_chord {
                                charges.push(
                                    crate::loss::SldprtLossCode::SketchArcRecordOffChord.note(format!(
                                        "Sketch {sketch_id} (feature {}) marker {} takes the arc of its `sgSketch` curve record at {offset}, which, placed in the sketch, ends off its endpoint point records",
                                        native_feature.name,
                                        marker.id()
                                    )),
                                );
                            }
                            let marker_ids = lane_marker_ids.get_or_init(|| {
                                lane.sketch_entities
                                    .iter()
                                    .map(|marker| (marker.offset(), marker.id()))
                                    .collect::<HashMap<_, _>>()
                            });
                            let held = HeldListedEntity::new(
                                read,
                                |offset| {
                                    marker_ids
                                        .get(&u64_from_index(offset))
                                        .map(|id| (*id).to_owned())
                                },
                                charges,
                            );
                            listed_elsewhere.push((marker.id().to_owned(), held));
                        }
                    }
                    let construction =
                        index_from_u64(marker.offset()).map_or((false, false), |offset| {
                            (
                                marker_is_construction(
                                    &lane.native_payload,
                                    record_lists,
                                    offset,
                                    &geometry,
                                    None,
                                ),
                                record_lists
                                    .listed_curve_kind(&lane.native_payload, offset)
                                    .is_some(),
                            )
                        });
                    Ok((geometry, construction))
                })();
                let entity = match entity {
                    Ok(entity) => Some(entity),
                    Err(MarkerGeometryFailure::Absent) => None,
                    Err(MarkerGeometryFailure::Codec(error)) => return Err(error),
                };
                if let Some((geometry, (construction, read))) = entity {
                    if matches!(
                        geometry.definition(),
                        SketchGeometryDefinition::Native { .. }
                    ) {
                        if let Some(offset) = index_from_u64(marker.offset()) {
                            held_geometry.unresolved_reasons.insert(
                                marker.id().to_owned(),
                                super::sketch_lists::unresolved_handle_reason(
                                    &lane.native_payload,
                                    record_lists,
                                    offset,
                                    classes,
                                ),
                            );
                        }
                    }
                    let mut endpoint_refs = Vec::new();
                    if let Some(listed) = &listed {
                        for at in listed.endpoints.into_iter().flatten() {
                            if let Some(id) = object_marker_ids.get(&u64_from_index(at)) {
                                endpoint_refs.push((*id).to_owned());
                            }
                        }
                    } else if matches!(
                        marker.kind(),
                        SketchInputKind::LineOrCircle | SketchInputKind::Arc
                    ) {
                        let endpoints = output_curve_endpoint_markers(
                            &lane.native_payload,
                            marker,
                            &markers_by_id,
                            &object_markers,
                        );
                        for endpoint in endpoints {
                            endpoint_refs.push(endpoint.id().to_owned());
                        }
                    }
                    let id_text = format!(
                        "sldprt:model:sketch-entity#markers:{lane_key}:{}:{}",
                        native_feature.ordinal,
                        marker.ordinal()
                    );
                    let Ok(entity_id) = SketchEntityId::mint(id_text) else {
                        continue;
                    };
                    let held_handle = matches!(
                        geometry.definition(),
                        SketchGeometryDefinition::Native { native_kind }
                            if native_kind.as_str() == ARC_POINTS_PLACEHOLDER
                    );
                    let center_ref = listed
                        .as_ref()
                        .and_then(|listed| listed.center)
                        .and_then(|at| object_marker_ids.get(&u64_from_index(at)))
                        .map(|id| (*id).to_owned());
                    let mut entity = SketchEntity::new(entity_id, sketch_id.clone(), geometry)
                        .with_construction(construction)
                        .with_native_ref(Some(marker.id().to_owned()))
                        .with_endpoint_refs(endpoint_refs)
                        .with_center_ref(center_ref);
                    if read {
                        entity.read_construction(construction);
                    }
                    entity.helper = index_from_u64(marker.offset()).and_then(|offset| {
                        helper_record(
                            &lane.native_payload,
                            record_lists,
                            offset,
                            cached_context
                                .exact
                                .and_then(|exact| exact.known_tags(&lane.id)),
                        )
                    });
                    if let Some(listed) = &listed {
                        if listed.outside_profile {
                            outside_profile.insert(entity.id().clone());
                        }
                        listed_entities.insert(
                            entity.id().clone(),
                            (
                                entity.geometry.clone(),
                                entity.endpoint_refs.clone(),
                                entity.center_ref.clone(),
                            ),
                        );
                    }
                    if held_handle {
                        held.push(entity);
                    } else {
                        projected.push(entity);
                    }
                }
            }
            let mut unread_records = Vec::new();
            for offset in record_lists.curves_in(start..end) {
                if marker_offsets.contains(u64_from_index(offset)) {
                    continue;
                }
                let listed = match listed_entity(
                    &lane.native_payload,
                    record_lists,
                    offset,
                    &owns,
                    &project_coordinates,
                    classes,
                ) {
                    Some(Ok(listed)) => listed,
                    Some(Err(ChordConflict::SplineUnread(_))) => continue,
                    _ => {
                        unread_records.push(offset);
                        continue;
                    }
                };
                let Ok(entity_id) = SketchEntityId::mint(format!(
                    "sldprt:model:sketch-entity#markers:{lane_key}:{}:record:{offset}",
                    native_feature.ordinal
                )) else {
                    continue;
                };
                let endpoint_refs = listed
                    .endpoints
                    .into_iter()
                    .flatten()
                    .filter_map(|at| object_marker_ids.get(&u64_from_index(at)))
                    .map(|id| (*id).to_owned())
                    .collect();
                let Some(bit) = listed.construction else {
                    continue;
                };
                let center_ref = listed
                    .center
                    .and_then(|at| object_marker_ids.get(&u64_from_index(at)))
                    .map(|id| (*id).to_owned());
                let construction = marker_is_construction(
                    &lane.native_payload,
                    record_lists,
                    offset,
                    &listed.geometry,
                    Some(bit),
                );
                let entity = SketchEntity::new(entity_id, sketch_id.clone(), listed.geometry)
                    .with_read_construction(construction)
                    .with_endpoint_refs(endpoint_refs)
                    .with_center_ref(center_ref);
                if listed.outside_profile {
                    outside_profile.insert(entity.id().clone());
                }
                listed_entities.insert(
                    entity.id().clone(),
                    (
                        entity.geometry.clone(),
                        entity.endpoint_refs.clone(),
                        entity.center_ref.clone(),
                    ),
                );
                projected.push(entity);
            }
            losses.extend(unread_curve_records_loss(
                &UnreadRecords {
                    payload: &lane.native_payload,
                    lists: record_lists,
                    markers: &marker_offsets,
                    classes: cached_context
                        .exact
                        .and_then(|exact| exact.known_tags(&lane.id)),
                },
                unread_records,
                &project_coordinates,
                &format!("Sketch {sketch_id} (feature {})", native_feature.name),
            ));
            let listed_curves = listed_entities.values().any(|(geometry, _, _)| {
                !matches!(
                    geometry.definition(),
                    SketchGeometryDefinition::Point { .. }
                )
            });
            if let Some(rectangle) = encoded_rectangle.filter(|_| !listed_curves) {
                let mut rectangle_marker_refs = HashSet::new();
                for marker in &object_markers {
                    let Some(marker_id) = (|| {
                        let offset = index_from_u64(marker.offset())?;
                        compact_legacy_curve_endpoint_indices(&lane.native_payload, offset)
                            .or_else(|| {
                                compact_legacy_code_one_line_endpoint_indices(
                                    &lane.native_payload,
                                    offset,
                                )
                            })
                            .or_else(|| {
                                legacy_extended_rectangle_line_endpoints(
                                    &lane.native_payload,
                                    offset,
                                )
                            })
                            .or_else(|| {
                                current_compact_rectangle_line_endpoints(
                                    &lane.native_payload,
                                    offset,
                                )
                            })
                            .or_else(|| {
                                compact_legacy_rectangle_line_endpoints(
                                    &lane.native_payload,
                                    offset,
                                )
                            })
                            .or_else(|| {
                                current_wide_rectangle_line_endpoints(&lane.native_payload, offset)
                            })?;
                        Some(marker.id())
                    })() else {
                        continue;
                    };
                    rectangle_marker_refs.insert(marker_id);
                }
                projected.retain(|entity| {
                    entity
                        .native_ref
                        .as_deref()
                        .is_none_or(|native| !rectangle_marker_refs.contains(native))
                });
                let corners = rectangle.map(|point| {
                    let point = transform.apply(quantize(
                        Point2::new(point.u * NATIVE_TO_IR, point.v * NATIVE_TO_IR),
                        QUANTUM,
                    ))?;
                    Some(Point2::new(
                        f64_from_i64(point.0)? * QUANTUM,
                        f64_from_i64(point.1)? * QUANTUM,
                    ))
                });
                let [Some(first), Some(second), Some(third), Some(fourth)] = corners else {
                    continue;
                };
                let corners = [first, second, third, fourth];
                let point_matches_corner = |point: Point2, corner: Point2| {
                    same_dimension_length(point.u, corner.u)
                        && same_dimension_length(point.v, corner.v)
                };
                let mut misplaced_points =
                    projected.iter().enumerate().filter_map(|(index, entity)| {
                        let SketchGeometryDefinition::Point { position } =
                            *entity.geometry.definition()
                        else {
                            return None;
                        };
                        corners
                            .iter()
                            .all(|corner| !point_matches_corner(position.get(), *corner))
                            .then_some(index)
                    });
                let mut missing_corners = corners.iter().copied().filter(|corner| {
                    projected.iter().all(|entity| {
                        !matches!(entity.geometry.definition(),
                            SketchGeometryDefinition::Point { position }
                                if point_matches_corner(position.get(), *corner))
                    })
                });
                if let (Some(point), None, Some(corner), None) = (
                    misplaced_points.next(),
                    misplaced_points.next(),
                    missing_corners.next(),
                    missing_corners.next(),
                ) {
                    projected[point].geometry =
                        match SketchGeometry::try_from(SketchGeometryDefinition::Point {
                            position: corner,
                        }) {
                            Ok(geometry) => geometry,
                            Err(_) => continue,
                        };
                }
                for entity in &mut projected {
                    let SketchGeometryDefinition::Native { .. } = *entity.geometry.definition()
                    else {
                        continue;
                    };
                    let Some(marker) = entity
                        .native_ref
                        .as_deref()
                        .and_then(|native| markers_by_id.get(native).copied())
                    else {
                        continue;
                    };
                    let Some([u, v]) =
                        legacy_extended_rectangle_diagonal_endpoint(&lane.native_payload, marker)
                            .map(cadmpeg_ir::units::FiniteVector::get)
                    else {
                        continue;
                    };
                    let Some(endpoint) = transform
                        .apply(quantize(
                            Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR),
                            QUANTUM,
                        ))
                        .and_then(|point| {
                            Some(Point2::new(
                                f64_from_i64(point.0)? * QUANTUM,
                                f64_from_i64(point.1)? * QUANTUM,
                            ))
                        })
                    else {
                        continue;
                    };
                    let mut matching = corners
                        .iter()
                        .enumerate()
                        .filter(|(_, corner)| {
                            same_dimension_length(corner.u, endpoint.u)
                                && same_dimension_length(corner.v, endpoint.v)
                        })
                        .map(|(index, _)| index);
                    let (Some(index), None) = (matching.next(), matching.next()) else {
                        continue;
                    };
                    entity.geometry =
                        match SketchGeometry::try_from(SketchGeometryDefinition::Line {
                            start: endpoint,
                            end: corners[(index + 2) % corners.len()],
                        }) {
                            Ok(geometry) => geometry,
                            Err(_) => continue,
                        };
                }
                for (index, start) in corners.iter().enumerate() {
                    let id_text = format!(
                        "sldprt:model:sketch-entity#markers:{lane_key}:{}:rectangle:{index}",
                        native_feature.ordinal
                    );
                    let Ok(entity_id) = SketchEntityId::mint(id_text) else {
                        continue;
                    };
                    let owner = sketch_id.clone();
                    let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Line {
                        start: *start,
                        end: corners[(index + 1) % corners.len()],
                    }) else {
                        continue;
                    };
                    projected.push(SketchEntity::new(entity_id, owner, geometry));
                }
            }
            resolve_two_center_semicircle_profile(
                &lane.native_payload,
                &object_markers,
                &mut projected,
                QUANTUM,
            );
            resolve_slot_marker_arcs(
                &lane.native_payload,
                &object_markers,
                &mut projected,
                QUANTUM,
            );
            resolve_connected_marker_arcs(&mut projected, QUANTUM);
            for entity in &mut projected {
                if let Some((geometry, endpoint_refs, center_ref)) =
                    listed_entities.get(entity.id())
                {
                    entity.geometry = geometry.clone();
                    entity.endpoint_refs = endpoint_refs.clone();
                    entity.center_ref = center_ref.clone();
                }
            }
            let closed = marker_sketch_profiles(
                &projected,
                |id| listed_entities.contains_key(id),
                &outside_profile,
            );
            let Ok(profiles) = crate::design_read::sketches::SketchProfiles::try_from(closed)
            else {
                continue;
            };
            sketch.profiles = profiles;
            // A sketch that holds only text is kept for its texts.
            let holds_text = stream_reading.is_none()
                && bound_sketch.is_none()
                && walked_texts
                    .iter()
                    .any(|text| (start..end).contains(&text.at));
            if (projected.is_empty() && !holds_text)
                || (bound_sketch.is_some()
                    && stream_reading.is_none()
                    && sketch.profiles.is_empty())
            {
                continue;
            }
            let mut unbound = None;
            if let Some(stream) = &stream_reading {
                let feature = nodes[feature_index].id.clone();
                let planar = finalizes_planar(projected.iter().chain(&held), |marker| {
                    listed_elsewhere.iter().any(|(listed, _)| listed == marker)
                });
                let reason = if let Some(stream_sketch) =
                    sketches.iter().find(|bound| bound.id == *stream)
                {
                    let entities = EntityIndex::new(
                        projected.iter().chain(
                            sketch_entities
                                .iter()
                                .filter(|entity| entity.sketch == *stream),
                        ),
                    );
                    let revolve_profile = is_revolve_profile(nodes, &nodes[feature_index], stream);
                    let reading = if sketch.profiles.is_empty() {
                        MarkerReading::Stays
                    } else {
                        marker_reading(
                            &sketch,
                            stream_sketch,
                            &entities,
                            planar,
                            revolve_profile,
                            solid,
                        )
                    };
                    match reading {
                        MarkerReading::Binds(placement) => {
                            sketch.placement = placement;
                            None
                        }
                        MarkerReading::Unbound(reason) => Some(reason),
                        MarkerReading::Stays => {
                            let Some(added) = addition(
                                ctx,
                                &sketch,
                                projected.iter().chain(&held),
                                stream_sketch,
                                &entities,
                            )?
                            else {
                                forget_projection_notes(losses, projection_notes, &sketch_id);
                                continue;
                            };
                            Some(UnboundReason::StreamBinding(added))
                        }
                    }
                } else if sketch.profiles.is_empty() {
                    Some(UnboundReason::StreamUnread)
                } else {
                    None
                };
                if let Some(reason) = reason {
                    if !planar {
                        forget_projection_notes(losses, projection_notes, &sketch_id);
                        let geometry = projected
                            .iter()
                            .chain(&held)
                            .map(|entity| {
                                final_definition(entity, |marker| {
                                    listed_elsewhere
                                        .iter()
                                        .find(|(listed, _)| listed == marker)
                                        .map(|(_, read)| &read.record.geometry)
                                })
                                .clone()
                            })
                            .collect::<Vec<_>>();
                        let key = (
                            feature.clone(),
                            stream.clone(),
                            sketch.configuration.clone(),
                            sketch.placement,
                            geometry,
                            reason,
                        );
                        if !dropped_readings.contains(&key) {
                            note_dropped_reading(&sketch_id, stream, &feature, reason, losses);
                            dropped_readings.push(key);
                        }
                        continue;
                    }
                    let drawn = projected
                        .iter()
                        .chain(&held)
                        .map(|entity| {
                            final_definition(entity, |marker| {
                                listed_elsewhere
                                    .iter()
                                    .find(|(listed, _)| listed == marker)
                                    .map(|(_, read)| &read.record.geometry)
                            })
                        })
                        .collect::<Vec<_>>();
                    if repeated_marker_reading(
                        sketches,
                        sketch_entities,
                        held_geometry,
                        &sketch,
                        &drawn,
                        native_feature.ordinal,
                    )
                    .is_some()
                    {
                        forget_projection_notes(losses, projection_notes, &sketch_id);
                        continue;
                    }
                    unbound = Some(UnboundMarkerReading {
                        marker: sketch_id.clone(),
                        stream: stream.clone(),
                        feature,
                        reason,
                    });
                    sketch.name = None;
                }
            } else if let Some(bound_sketch) = &bound_sketch {
                sketch_entities.retain(|entity| entity.sketch != *bound_sketch);
                sketches.retain(|sketch| sketch.id != *bound_sketch);
                forget_sketch_notes(losses, bound_sketch);
                // The texts placed in the replaced sketch, from any lane,
                // move to this one, anchored in its frame.
                for text in texts.iter_mut().filter(|text| text.sketch == *bound_sketch) {
                    let walked = lanes.iter().find_map(|other| {
                        let texts = self::walked_texts(cached_context, other);
                        let walked = texts.iter().find(|walked| {
                            walked_text_id(other, walked.at).as_ref() == Some(&text.id)
                        })?;
                        Some((walked, texts))
                    });
                    text.sketch = sketch_id.clone();
                    text.anchor =
                        walked
                            .filter(|(walked, _)| !walked.on_path)
                            .and_then(|(walked, _)| {
                                project_coordinates([walked.position[0], walked.position[1]])
                            });
                    text.outline = walked.and_then(|(walked, texts)| {
                        super::text_outline::curves(walked, texts, &project_coordinates)
                    });
                }
            }
            sketch_entities.extend(projected);
            place_walked_texts(
                walked_texts,
                lane,
                start..end,
                &sketch_id,
                &project_coordinates,
                texts,
            );
            held_geometry.outside_profile.extend(outside_profile);
            held_geometry.handles.extend(held);
            held_geometry.listed.extend(
                listed_elsewhere
                    .into_iter()
                    .map(|(marker, read)| ((sketch_id.clone(), marker), read)),
            );
            held_geometry.chord_conflicts.extend(
                chord_conflicts
                    .into_iter()
                    .map(|(marker, conflict)| ((sketch_id.clone(), marker), conflict)),
            );
            held_geometry.unread_admitted.extend(
                unread_admitted
                    .into_iter()
                    .map(|(marker, conflict)| ((sketch_id.clone(), marker), conflict)),
            );
            sketches.push(sketch);
            plane_bindings.record(&sketch_id, binding);
            if let Some(unbound) = unbound {
                held_geometry.unbound_readings.push(unbound);
                continue;
            }
            nodes[feature_index].role = bound_role(sketch_id);
        }
    }
    let walked = lanes
        .iter()
        .flat_map(|lane| {
            walked_texts(cached_context, lane)
                .iter()
                .filter_map(move |text| Some((walked_text_id(lane, text.at)?, text)))
        })
        .collect::<Vec<_>>();
    let mut dropped = Vec::new();
    let mut off_plane = Vec::new();
    for (id, text) in &walked {
        match texts.iter().find(|placed| placed.id == *id) {
            None => dropped.push(id.as_str().to_owned()),
            Some(placed) if placed.anchor.is_some() && text.position[2] != 0.0 => {
                off_plane.push(id.as_str().to_owned());
            }
            Some(_) => {}
        }
    }
    if !off_plane.is_empty() {
        losses.push(
            crate::loss::SldprtLossCode::DesignSketchTextOffPlane.note(format!(
                "{} sketch texts store a position off the sketch plane; their anchor is the \
                 position's first two coordinates: {}",
                off_plane.len(),
                off_plane.join(", ")
            )),
        );
    }
    if !dropped.is_empty() {
        losses.push(crate::loss::SldprtLossCode::SketchTextDropped.note(format!(
            "{} sketch texts are not transferred: no sketch the compact or marker pass keeps \
             holds them: {}",
            dropped.len(),
            dropped.join(", ")
        )));
    }
    Ok(plane_bindings)
}

/// The id of the sketch read from the compact records of feature `ordinal`
/// in the lane keyed `lane_key`.
fn compact_sketch_id(lane_key: &str, ordinal: u32) -> Option<SketchId> {
    SketchId::mint(format!(
        "sldprt:model:sketch#{COMPACT_SKETCH_KIND}:{lane_key}:{ordinal}"
    ))
    .ok()
}

/// The id of the sketch read from the marker records of feature `ordinal`
/// in the lane keyed `lane_key`.
fn marker_sketch_id(lane_key: &str, ordinal: u32) -> Option<SketchId> {
    SketchId::mint(format!(
        "sldprt:model:sketch#{MARKER_SKETCH_KIND}:{lane_key}:{ordinal}"
    ))
    .ok()
}

/// The feature ordinal of the marker sketch `id`, read from any lane.
fn marker_sketch_ordinal(id: &SketchId) -> Option<u32> {
    let prefix = format!("sldprt:model:sketch#{MARKER_SKETCH_KIND}:");
    id.as_str()
        .strip_prefix(prefix.as_str())?
        .rsplit_once(':')?
        .1
        .parse()
        .ok()
}

/// The unbound marker sketch of feature `ordinal` read from another lane
/// that repeats `sketch`, whose entities have the geometry `drawn`: it has
/// the same placement, and its entities, held arc handles among them, have
/// the geometry of `drawn`, one for one. Both sides are compared with the
/// geometry the finalize pass gives a placeholder from its marker's
/// `sgSketch` record (`final_definition`).
fn repeated_marker_reading<'s>(
    sketches: &'s [Sketch],
    sketch_entities: &[SketchEntity],
    held: &HeldMarkerGeometry,
    sketch: &Sketch,
    drawn: &[&SketchGeometryKind],
    ordinal: u32,
) -> Option<&'s Sketch> {
    sketches
        .iter()
        .filter(|other| {
            other.id != sketch.id
                && other.configuration == sketch.configuration
                && other.placement == sketch.placement
                && marker_sketch_ordinal(&other.id) == Some(ordinal)
        })
        .find(|other| {
            let mut unmatched = sketch_entities
                .iter()
                .chain(&held.handles)
                .filter(|entity| entity.sketch == other.id)
                .map(|entity| {
                    final_definition(entity, |marker| {
                        held.listed
                            .get(&(other.id.clone(), marker.to_owned()))
                            .map(|read| &read.record.geometry)
                    })
                })
                .collect::<Vec<_>>();
            unmatched.len() == drawn.len()
                && drawn.iter().all(|definition| {
                    unmatched
                        .iter()
                        .position(|candidate| candidate == definition)
                        .map(|index| unmatched.swap_remove(index))
                        .is_some()
                })
        })
}

/// The geometry of `entity` once [`finalize_unread_marker_entities`] runs:
/// for a placeholder, the `sgSketch` record geometry that `listed` holds for
/// its marker, where it holds one; otherwise its own.
fn final_definition<'a>(
    entity: &'a SketchEntity,
    listed: impl Fn(&str) -> Option<&'a SketchGeometry>,
) -> &'a SketchGeometryKind {
    let placeholder = matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Native { native_kind }
            if native_kind.as_str().starts_with(MARKER_GEOMETRY_PLACEHOLDER)
    );
    placeholder
        .then(|| entity.native_ref.as_deref().and_then(&listed))
        .flatten()
        .map_or_else(|| entity.geometry.definition(), SketchGeometry::definition)
}

/// Removes the notes that name `sketch`, whose reading another reading of the
/// same feature replaces.
fn forget_sketch_notes(losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>, sketch: &SketchId) {
    losses.retain(|loss| !names_sketch(&loss.message, sketch.as_str()));
}

/// Whether `message` names the identity `sketch` as a whole: the text on
/// either side of it continues no identity.
fn names_sketch(message: &str, sketch: &str) -> bool {
    message.match_indices(sketch).any(|(at, _)| {
        let before = message.get(..at).and_then(|head| head.chars().next_back());
        let after = message.get(at + sketch.len()..);
        !before.is_some_and(continues_identity) && !after.is_some_and(name_continues)
    })
}

/// Whether `text` continues the identity that ends before it. A colon ends an
/// identity unless an identity character follows the colon.
fn name_continues(text: &str) -> bool {
    let mut characters = text.chars();
    match characters.next() {
        Some(':') => characters.next().is_some_and(continues_identity),
        Some(character) => continues_identity(character),
        None => false,
    }
}

/// Whether `character` can continue an identity: an identity holds no
/// whitespace, so a space or sentence punctuation ends one.
fn continues_identity(character: char) -> bool {
    !character.is_whitespace()
        && !matches!(
            character,
            '.' | ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '`'
        )
}

/// Removes the losses charged from index `from` on that name `sketch`, a
/// marker sketch that does not join the model.
fn forget_projection_notes(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    from: usize,
    sketch: &SketchId,
) {
    let charged = losses.split_off(from.min(losses.len()));
    losses.extend(
        charged
            .into_iter()
            .filter(|loss| !names_sketch(&loss.message, sketch.as_str())),
    );
}

/// The closed profiles of a marker sketch's `projected` entities. A curve in
/// `outside_profile`, read from a curve record of state `0`, joins no
/// profile. When the curves that `record_read` names close more profiles
/// alone than together with the curves of the other marker readings, the
/// profiles are theirs.
fn marker_sketch_profiles(
    projected: &[SketchEntity],
    record_read: impl Fn(&SketchEntityId) -> bool,
    outside_profile: &HashSet<SketchEntityId>,
) -> Vec<Vec<SketchEntityUse>> {
    let curves = projected
        .iter()
        .filter(|entity| !outside_profile.contains(entity.id()))
        .collect::<Vec<_>>();
    let closed = closed_marker_profiles(&curves);
    let read = curves
        .iter()
        .copied()
        .filter(|entity| record_read(entity.id()))
        .collect::<Vec<_>>();
    let read = closed_marker_profiles(&read);
    if read.len() > closed.len() {
        read
    } else {
        closed
    }
}

/// The key of a sketch assembled from the instances of a block sequence,
/// after the `#` of its identifier. Such a sketch lies in the plane the first
/// instance establishes. Any other sketch that holds block copies is the
/// owning profile's own sketch.
pub(crate) const BLOCK_PROFILE_SKETCH_KEY: &str = "block-profile:";

#[derive(Clone, Copy)]
struct SketchBlockAssemblyFrame {
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
}

struct SketchBlockInstancePlacement {
    feature_id: String,
    block_source: u32,
    transform: Transform,
}

struct AssembledSketchBlockProfile {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
}

struct SketchBlockProfileInput<'a> {
    sketch_id: &'a SketchId,
    native_profile: &'a crate::records::Feature,
    native_ref: &'a str,
    configuration: Option<&'a str>,
    block_sketches: &'a HashMap<u32, SketchId>,
    instances: &'a [SketchBlockInstancePlacement],
    sketches: &'a [Sketch],
    sketch_entities: &'a [SketchEntity],
}

/// Resolve a profile feature that owns a reusable sketch-block sequence.
///
/// A block definition stores geometry in its reusable local sketch coordinates.
/// An instance placement maps those coordinates into the owning profile plane;
/// the definition's own sketch frame is not applied a second time. This keeps
/// the assembled geometry planar when the reusable definition frame is a
/// source-local construction frame rather than the consuming profile plane.
pub(crate) fn project_sketch_block_profiles(
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let metadata = histories
        .iter()
        .map(|history| crate::history::classify::HistoryMetadata::new(&history.features))
        .collect::<Vec<_>>();
    let node_positions = NodePositions::new(nodes);
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        for (history, metadata) in histories.iter().zip(&metadata) {
            let mut objects = Vec::new();
            for (ordinal, feature) in history.features.iter().enumerate() {
                if let Some(name) = names.of(feature) {
                    if !metadata.contains(feature) {
                        objects.push((name.offset, feature, ordinal));
                    }
                }
            }
            objects.sort_unstable_by(
                |(left_offset, _, left_ordinal), (right_offset, _, right_ordinal)| {
                    (left_offset, left_ordinal).cmp(&(right_offset, right_ordinal))
                },
            );

            for (profile_position, (_, native_profile, _)) in objects.iter().enumerate() {
                if !super::component_paths::is_profile_feature_object(native_profile) {
                    continue;
                }
                let explicit_children = native_profile
                    .properties
                    .get("DissectableChildren")
                    .map(|value| dissectable_child_sources(value));
                if explicit_children.as_ref().is_some_and(Option::is_none) {
                    continue;
                }
                let end = objects
                    .iter()
                    .enumerate()
                    .skip(profile_position + 1)
                    .find(|(_, (_, feature, _))| !is_sketch_block_object(feature))
                    .map_or(objects.len(), |(index, _)| index);
                let intervening = &objects[profile_position + 1..end];
                if !super::component_paths::profile_owns_intervening_sketch_blocks(
                    native_profile,
                    intervening.iter().map(|(_, feature, _)| *feature),
                ) {
                    continue;
                }
                let inferred_children = if explicit_children.is_none() {
                    let mut children = HashSet::new();
                    for (_, feature, _) in intervening.iter().filter(|(_, feature, _)| {
                        native_object_class(feature.input_class.as_deref().unwrap_or_default())
                            == NativeClassKind::SketchBlockDefinition
                    }) {
                        if let Some(source) = feature.source_value() {
                            children.insert(source);
                        }
                    }
                    (!children.is_empty()).then_some(children)
                } else {
                    None
                };
                let Some(children) = explicit_children.flatten().or(inferred_children) else {
                    continue;
                };
                let Some(profile_index) = node_positions.first(native_profile.id.as_str()) else {
                    continue;
                };
                let own_host = nodes[profile_index].sketch().cloned();
                if own_host.is_none() && !nodes[profile_index].is_unbound_sketch() {
                    continue;
                }

                let mut block_sketches = HashMap::<u32, SketchId>::new();
                let mut block_feature_ids = HashMap::<u32, String>::new();
                let mut definitions_complete = true;
                for (_, native_definition, _) in intervening.iter().filter(|(_, feature, _)| {
                    native_object_class(feature.input_class.as_deref().unwrap_or_default())
                        == NativeClassKind::SketchBlockDefinition
                }) {
                    let Some(source) = native_definition
                        .source_value()
                        .filter(|source| children.contains(source))
                    else {
                        definitions_complete = false;
                        break;
                    };
                    let Some(definition_index) =
                        node_positions.first(native_definition.id.as_str())
                    else {
                        definitions_complete = false;
                        break;
                    };
                    let Role::Block(Some(sketch_id)) = &nodes[definition_index].role else {
                        definitions_complete = false;
                        break;
                    };
                    let Some(sketch) = sketches.iter().find(|sketch| sketch.id == *sketch_id)
                    else {
                        definitions_complete = false;
                        break;
                    };
                    if sketch.native_ref.as_deref() != Some(lane.id.as_str()) {
                        definitions_complete = false;
                        break;
                    }
                    block_sketches.insert(source, sketch_id.clone());
                    block_feature_ids
                        .insert(source, nodes[definition_index].id.as_str().to_owned());
                }
                if !definitions_complete || block_sketches.len() != children.len() {
                    continue;
                }

                let mut instances = Vec::new();
                let mut instances_complete = true;
                for (_, native_instance, _) in intervening.iter().filter(|(_, feature, _)| {
                    native_object_class(feature.input_class.as_deref().unwrap_or_default())
                        == NativeClassKind::SketchBlockInstance
                }) {
                    let Some(instance_index) = node_positions.first(native_instance.id.as_str())
                    else {
                        instances_complete = false;
                        break;
                    };
                    let Role::Instance {
                        block: Some((block_source_number, block)),
                        placement: Some(transform),
                        ..
                    } = &nodes[instance_index].role
                    else {
                        instances_complete = false;
                        break;
                    };
                    let block_source_number = *block_source_number;
                    if !block_sketches.contains_key(&block_source_number)
                        || block_feature_ids
                            .get(&block_source_number)
                            .map(String::as_str)
                            != Some(block.as_str())
                    {
                        instances_complete = false;
                        break;
                    }
                    instances.push(SketchBlockInstancePlacement {
                        feature_id: nodes[instance_index].id.as_str().to_owned(),
                        block_source: block_source_number,
                        transform: *transform,
                    });
                }
                if !instances_complete || instances.is_empty() {
                    continue;
                }

                if let Some(host) = own_host {
                    let copies = assemble_sketch_block_copies(
                        &SketchBlockProfileInput {
                            sketch_id: &host,
                            native_profile,
                            native_ref: &lane.id,
                            configuration: lane.configuration.as_deref(),
                            block_sketches: &block_sketches,
                            instances: &instances,
                            sketches,
                            sketch_entities,
                        },
                        true,
                    );
                    if let Some(copies) = copies {
                        add_sketch_block_copies_to_host(&host, copies, sketches, sketch_entities);
                    }
                    continue;
                }
                let lane_key = lane
                    .id
                    .rsplit_once('#')
                    .map_or(lane.id.as_str(), |(_, key)| key);
                let sketch_text = format!(
                    "sldprt:model:sketch#{BLOCK_PROFILE_SKETCH_KEY}{lane_key}:{}",
                    native_profile.ordinal
                );
                let Ok(sketch_id) = SketchId::mint(sketch_text) else {
                    continue;
                };
                let Some(assembled) = assemble_sketch_block_profile(&SketchBlockProfileInput {
                    sketch_id: &sketch_id,
                    native_profile,
                    native_ref: &lane.id,
                    configuration: lane.configuration.as_deref(),
                    block_sketches: &block_sketches,
                    instances: &instances,
                    sketches,
                    sketch_entities,
                }) else {
                    continue;
                };
                if !sketches.iter().any(|sketch| sketch.id == sketch_id) {
                    sketch_entities.extend(assembled.entities);
                    sketches.push(assembled.sketch);
                }
                nodes[profile_index].role = Role::Sketch(Some(sketch_id));
            }
        }
    }
}

fn dissectable_child_sources(value: &str) -> Option<HashSet<u32>> {
    let mut values = HashSet::new();
    for part in value.split(',') {
        let Ok(source) = part.trim().parse::<u32>() else {
            return None;
        };
        values.insert(source);
    }
    (!values.is_empty() && !values.contains(&0) && values.len() == value.split(',').count())
        .then_some(values)
}

fn is_sketch_block_object(feature: &crate::records::Feature) -> bool {
    matches!(
        native_object_class(feature.input_class.as_deref().unwrap_or_default()),
        NativeClassKind::SketchBlockDefinition | NativeClassKind::SketchBlockInstance
    )
}

/// The transformed copies of every definition entity for every instance of a
/// block sequence, and the profile chains those copies complete.
struct SketchBlockCopies {
    frame: SketchBlockAssemblyFrame,
    entities: Vec<SketchEntity>,
    profiles: Vec<Vec<SketchEntityUse>>,
}

fn assemble_sketch_block_profile(
    input: &SketchBlockProfileInput<'_>,
) -> Option<AssembledSketchBlockProfile> {
    let copies = assemble_sketch_block_copies(input, false)?;
    if copies.profiles.is_empty() {
        return None;
    }
    let placement = SketchPlacement::try_resolved(
        copies.frame.origin,
        copies.frame.normal,
        copies.frame.u_axis,
    )
    .ok()?;
    let Ok(profiles) = crate::design_read::sketches::SketchProfiles::try_from(copies.profiles)
    else {
        return None;
    };
    Some(AssembledSketchBlockProfile {
        sketch: Sketch {
            id: input.sketch_id.clone(),
            name: Some(input.native_profile.name.clone()),
            configuration: input.configuration.map(str::to_owned),
            placement,
            profiles,
            native_ref: Some(input.native_ref.to_owned()),
        },
        entities: copies.entities,
    })
}

/// Add the copies of a block sequence to the sketch the owning profile
/// already has. Copies already present are not added again.
fn add_sketch_block_copies_to_host(
    host: &SketchId,
    copies: SketchBlockCopies,
    sketches: &mut [Sketch],
    sketch_entities: &mut Vec<SketchEntity>,
) {
    let Some(first) = copies.entities.first() else {
        return;
    };
    if sketch_entities
        .iter()
        .any(|entity| entity.id() == first.id())
    {
        return;
    }
    let Some(sketch) = sketches.iter_mut().find(|sketch| sketch.id == *host) else {
        return;
    };
    let mut chains = sketch.profiles.as_slice().to_vec();
    chains.extend(copies.profiles);
    let Ok(profiles) = crate::design_read::sketches::SketchProfiles::try_from(chains) else {
        return;
    };
    sketch.profiles = profiles;
    sketch_entities.extend(copies.entities);
}

/// Transform every definition entity of every instance into the plane of the
/// owning sketch. With `host_local` the placements are already coordinates of
/// the owning sketch; otherwise the first instance establishes the plane.
fn assemble_sketch_block_copies(
    input: &SketchBlockProfileInput<'_>,
    host_local: bool,
) -> Option<SketchBlockCopies> {
    let (placement, rotations) = sketch_block_assembly_frame(input.instances, host_local)?;
    let mut assembled_profiles = Vec::new();
    let mut assembled_entities = Vec::new();
    for (instance, rotation) in input.instances.iter().zip(rotations) {
        let source_sketch_id = input.block_sketches.get(&instance.block_source)?;
        let source_sketch = input
            .sketches
            .iter()
            .find(|sketch| sketch.id == *source_sketch_id)?;
        let mut source_entities = Vec::new();
        for entity in input.sketch_entities {
            if entity.sketch == source_sketch.id {
                source_entities.push(entity);
            }
        }
        let mut entity_ids = HashMap::new();
        let mut without_neutral_geometry = HashSet::new();
        for entity in &source_entities {
            if matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Native { .. }
            ) {
                without_neutral_geometry.insert(entity.id());
                continue;
            }
            let id_text = format!(
                "sldprt:model:sketch-entity#{}:instance:{}:entity:{}",
                id_key(input.sketch_id.as_str()),
                id_key(&instance.feature_id),
                id_key(entity.id().as_str())
            );
            let Ok(id) = SketchEntityId::mint(id_text) else {
                return None;
            };
            entity_ids.insert(entity.id(), id);
        }
        for source_entity in &source_entities {
            if without_neutral_geometry.contains(source_entity.id()) {
                continue;
            }
            let id = entity_ids.get(source_entity.id())?;
            let geometry = transform_sketch_block_geometry(
                &source_entity.geometry,
                instance.transform,
                placement,
                rotation,
            )?;
            let mut entity = SketchEntity::new(id.clone(), input.sketch_id.clone(), geometry)
                .with_construction(source_entity.construction)
                .with_projection_instance(Some(instance.feature_id.clone()))
                .with_native_ref(source_entity.native_ref.clone())
                .with_geometry_ref(source_entity.geometry_ref.clone())
                .with_endpoint_refs(source_entity.endpoint_refs.clone())
                .with_center_ref(source_entity.center_ref.clone());
            if source_entity.construction_read() {
                entity.read_construction(source_entity.construction);
            }
            assembled_entities.push(entity);
        }
        let recovered_profiles = if source_sketch.profiles.is_empty() {
            Some(closed_marker_profiles_allowing_shared_endpoints(
                &source_entities,
            ))
        } else {
            None
        };
        let source_profiles = recovered_profiles
            .as_deref()
            .unwrap_or(source_sketch.profiles.as_slice());
        for profile in source_profiles {
            if profile
                .iter()
                .any(|use_| without_neutral_geometry.contains(&use_.entity))
            {
                continue;
            }
            let mut assembled_profile = Vec::new();
            for use_ in profile {
                let id = entity_ids.get(&use_.entity)?;
                assembled_profile.push(SketchEntityUse {
                    entity: id.clone(),
                    reversed: use_.reversed,
                });
            }
            assembled_profiles.push(assembled_profile);
        }
    }
    Some(SketchBlockCopies {
        frame: placement,
        entities: assembled_entities,
        profiles: assembled_profiles,
    })
}

fn id_key(id: &str) -> &str {
    id.rsplit_once('#').map_or(id, |(_, key)| key)
}

fn sketch_block_scale(transform: Transform) -> Option<f64> {
    let mut rows = transform.affine_rows();
    let scale = rows[0][0].hypot(rows[1][0]).hypot(rows[2][0]);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    for row in &mut rows {
        for value in &mut row[..3] {
            *value /= scale;
        }
    }
    Transform::affine(rows)?.is_proper_rigid().then_some(scale)
}

fn sketch_block_assembly_frame(
    instances: &[SketchBlockInstancePlacement],
    host_local: bool,
) -> Option<(SketchBlockAssemblyFrame, Vec<f64>)> {
    const TOLERANCE: f64 = 1.0e-8;
    let first = instances.first().map(|instance| instance.transform)?;
    sketch_block_scale(first)?;
    let (frame, v_axis) = if host_local {
        (
            SketchBlockAssemblyFrame {
                origin: Point3::new(0.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
                u_axis: Vector3::new(1.0, 0.0, 0.0),
            },
            Vector3::new(0.0, 1.0, 0.0),
        )
    } else {
        (|| {
            let origin = first.apply_point(Point3::new(0.0, 0.0, 0.0))?.get();
            let u_axis = first.apply_vector(Vector3::new(1.0, 0.0, 0.0))?.unit()?;
            let first_v = first.apply_vector(Vector3::new(0.0, 1.0, 0.0))?.unit()?;
            let normal = u_axis.cross(first_v).unit()?;
            let v_axis = normal.cross(u_axis).unit()?;
            Some((
                SketchBlockAssemblyFrame {
                    origin,
                    normal,
                    u_axis,
                },
                v_axis,
            ))
        })()?
    };
    let SketchBlockAssemblyFrame {
        origin,
        normal,
        u_axis,
    } = frame;
    let mut rotations = Vec::new();
    for instance in instances {
        let placement = instance.transform;
        sketch_block_scale(placement)?;
        let rotation = (|| {
            let instance_origin = placement.apply_point(Point3::new(0.0, 0.0, 0.0))?.get();
            let origin_delta = instance_origin.vector_from(origin);
            if origin_delta.dot(normal).abs()
                > TOLERANCE * (1.0 + origin.distance(Point3::new(0.0, 0.0, 0.0)))
            {
                return None;
            }
            let instance_u = placement
                .apply_vector(Vector3::new(1.0, 0.0, 0.0))?
                .unit()?;
            let instance_v = placement
                .apply_vector(Vector3::new(0.0, 1.0, 0.0))?
                .unit()?;
            if instance_u.cross(instance_v).dot(normal) < 1.0 - TOLERANCE {
                return None;
            }
            let projected_u = Point2::new(instance_u.dot(u_axis), instance_u.dot(v_axis));
            let projected_v = Point2::new(instance_v.dot(u_axis), instance_v.dot(v_axis));
            if (projected_u.u * projected_u.u + projected_u.v * projected_u.v - 1.0).abs()
                > TOLERANCE
                || (projected_v.u * projected_v.u + projected_v.v * projected_v.v - 1.0).abs()
                    > TOLERANCE
                || (projected_u.u * projected_v.v - projected_u.v * projected_v.u - 1.0).abs()
                    > TOLERANCE
            {
                return None;
            }
            Some(projected_u.v.atan2(projected_u.u))
        })()?;
        rotations.push(rotation);
    }
    Some((frame, rotations))
}

fn transform_sketch_block_geometry(
    geometry: &SketchGeometry,
    transform: Transform,
    frame: SketchBlockAssemblyFrame,
    rotation: f64,
) -> Option<SketchGeometry> {
    let scale = sketch_block_scale(transform)?;
    let length = |value: cadmpeg_ir::scalar::PositiveLength| {
        cadmpeg_ir::scalar::PositiveLength::new(value.get() * scale)
    };
    let point =
        |value| transform_sketch_block_point(value, transform, frame).and_then(FinitePoint2::new);
    let angle = |value: Angle| Angle::new(value.get() + rotation);
    SketchGeometry::from_parts(match geometry.definition() {
        SketchGeometryDefinition::Point { position } => SketchGeometryDefinition::Point {
            position: point(position.get())?,
        },
        SketchGeometryDefinition::Line { start, end } => SketchGeometryDefinition::Line {
            start: point(start.get())?,
            end: point(end.get())?,
        },
        SketchGeometryDefinition::Circle { center, radius } => SketchGeometryDefinition::Circle {
            center: point(center.get())?,
            radius: length(*radius)?,
        },
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => SketchGeometryDefinition::Arc {
            center: point(center.get())?,
            radius: length(*radius)?,
            start_angle: angle(*start_angle)?,
            end_angle: angle(*end_angle)?,
        },
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => SketchGeometryDefinition::Ellipse {
            center: point(center.get())?,
            major_angle: angle(*major_angle)?,
            radii: EllipseRadii {
                major_radius: length(radii.major())?,
                minor_radius: length(radii.minor())?,
            },
            bounds: match bounds {
                Some([start, end]) => Some([angle(*start)?, angle(*end)?]),
                None => None,
            },
        },
        SketchGeometryDefinition::Nurbs { curve } => {
            let mut copied = curve.clone();
            copied
                .try_map_control_points_in_place(|pole| point(pole.get()).ok_or(()))
                .ok()?;
            SketchGeometryDefinition::Nurbs { curve: copied }
        }
        SketchGeometryDefinition::Native { .. } => return None,
    })
    .ok()
}

fn transform_sketch_block_point(
    point: Point2,
    transform: Transform,
    frame: SketchBlockAssemblyFrame,
) -> Option<Point2> {
    const TOLERANCE: f64 = 1.0e-8;
    let transformed = transform.apply_point(Point3::new(point.u, point.v, 0.0))?;
    let delta = transformed.vector_from(frame.origin);
    (delta.dot(frame.normal).abs()
        <= TOLERANCE * (1.0 + frame.origin.distance(Point3::new(0.0, 0.0, 0.0))))
    .then(|| {
        Point2::new(
            delta.dot(frame.u_axis),
            delta.dot(frame.normal.cross(frame.u_axis)),
        )
    })
}

#[cfg(test)]
fn project_detached_legacy_config_sketches(
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    native_features: &crate::records::HistoryFeatures<'_>,
    lanes: &[FeatureInputLane],
    feature_frames: &HashMap<String, SupportFrame>,
    plane_bindings: &mut PlaneBindings,
) {
    project_detached_legacy_config_sketches_with_cache(
        nodes,
        sketches,
        sketch_entities,
        native_features,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext::default(),
        },
        feature_frames,
        plane_bindings,
    );
}

fn project_detached_legacy_config_sketches_with_cache(
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    native_features: &crate::records::HistoryFeatures<'_>,
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
    feature_frames: &HashMap<String, SupportFrame>,
    plane_bindings: &mut PlaneBindings,
) {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = 1.0e-8;
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;

    for lane in lanes
        .iter()
        .filter(|lane| is_supplemental_config_lane(lane))
    {
        let cached = cache.and_then(|cache| cache.get(lane));
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let detached_frame = {
            let mut frames = lane
                .sketch_entities
                .iter()
                .filter_map(|marker| marker.feature_ref.as_deref())
                .filter_map(|feature| feature_frames.get(feature).copied())
                .collect::<Vec<_>>();
            frames.sort_unstable_by(|left, right| {
                reference_plane_frame_key(&left.frame).cmp(&reference_plane_frame_key(&right.frame))
            });
            frames.dedup_by(|duplicate, kept| duplicate.frame == kept.frame);
            let [frame] = frames.as_slice() else {
                continue;
            };
            // A feature with no frame of its own takes the lane's only frame.
            SupportFrame {
                binding: PlaneBinding::LaneFrame,
                ..*frame
            }
        };
        let owned_markers_by_feature;
        let markers_by_feature = if let Some(cached) = cached {
            cached.markers_by_feature()
        } else {
            owned_markers_by_feature = markers_by_owner(&lane.sketch_entities);
            &owned_markers_by_feature
        };
        for node in nodes.iter_mut() {
            'feature_edit: {
                let native_ref = node.native_ref.as_str();
                if !node.is_unbound_sketch() {
                    break 'feature_edit;
                }
                let Some(native_feature) = native_features.get(native_ref) else {
                    break 'feature_edit;
                };
                let Some(markers) = markers_by_feature.get(native_ref) else {
                    break 'feature_edit;
                };
                let SupportFrame {
                    frame: (origin, normal, u_axis),
                    binding,
                } = feature_frames
                    .get(native_ref)
                    .copied()
                    .unwrap_or(detached_frame);
                let Ok(sketch_id) = SketchId::mint(format!(
                    "sldprt:model:sketch#{LEGACY_CONFIG_SKETCH_KIND}:{lane_key}:{}",
                    native_feature.ordinal
                )) else {
                    break 'feature_edit;
                };
                let sketch = Sketch {
                    id: sketch_id,
                    name: Some(native_feature.name.clone()),
                    configuration: lane.configuration.clone(),
                    placement: match crate::design_read::sketches::SketchPlacement::try_resolved(
                        origin, normal, u_axis,
                    ) {
                        Ok(placement) => placement,
                        Err(_) => break 'feature_edit,
                    },
                    profiles: crate::design_read::sketches::SketchProfiles::default(),
                    native_ref: Some(lane.id.clone()),
                };
                let transform = MarkerTransform::identity();
                let project = |coordinates: [f64; 2]| {
                    let native = quantize(
                        Point2::new(coordinates[0] * NATIVE_TO_IR, coordinates[1] * NATIVE_TO_IR),
                        QUANTUM,
                    );
                    let point = transform.apply(native)?;
                    Some(Point2::new(
                        f64_from_i64(point.0)? * QUANTUM,
                        f64_from_i64(point.1)? * QUANTUM,
                    ))
                };

                let projected =
                    match legacy_config_hex_sketch(native_feature, &sketch, markers, &project) {
                        Some(projected) => Some(projected),
                        None => legacy_config_collinear_sketch(
                            lane,
                            native_feature,
                            &sketch,
                            markers,
                            &project,
                        ),
                    };
                let Some((sketch, mut entities)) = projected else {
                    break 'feature_edit;
                };
                if entities.iter().any(|entity| {
                    matches!(
                        entity.geometry.definition(),
                        SketchGeometryDefinition::Native { .. }
                    )
                }) {
                    break 'feature_edit;
                }
                let sketch_id = sketch.id.clone();
                sketch_entities.append(&mut entities);
                sketches.push(sketch);
                plane_bindings.record(&sketch_id, binding);
                node.role = Role::Sketch(Some(sketch_id));
            }
        }
    }
}

fn legacy_config_hex_sketch(
    native_feature: &crate::records::Feature,
    sketch: &Sketch,
    markers: &[&SketchInputEntity],
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<(Sketch, Vec<SketchEntity>)> {
    let mut curves = markers
        .iter()
        .copied()
        .filter(|marker| {
            marker.coordinates_m.is_none() && marker.kind() == SketchInputKind::LineOrCircle
        })
        .collect::<Vec<_>>();
    curves.sort_unstable_by_key(|left| left.offset());
    let prepared = (|| {
        let unique_object = |object_index: u32| {
            let mut candidates = markers.iter().copied().filter(|marker| {
                marker.object_index() == Some(object_index) && marker.coordinates_m.is_some()
            });
            let candidate = candidates.next()?;
            candidates.next().is_none().then_some(candidate)
        };
        let vertices = [
            unique_object(9)?,
            unique_object(10)?,
            unique_object(11)?,
            unique_object(12)?,
            unique_object(13)?,
            unique_object(14)?,
        ];
        let origin = unique_object(3).or_else(|| {
            let mut candidates = markers.iter().copied().filter(|marker| {
                marker.object_index().is_none()
                    && marker.coordinates_m.is_some_and(|coordinates| {
                        same_dimension_length(coordinates[0], 0.0)
                            && same_dimension_length(coordinates[1], 0.0)
                    })
            });
            let candidate = candidates.next()?;
            candidates.next().is_none().then_some(candidate)
        })?;
        let horizontal = [unique_object(4)?, unique_object(5)?];
        let vertical = [unique_object(7)?, unique_object(8)?];
        let circle = unique_object(15)?;
        let circle_radial = unique_object(17)?;
        let construction_radial = unique_object(16)?;
        let [horizontal_curve, vertical_curve, construction_circle, line0, line1, line2, line3, line4, line5] =
            curves.as_slice()
        else {
            return None;
        };
        if [horizontal_curve, vertical_curve, construction_circle]
            .iter()
            .any(|marker| marker.offset() >= line0.offset())
            || vertices
                .windows(2)
                .any(|pair| pair[0].offset() >= pair[1].offset())
        {
            return None;
        }
        let point = |marker: &SketchInputEntity| project(marker.coordinates_m?.get());
        let center = point(circle)?;
        let circle_radius = {
            let radial = point(circle_radial)?;
            (radial.u - center.u).hypot(radial.v - center.v)
        };
        let construction_center = point(origin)?;
        let construction_radius = {
            let radial = point(construction_radial)?;
            (radial.u - construction_center.u).hypot(radial.v - construction_center.v)
        };
        if !circle_radius.is_finite()
            || circle_radius <= SKETCH_POINT_TOLERANCE
            || !construction_radius.is_finite()
            || construction_radius <= SKETCH_POINT_TOLERANCE
        {
            return None;
        }
        Some((
            vertices,
            origin,
            horizontal,
            vertical,
            circle,
            circle_radial,
            construction_radial,
            [
                *horizontal_curve,
                *vertical_curve,
                *construction_circle,
                *line0,
                *line1,
                *line2,
                *line3,
                *line4,
                *line5,
            ],
            center,
            construction_center,
            circle_radius,
            construction_radius,
        ))
    })();
    let (
        vertices,
        origin,
        horizontal,
        vertical,
        circle,
        circle_radial,
        construction_radial,
        [horizontal_curve, vertical_curve, construction_circle, line0, line1, line2, line3, line4, line5],
        center,
        construction_center,
        circle_radius,
        construction_radius,
    ) = prepared?;
    let point = |marker: &SketchInputEntity| project(marker.coordinates_m?.get());
    let sketch_key = sketch
        .id
        .as_str()
        .rsplit_once('#')
        .map_or(sketch.id.as_str(), |(_, key)| key);
    let entity_id = |kind: &str, index: usize| {
        SketchEntityId::mint(format!(
            "sldprt:model:sketch-entity#legacy-config:{sketch_key}:{}:{kind}:{index}",
            native_feature.ordinal,
        ))
        .ok()
    };
    let mut entities = Vec::new();
    for (index, (curve, endpoints)) in [(horizontal_curve, horizontal), (vertical_curve, vertical)]
        .into_iter()
        .enumerate()
    {
        let geometry = (|| {
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: point(endpoints[0])?,
                end: point(endpoints[1])?,
            })
            .ok()
        })()?;
        let id = entity_id("axis", index)?;
        let entity = profile_entity(
            id,
            &sketch.id,
            geometry,
            Some(curve.id()),
            Some([endpoints[0].id(), endpoints[1].id()]),
        )
        .with_construction(true);
        entities.push(entity);
    }
    for (index, center, radius, curve, endpoints, construction) in [
        (
            0,
            center,
            circle_radius,
            circle,
            [circle, circle_radial],
            false,
        ),
        (
            1,
            construction_center,
            construction_radius,
            construction_circle,
            [origin, construction_radial],
            true,
        ),
    ] {
        let geometry = (|| {
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center,
                radius: Length::new(radius)?,
            })
            .ok()
        })()?;
        let id = entity_id("circle", index)?;
        let mut entity = profile_entity(
            id,
            &sketch.id,
            geometry,
            Some(curve.id()),
            Some([endpoints[0].id(), endpoints[1].id()]),
        );
        if construction {
            entity = entity.with_construction(true);
        }
        entities.push(entity);
    }
    let mut outer_profile = Vec::new();
    for (index, curve) in [line0, line1, line2, line3, line4, line5]
        .into_iter()
        .enumerate()
    {
        let start = vertices[index];
        let end = vertices[(index + 1) % vertices.len()];
        let id = entity_id("profile", index)?;
        outer_profile.push(SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        });
        let geometry = (|| {
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: point(start)?,
                end: point(end)?,
            })
            .ok()
        })()?;
        let entity = profile_entity(
            id,
            &sketch.id,
            geometry,
            Some(curve.id()),
            Some([start.id(), end.id()]),
        );
        entities.push(entity);
    }
    let mut copied = sketch.clone();
    let circle_id = entity_id("circle", 0)?;
    let circle_profile = vec![SketchEntityUse {
        entity: circle_id,
        reversed: false,
    }];
    let profiles = vec![outer_profile, circle_profile];
    let Ok(profiles) = profiles.try_into() else {
        return None;
    };
    copied.profiles = profiles;
    Some((copied, entities))
}

fn legacy_config_collinear_sketch(
    lane: &FeatureInputLane,
    native_feature: &crate::records::Feature,
    sketch: &Sketch,
    markers: &[&SketchInputEntity],
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<(Sketch, Vec<SketchEntity>)> {
    let mut curves = markers
        .iter()
        .copied()
        .filter(|marker| {
            marker.coordinates_m.is_none() && marker.kind() == SketchInputKind::LineOrCircle
        })
        .collect::<Vec<_>>();
    curves.sort_unstable_by_key(|left| left.offset());
    let prepared = (|| {
        let [negative_curve, first_curve, second_curve, third_curve] = curves.as_slice() else {
            return None;
        };
        let negative_offset = usize::try_from(negative_curve.offset()).ok()?;
        if lane
            .native_payload
            .get(negative_offset + 56..negative_offset + 58)
            != Some(&[0x1e, 0x00])
            || lane
                .native_payload
                .get(negative_offset + 66..negative_offset + 74)
                != Some(&0.0f64.to_le_bytes())
        {
            return None;
        }
        let negative_u = View::f64_le_at(&lane.native_payload, negative_offset + 58)?;
        if !negative_u.is_finite() || negative_u >= 0.0 {
            return None;
        }
        Some((
            negative_u,
            [*negative_curve, *first_curve, *second_curve, *third_curve],
        ))
    })();
    let (negative_u, line_curves) = prepared?;
    let mut chain = markers
        .iter()
        .copied()
        .filter(|marker| matches!(marker.object_index(), Some(18 | 19 | 21)))
        .filter_map(|marker| Some((marker, marker.coordinates_m?.get())))
        .enumerate()
        .map(|(ordinal, (marker, point))| (marker, point, ordinal))
        .collect::<Vec<_>>();
    let origin = markers
        .iter()
        .copied()
        .filter(|marker| marker.object_index().is_none())
        .filter_map(|marker| Some((marker, marker.coordinates_m?.get())))
        .min_by_key(|(marker, _)| marker.offset())?;
    let ordinal = chain.len();
    chain.push((origin.0, origin.1, ordinal));
    chain.sort_unstable_by(|left, right| {
        left.1[0]
            .total_cmp(&right.1[0])
            .then_with(|| left.2.cmp(&right.2))
    });
    chain.dedup_by(|left, right| {
        same_dimension_length(left.1[0], right.1[0]) && same_dimension_length(left.1[1], right.1[1])
    });
    if chain.len() != 4
        || chain.iter().any(|(_, coordinates, _)| {
            !same_dimension_length(coordinates[1], origin.1[1]) || coordinates[0] < 0.0
        })
    {
        return None;
    }
    let negative = [negative_u, origin.1[1]];
    let sketch_key = sketch
        .id
        .as_str()
        .rsplit_once('#')
        .map_or(sketch.id.as_str(), |(_, key)| key);
    let entity_id = |kind: &str, index: usize| {
        SketchEntityId::mint(format!(
            "sldprt:model:sketch-entity#legacy-config:{sketch_key}:{}:{kind}:{index}",
            native_feature.ordinal,
        ))
        .ok()
    };
    let segments = [
        (negative, origin.1),
        (chain[0].1, chain[1].1),
        (chain[1].1, chain[2].1),
        (chain[2].1, chain[3].1),
    ];
    let mut entities = Vec::new();
    for (index, (curve, (start, end))) in line_curves.into_iter().zip(segments).enumerate() {
        let id = entity_id("line", index)?;
        let geometry = (|| {
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: project(start)?,
                end: project(end)?,
            })
            .ok()
        })()?;
        let entity = profile_entity(id, &sketch.id, geometry, Some(curve.id()), None);
        entities.push(entity);
    }
    let mut points = markers
        .iter()
        .copied()
        .filter_map(|marker| Some((Some(marker), marker.coordinates_m?.get())))
        .chain(std::iter::once((None, negative)))
        .enumerate()
        .map(|(ordinal, (marker, point))| (marker, point, ordinal))
        .collect::<Vec<_>>();
    points.sort_unstable_by(|left, right| {
        left.1[0]
            .total_cmp(&right.1[0])
            .then_with(|| left.1[1].total_cmp(&right.1[1]))
            .then_with(|| left.2.cmp(&right.2))
    });
    points.dedup_by(|left, right| {
        same_dimension_length(left.1[0], right.1[0]) && same_dimension_length(left.1[1], right.1[1])
    });
    for (index, (marker, coordinates, _)) in points.into_iter().enumerate() {
        let id = entity_id("point", index)?;
        let geometry = (|| {
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: project(coordinates)?,
            })
            .ok()
        })()?;
        let entity = profile_entity(
            id,
            &sketch.id,
            geometry,
            marker.map(SketchInputEntity::id),
            None,
        );
        entities.push(entity);
    }
    Some((sketch.clone(), entities))
}

#[cfg(test)]
mod detached_legacy_sketch_tests {
    use super::super::bindings::bind_detached_legacy_sketch_objects;
    use super::{
        add_sketch_block_copies_to_host, assemble_sketch_block_copies,
        assemble_sketch_block_profile, compact_linear_dimensions, legacy_config_collinear_sketch,
        legacy_config_hex_sketch, project_marker_backed_sketches, HeldMarkerGeometry,
        MarkerSketchEntities, SketchBlockCopies, SketchBlockInstancePlacement,
        SketchBlockProfileInput, SortedOffsets, TerminalRelationCarriers,
    };
    use crate::design_read::nodes::{Node, Role};
    use crate::design_read::sketches::Sketch;
    use crate::design_read::sketches::SketchEntity;
    use crate::design_read::sketches::SketchEntityUse;
    use crate::design_read::sketches::SketchGeometry;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::design_read::sketches::SketchPlacement;
    use crate::layout::current_terminal_relation_carrier as terminal;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureSource;
    use crate::records::ObjectId;
    use crate::records::SketchInputEntity;
    use crate::records::SketchInputKind;
    use crate::records::{
        Feature, FeatureHistory, FeatureInputClass, FeatureInputRelationFamily,
        FeatureInputRelationInstance,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeMap;
    use std::collections::HashMap;
    use std::collections::HashSet;

    fn feature() -> Feature {
        Feature {
            id: "feature".into(),
            parent: "history".into(),
            xml_tag: "Sketch".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(30),
            ordinal: 30,
            name: "profile".into(),
            kind: "ProfileFeature".into(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn sketch_node(id: &str, name: &str, native: &str) -> Node {
        Node {
            id: cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar"),
            name: Some(name.into()),
            suppressed: false,
            native_ref: native.into(),
            role: Role::Sketch(None),
            references: Vec::new(),
            repeats: None,
        }
    }

    fn sketch() -> Sketch {
        Sketch {
            id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
            name: Some("profile".into()),
            configuration: None,
            placement: crate::design_read::sketches::SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: Some("lane".into()),
        }
    }

    #[test]
    fn block_assembly_accepts_uniform_scale_and_rejects_shear() {
        let scaled = Transform::affine([
            [0.0, -2.0, 0.0, 0.0],
            [2.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 2.0, 0.0],
        ])
        .unwrap();
        assert_eq!(super::sketch_block_scale(scaled), Some(2.0));
        let instances = [super::SketchBlockInstancePlacement {
            feature_id: "synthetic:instance#scaled".to_owned(),
            block_source: 1,
            transform: scaled,
        }];
        assert!(super::sketch_block_assembly_frame(&instances, false).is_some());
        let shear = Transform::affine([
            [1.0, 1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        assert!(super::sketch_block_scale(shear).is_none());
    }

    #[test]
    fn sketch_profile_binding_binds_named_sketch() {
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature()],
        };
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: vec![0; 32].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(30),
                value: "profile".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let feature = Node {
            id: cadmpeg_ir::design::ids::FeatureId::mint("synthetic:test:id#profile-feature")
                .unwrap(),
            name: None,
            suppressed: false,
            native_ref: "feature".into(),
            role: Role::Sketch(None),
            references: Vec::new(),
            repeats: None,
        };
        let sketch = sketch();
        let mut builder = cadmpeg_ir::AnnotationBuilder::new();
        let stream =
            cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:profile"));
        builder.note(&sketch.id, &stream, 1, Some("profile"));
        let annotations = builder.build();
        let mut admitted = [feature.clone()];
        super::bind_sketch_profiles(
            &mut admitted,
            super::SketchArenas {
                sketches: &mut vec![sketch.clone()],
                sketch_entities: &mut Vec::new(),
                sketch_constraints: &mut Vec::new(),
                annotations: &mut annotations.clone(),
            },
            &[],
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            &super::ExactProfiles::default(),
        );
        assert!(matches!(&admitted[0].role, Role::Sketch(Some(id)) if id == &sketch.id));
    }

    #[test]
    fn tied_object_names_bind_the_sketch_to_the_later_history_feature() {
        let natives = ["feature-a", "feature-b"].map(|id| Feature {
            id: id.into(),
            ..feature()
        });
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: natives.to_vec(),
        };
        let lane = FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: vec![0; 32].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(30),
                value: "profile".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let neutral = natives.each_ref().map(|native| Node {
            id: cadmpeg_ir::design::ids::FeatureId::mint(format!(
                "synthetic:test:id#{}",
                native.id
            ))
            .unwrap(),
            name: None,
            suppressed: false,
            native_ref: native.id.clone(),
            role: Role::Sketch(None),
            references: Vec::new(),
            repeats: None,
        });
        let sketch = sketch();
        let mut builder = cadmpeg_ir::AnnotationBuilder::new();
        let stream =
            cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:profile"));
        builder.note(&sketch.id, &stream, 1, Some("profile"));
        let annotations = builder.build();
        for _ in 0..32 {
            let mut admitted = neutral.clone();
            super::bind_sketch_profiles(
                &mut admitted,
                super::SketchArenas {
                    sketches: &mut vec![sketch.clone()],
                    sketch_entities: &mut Vec::new(),
                    sketch_constraints: &mut Vec::new(),
                    annotations: &mut annotations.clone(),
                },
                &[],
                std::slice::from_ref(&history),
                std::slice::from_ref(&lane),
                &super::ExactProfiles::default(),
            );
            assert!(matches!(&admitted[0].role, Role::Sketch(None)));
            assert!(matches!(&admitted[1].role, Role::Sketch(Some(id)) if id == &sketch.id));
        }
    }

    pub(super) fn compact_profile_projection_fixture() -> (
        FeatureHistory,
        FeatureInputLane,
        crate::design_read::nodes::Node,
    ) {
        use crate::layout::constructed_reference_plane_matrix_frame;
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature()],
        };
        let mut payload = vec![0; constructed_reference_plane_matrix_frame::LEN];
        payload[constructed_reference_plane_matrix_frame::NORMAL + 16
            ..constructed_reference_plane_matrix_frame::NORMAL + 24]
            .copy_from_slice(&1.0f64.to_le_bytes());
        payload[constructed_reference_plane_matrix_frame::FRAME_MARKER] = 1;
        for (index, value) in [1.0f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
            .into_iter()
            .enumerate()
        {
            let offset = constructed_reference_plane_matrix_frame::BASIS_MATRIX + index * 8;
            payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        payload.extend(4u16.to_le_bytes());
        for address in [3u32, 2, 1, 4] {
            payload.extend(address.to_le_bytes());
        }
        payload.extend(1u32.to_le_bytes());
        payload.extend(0u16.to_le_bytes());
        payload.extend(6u32.to_le_bytes());
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
        payload.extend(5u32.to_le_bytes());
        payload.extend(5u32.to_le_bytes());
        payload.extend([0xff, 0xfe, 0xff, 0, 0, 0]);
        payload.extend([0xff; 4]);
        let lane = FeatureInputLane {
            id: "lane#1".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: "lane#1".into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(30),
                value: "profile".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: [[0.0, 0.0], [0.001, 0.0], [0.001, 0.001], [0.0, 0.001]]
                .into_iter()
                .enumerate()
                .map(|(index, point)| {
                    marker(
                        u32::try_from(index).unwrap(),
                        None,
                        SketchInputKind::Point,
                        Some(point),
                    )
                })
                .collect(),
        };
        let feature = crate::design_read::nodes::Node {
            id: cadmpeg_ir::design::ids::FeatureId::mint("synthetic:test:id#profile-feature")
                .unwrap(),
            name: None,
            suppressed: false,
            native_ref: "feature".into(),
            role: crate::design_read::nodes::Role::Sketch(None),
            references: Vec::new(),
            repeats: None,
        };
        (history, lane, feature)
    }

    #[test]
    fn compact_profile_projection_binds_rectangle() {
        let (history, lane, feature) = compact_profile_projection_fixture();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (service, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &lane.native_payload,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let mut sketches = Vec::new();
        let mut entities = Vec::new();
        let mut losses = Vec::new();
        let mut admitted = [feature.clone()];
        super::project_compact_sketch_profiles(
            &service,
            &mut admitted,
            &mut sketches,
            &mut entities,
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            &mut losses,
        )
        .unwrap();
        assert_eq!(sketches.len(), 1);
        assert_eq!(sketches[0].profiles.len(), 1);
        assert_eq!(sketches[0].profiles[0].len(), 4);
        assert_eq!(entities.len(), 4);
        assert!(losses.is_empty());
        assert!(
            matches!(&admitted[0].role, crate::design_read::nodes::Role::Sketch(Some(id)) if id == &sketches[0].id)
        );
    }

    #[test]
    fn picture_object_does_not_end_the_sketch_geometry_interval() {
        let (mut history, mut lane, feature) = compact_profile_projection_fixture();
        let mut picture = history.features[0].clone();
        picture.id = "picture".into();
        picture.name = "picture".into();
        picture.source_id = FeatureSource::from_value(31);
        picture.input_class = Some("moSketchBitmap_c".into());
        history.features.push(picture);
        let mut name = lane.names[0].clone();
        name.id = "picture-name".into();
        name.value = "picture".into();
        name.object_id = ObjectId::from_value(31);
        name.offset = 1;
        lane.names.push(name);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (service, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &lane.native_payload,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let mut sketches = Vec::new();
        let mut entities = Vec::new();
        let mut losses = Vec::new();
        let mut admitted = [feature.clone()];
        super::project_compact_sketch_profiles(
            &service,
            &mut admitted,
            &mut sketches,
            &mut entities,
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            &mut losses,
        )
        .unwrap();
        assert_eq!(sketches.len(), 1);
        assert_eq!(sketches[0].profiles.len(), 1);
        assert_eq!(sketches[0].profiles[0].len(), 4);
        assert_eq!(entities.len(), 4);
        assert!(losses.is_empty());
        assert!(
            matches!(&admitted[0].role, crate::design_read::nodes::Role::Sketch(Some(id)) if id == &sketches[0].id)
        );
    }

    #[test]
    fn tied_object_names_give_the_compact_interval_to_the_later_history_feature() {
        let (mut history, lane, feature) = compact_profile_projection_fixture();
        let earlier = crate::records::Feature {
            id: "feature-earlier".into(),
            ..history.features[0].clone()
        };
        history.features.insert(0, earlier);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (service, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &lane.native_payload,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        for _ in 0..32 {
            let mut sketches = Vec::new();
            let mut entities = Vec::new();
            let mut losses = Vec::new();
            let mut admitted = [feature.clone()];
            super::project_compact_sketch_profiles(
                &service,
                &mut admitted,
                &mut sketches,
                &mut entities,
                std::slice::from_ref(&history),
                std::slice::from_ref(&lane),
                &mut losses,
            )
            .unwrap();
            assert_eq!(sketches.len(), 1);
            assert_eq!(entities.len(), 4);
            assert!(
                matches!(&admitted[0].role, crate::design_read::nodes::Role::Sketch(Some(id)) if id == &sketches[0].id)
            );
        }
    }

    fn marker(
        ordinal: u32,
        object_index: Option<u32>,
        kind: SketchInputKind,
        coordinates_m: Option<[f64; 2]>,
    ) -> SketchInputEntity {
        {
            let marker_id: String = format!("marker-{ordinal}");
            let marker_parent: String = "sldprt:feature-input:config-objects#1".into();
            let mut constructed_marker = crate::records::SketchInputEntity::new(
                marker_id,
                marker_parent,
                ordinal,
                u64::from(ordinal) * 100,
                kind,
            );
            constructed_marker.feature_ref = Some("feature".into());
            constructed_marker = constructed_marker.with_test_identity(object_index, None);
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m =
                coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            constructed_marker.links = None;
            constructed_marker
        }
    }

    fn current_terminal_relation_payload() -> Vec<u8> {
        const CLASS_MARKER: &[u8] = &[0xff, 0xff, 0x01, 0x00];
        const CLASS: &[u8] = b"sgCircleDim";
        let mut payload = vec![0; terminal::LEN];
        payload[terminal::MARKER..terminal::MARKER + super::super::SKETCH_MARKER.len()]
            .copy_from_slice(super::super::SKETCH_MARKER);
        payload[terminal::NATIVE_KIND..terminal::NATIVE_KIND + 4]
            .copy_from_slice(&2u32.to_le_bytes());
        payload[terminal::GEOMETRY_LOCUS..terminal::GEOMETRY_LOCUS + 4]
            .copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
        payload[terminal::ROLE..terminal::ROLE + 2].copy_from_slice(&1u16.to_le_bytes());
        payload[terminal::STATE..terminal::STATE + 2].copy_from_slice(&1u16.to_le_bytes());
        payload[terminal::SELECTOR..terminal::SELECTOR + 8]
            .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
        payload[terminal::STATE_VALUE..terminal::STATE_VALUE + 8]
            .copy_from_slice(&1.0f64.to_le_bytes());
        payload[terminal::TERMINAL_HEADER..terminal::TERMINAL_HEADER + 4]
            .copy_from_slice(&[1, 0, 1, 0]);
        payload[terminal::ENDPOINT_SELECTOR..terminal::ENDPOINT_SELECTOR + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        payload[terminal::SIGNED_SELECTOR..terminal::SIGNED_SELECTOR + 8]
            .copy_from_slice(&(-1.0f64).to_le_bytes());
        payload[terminal::TERMINAL_SELECTOR..terminal::TERMINAL_SELECTOR + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        for relative in
            (terminal::REFERENCE_SENTINELS..terminal::REFERENCE_SENTINELS + 16).step_by(4)
        {
            payload[relative..relative + 4].copy_from_slice(&(-2i32).to_le_bytes());
        }
        payload[terminal::TERMINAL_TAG..terminal::TERMINAL_TAG + 2]
            .copy_from_slice(&3u16.to_le_bytes());
        let class_offset = payload.len();
        payload.resize(class_offset + 6 + CLASS.len(), 0);
        payload[class_offset..class_offset + CLASS_MARKER.len()].copy_from_slice(CLASS_MARKER);
        payload[class_offset + 4..class_offset + 6]
            .copy_from_slice(&u16::try_from(CLASS.len()).unwrap().to_le_bytes());
        payload[class_offset + 6..class_offset + 6 + CLASS.len()].copy_from_slice(CLASS);
        payload
    }

    #[test]
    fn terminal_relation_display_carrier_requires_same_feature_and_class() {
        let lane_id = "lane";
        let feature_id = "feature";
        let class_id = "class";
        let mut carrier = marker(0, None, SketchInputKind::LineOrCircle, None);
        carrier = carrier.with_test_position(carrier.ordinal(), 0);
        let lane = FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: current_terminal_relation_payload().into(),
            classes: vec![FeatureInputClass {
                id: class_id.into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: cadmpeg_core::decode::u64_from_index(terminal::LEN),
                name: "sgCircleDim".into(),
            }],
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: vec![FeatureInputRelationInstance {
                id: "relation".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 200,
                family: FeatureInputRelationFamily::CircleDiameter,
                class_ref: class_id.into(),
                feature_ref: feature_id.into(),
                scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                    vec!["sldprt:test:scalar#unselected-1".into()],
                    None,
                    None,
                )
                .unwrap(),
                operands: Vec::new(),
            }],
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };

        assert!(TerminalRelationCarriers::new(&lane).carries(&carrier));

        let mut wrong_feature = lane.relation_instances[0].clone();
        wrong_feature.feature_ref = "other-feature".into();
        let mut wrong_feature_lane = lane.clone();
        wrong_feature_lane.relation_instances = vec![wrong_feature];
        assert!(!TerminalRelationCarriers::new(&wrong_feature_lane).carries(&carrier));

        let mut wrong_class = lane.relation_instances[0].clone();
        wrong_class.class_ref = "other-class".into();
        let mut wrong_class_lane = lane.clone();
        wrong_class_lane.relation_instances = vec![wrong_class];
        assert!(!TerminalRelationCarriers::new(&wrong_class_lane).carries(&carrier));

        let mut shadowed_class = lane.classes[0].clone();
        shadowed_class.id = "earlier-class".into();
        let mut shadowed_class_lane = lane;
        shadowed_class_lane.classes.insert(0, shadowed_class);
        assert!(!TerminalRelationCarriers::new(&shadowed_class_lane).carries(&carrier));
    }

    fn xorshift(state: &mut u64, bound: u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state % bound
    }

    #[test]
    fn sorted_offset_spans_match_the_linear_scans() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..500 {
            let offsets = (0..xorshift(&mut state, 8))
                .map(|_| xorshift(&mut state, 12))
                .collect::<Vec<_>>();
            let sorted = SortedOffsets::new(offsets.iter().copied());
            for start in 0..14 {
                for end in 0..14 {
                    let mut within = offsets
                        .iter()
                        .copied()
                        .filter(|offset| *offset >= start && *offset < end)
                        .collect::<Vec<_>>();
                    within.sort_unstable();
                    assert_eq!(sorted.within(start, end), within.as_slice());
                    assert_eq!(
                        sorted.any_strictly_between(start, end),
                        offsets
                            .iter()
                            .any(|offset| *offset > start && *offset < end)
                    );
                }
            }
        }
    }

    #[test]
    fn indexed_linear_dimensions_match_the_per_feature_scan() {
        const NATIVE_TO_IR: f64 = 1000.0;
        let families = [
            FeatureInputRelationFamily::CircleDiameter,
            FeatureInputRelationFamily::LineLineDistance,
            FeatureInputRelationFamily::PointPointDistance,
            FeatureInputRelationFamily::Angle,
        ];
        let feature_ids = ["feature-a", "feature-b", "feature-c"];
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        for _ in 0..200 {
            let scalars = (0..xorshift(&mut state, 6))
                .map(|ordinal| crate::records::FeatureInputScalar {
                    id: format!("scalar-{}", xorshift(&mut state, 4)),
                    parent: "lane".into(),
                    feature_ref: None,
                    ordinal: u32::try_from(ordinal).unwrap(),
                    offset: ordinal,
                    object_id: Some(0),
                    name: "name".into(),
                    value: Some(
                        cadmpeg_ir::scalar::FiniteReal::new(
                            f64::from(u32::try_from(ordinal).unwrap()) + 0.5,
                        )
                        .unwrap(),
                    ),
                    role: crate::records::FeatureInputScalarRole::Driving,
                    operands: Vec::new(),
                    archive_class: None,
                    archive_object_id: None,
                })
                .collect::<Vec<_>>();
            let relation_instances = (0..xorshift(&mut state, 8))
                .map(|ordinal| {
                    let scalar = format!("scalar-{}", xorshift(&mut state, 5));
                    let parameter = (xorshift(&mut state, 3) != 0).then(|| scalar.clone());
                    FeatureInputRelationInstance {
                        id: format!("relation-{ordinal}"),
                        parent: "lane".into(),
                        ordinal: u32::try_from(ordinal).unwrap(),
                        offset: ordinal,
                        family: families[usize::try_from(xorshift(&mut state, 4)).unwrap()],
                        class_ref: "class".into(),
                        feature_ref: feature_ids[usize::try_from(xorshift(&mut state, 3)).unwrap()]
                            .into(),
                        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                            vec![scalar],
                            parameter,
                            None,
                        )
                        .unwrap(),
                        operands: Vec::new(),
                    }
                })
                .collect::<Vec<_>>();
            let lane = FeatureInputLane {
                id: "lane".into(),
                configuration: None,
                native_payload: Vec::new().into(),
                classes: Vec::new(),
                names: Vec::new(),
                scalars,
                relation_bindings: Vec::new(),
                relation_instances,
                body_selections: Vec::new(),
                edge_selections: Vec::new(),
                surface_selections: Vec::new(),
                generated_surface_identities: Vec::new(),
                references: Vec::new(),
                sketch_entities: Vec::new(),
            };
            let indexed = compact_linear_dimensions(&lane, NATIVE_TO_IR);
            for feature_id in feature_ids {
                let scanned = lane
                    .relation_instances
                    .iter()
                    .filter(|relation| relation.feature_ref == feature_id)
                    .filter(|relation| {
                        !matches!(
                            relation.family,
                            FeatureInputRelationFamily::Angle
                                | FeatureInputRelationFamily::CircleDiameter
                        )
                    })
                    .filter_map(|relation| relation.parameter_scalar_ref())
                    .filter_map(|scalar| lane.scalars.iter().find(|record| record.id == scalar))
                    .filter_map(|scalar| scalar.value.map(|value| value.get() * NATIVE_TO_IR))
                    .collect::<Vec<_>>();
                assert_eq!(
                    indexed.get(feature_id).map_or(&[][..], Vec::as_slice),
                    scanned.as_slice()
                );
            }
        }
    }

    #[test]
    fn detached_object_without_legacy_dimension_handle_binds_to_unique_sketch() {
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature()],
        };
        let mut detached = marker(1, Some(1), SketchInputKind::Point, Some([1.0, 2.0]));
        detached.feature_ref = None;
        detached = detached.with_test_position(detached.ordinal(), 100);
        let mut lane = FeatureInputLane {
            id: "sldprt:feature-input:config-objects#1".into(),
            configuration: None,
            native_payload: vec![0; 512].into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![detached],
        };

        bind_detached_legacy_sketch_objects(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            std::slice::from_ref(&history),
            &HashSet::new(),
            &mut lane,
        )
        .unwrap();

        assert_eq!(
            lane.sketch_entities[0].feature_ref.as_deref(),
            Some("feature")
        );
    }

    #[test]
    fn empty_named_sketch_is_projected_without_geometry_markers() {
        let mut native_feature = feature();
        native_feature.kind = "Sketch".into();
        native_feature.input_class = Some("moProfileFeature_c".into());
        native_feature.name = "empty".into();
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![native_feature],
        };
        let lane_id = "sldprt:feature-input:resolved-features#1";
        let lane = FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: vec![0; 64].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 8,
                object_id: ObjectId::from_value(30),
                value: "empty".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let expected_sketch = SketchId::mint("sldprt:model:sketch#markers:1:30").unwrap();
        let neutral_feature = sketch_node("synthetic:test:id#neutral", "empty", "feature");
        let mut features = vec![neutral_feature];
        let mut sketches = Vec::new();
        let mut sketch_entities = Vec::new();

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");
        project_marker_backed_sketches(
            &ctx,
            &mut features,
            &mut sketches,
            MarkerSketchEntities {
                projected: &mut sketch_entities,
                held: &mut HeldMarkerGeometry::default(),
                texts: &mut Vec::new(),
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &[history],
                lanes: &[lane],
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut Vec::new(),
        )
        .expect("marker profile projection fits service policy");

        assert_eq!(sketches.len(), 1);
        assert_eq!(sketches[0].id, expected_sketch);
        assert_eq!(
            sketches[0].profiles.as_slice(),
            Vec::<Vec<SketchEntityUse>>::new()
        );
        assert_eq!(sketches[0].placement, SketchPlacement::Unresolved {});
        assert!(sketch_entities.is_empty());
        assert!(matches!(
            &features[0].role,
            Role::Sketch(Some(sketch)) if sketch == &expected_sketch
        ));
    }

    #[test]
    fn a_walked_text_is_placed_in_the_marker_sketch_whose_object_holds_it() {
        use super::{project_marker_backed_sketches_with_cache, ExactProfiles};
        use crate::carchive::reader::{
            GlyphOutline, TextSize, WalkedCharFormat, WalkedCharacter, WalkedText,
        };
        use crate::design_read::sketches::SketchTextSize;

        let mut native_feature = feature();
        native_feature.kind = "Sketch".into();
        native_feature.input_class = Some("moProfileFeature_c".into());
        native_feature.name = "label".into();
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![native_feature],
        };
        let lane_id = "sldprt:feature-input:resolved-features#1";
        let lane = FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: vec![0; 64].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 8,
                object_id: ObjectId::from_value(30),
                value: "label".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        // A closed triangle of lines, which one character owns.
        let triangle = std::sync::Arc::new(GlyphOutline {
            loop_segment_counts: vec![3],
            segment_kinds: vec![1; 3],
            segment_point_counts: vec![2; 3],
            points: [
                [0.0, 0.0],
                [0.001, 0.0],
                [0.001, 0.0],
                [0.0, 0.001],
                [0.0, 0.001],
                [0.0, 0.0],
            ]
            .map(|[x, y]| [x, y, 0.0])
            .to_vec(),
        });
        let walked = |at, size, on_path| WalkedText {
            outline: std::sync::Arc::clone(&triangle),
            characters: vec![WalkedCharacter {
                position: [0.0; 3],
                loops: 1,
                normal: [0.0, 1.0, 0.0],
            }],
            at,
            content: "Label A".to_owned(),
            position: [0.01, -0.02, 0.0],
            format: Some(WalkedCharFormat {
                outline: std::sync::Arc::default(),
                at: 0,
                font: "Font A".to_owned(),
                size,
            }),
            on_path,
        };
        let mut exact = ExactProfiles::default();
        exact.texts.insert(
            lane_id.to_owned(),
            vec![
                // Before the sketch's object: no sketch holds it.
                walked(4, TextSize::CapHeight(0.004), false),
                walked(20, TextSize::CapHeight(0.004), false),
                walked(30, TextSize::Points(0), true),
                walked(40, TextSize::CapHeight(-2.0), false),
            ],
        );
        let neutral_feature = sketch_node("synthetic:test:id#neutral", "label", "feature");
        let mut features = vec![neutral_feature];
        let mut sketches = Vec::new();
        let mut texts = Vec::new();
        let mut losses = Vec::new();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");
        project_marker_backed_sketches_with_cache(
            super::super::lane_cache::CachedLaneContext {
                exact: Some(&exact),
                ..Default::default()
            },
            &ctx,
            &mut features,
            &mut sketches,
            MarkerSketchEntities {
                projected: &mut Vec::new(),
                held: &mut HeldMarkerGeometry::default(),
                texts: &mut texts,
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &[history],
                lanes: &[lane],
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut losses,
        )
        .expect("marker profile projection fits service policy");

        let sketch = SketchId::mint("sldprt:model:sketch#markers:1:30").unwrap();
        assert_eq!(sketches.len(), 1);
        assert_eq!(sketches[0].id, sketch);
        let id = |at: usize| format!("sldprt:model:sketch-entity#markers:1:text:{at}");
        let [placed, on_path, unread] = texts.as_slice() else {
            panic!("three placed texts: {texts:#?}")
        };
        assert_eq!(placed.id.as_str(), id(20));
        assert_eq!(placed.sketch, sketch);
        assert_eq!(placed.content, "Label A");
        assert_eq!(placed.anchor, Some(Point2::new(10.0, -20.0)));
        let Some((font, SketchTextSize::CapHeight(height))) = &placed.format else {
            panic!("a font and cap height: {:?}", placed.format)
        };
        assert_eq!(font, "Font A");
        assert!((height.get() - 4.0).abs() < 1e-9);
        assert_eq!(on_path.id.as_str(), id(30));
        assert_eq!(on_path.anchor, None);
        // Only the text on a path places the outline that all of them store.
        assert_eq!(placed.outline, None);
        assert_eq!(on_path.outline.as_ref().map(Vec::len), Some(1));
        assert_eq!(unread.outline, None);
        assert!(matches!(on_path.format, Some((_, SketchTextSize::Unread))));
        assert_eq!(unread.id.as_str(), id(40));
        assert!(matches!(unread.format, Some((_, SketchTextSize::Unread))));
        let dropped = losses
            .iter()
            .filter(|loss| loss.code == crate::loss::SldprtLossCode::SketchTextDropped.kind())
            .collect::<Vec<_>>();
        let [dropped] = dropped.as_slice() else {
            panic!("one dropped-text loss: {losses:#?}")
        };
        assert!(dropped.message.contains(&id(4)), "{}", dropped.message);
        assert!(!dropped.message.contains(&id(20)), "{}", dropped.message);
    }

    #[test]
    fn unbound_marker_keeps_empty_sketch_unresolved() {
        let mut native_feature = feature();
        native_feature.kind = "Sketch".into();
        native_feature.input_class = Some("moProfileFeature_c".into());
        native_feature.name = "empty".into();
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![native_feature],
        };
        let lane_id = "sldprt:feature-input:resolved-features#1";
        let mut unbound = marker(0, Some(1), SketchInputKind::Point, Some([0.0, 0.0]));
        unbound.feature_ref = None;
        unbound = unbound.with_test_position(unbound.ordinal(), 20);
        let lane = FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: vec![0; 64].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 8,
                object_id: ObjectId::from_value(30),
                value: "empty".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![unbound],
        };
        let neutral_feature = sketch_node("synthetic:test:id#neutral", "empty", "feature");
        let mut features = vec![neutral_feature];
        let mut sketches = Vec::new();
        let mut sketch_entities = Vec::new();

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");
        project_marker_backed_sketches(
            &ctx,
            &mut features,
            &mut sketches,
            MarkerSketchEntities {
                projected: &mut sketch_entities,
                held: &mut HeldMarkerGeometry::default(),
                texts: &mut Vec::new(),
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &[history],
                lanes: &[lane],
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut Vec::new(),
        )
        .expect("marker profile projection fits service policy");

        assert!(sketches.is_empty());
        assert!(matches!(&features[0].role, Role::Sketch(None)));
    }

    #[test]
    fn tied_object_names_give_the_marker_interval_to_the_later_history_feature() {
        let mut native_feature = feature();
        native_feature.kind = "Sketch".into();
        native_feature.input_class = Some("moProfileFeature_c".into());
        native_feature.name = "point".into();
        let earlier = crate::records::Feature {
            id: "feature-earlier".into(),
            ..native_feature.clone()
        };
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![earlier, native_feature],
        };
        let lane_id = "sldprt:feature-input:resolved-features#1";
        let point = marker(0, Some(1), SketchInputKind::Point, Some([0.0, 0.0]));
        let point = point.with_test_position(point.ordinal(), 20);
        let lane = FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: vec![0; 64].into(),
            classes: Vec::new(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 8,
                object_id: ObjectId::from_value(30),
                value: "point".into(),
            }],
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![point],
        };
        let neutral_feature = sketch_node("synthetic:test:id#neutral", "point", "feature");
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");
        for _ in 0..32 {
            let mut features = vec![neutral_feature.clone()];
            let mut sketches = Vec::new();
            let mut sketch_entities = Vec::new();
            project_marker_backed_sketches(
                &ctx,
                &mut features,
                &mut sketches,
                MarkerSketchEntities {
                    projected: &mut sketch_entities,
                    held: &mut HeldMarkerGeometry::default(),
                    texts: &mut Vec::new(),
                },
                crate::resolved_features::profiles::MarkerSources {
                    histories: std::slice::from_ref(&history),
                    lanes: std::slice::from_ref(&lane),
                    solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
                },
                &mut Vec::new(),
            )
            .expect("marker profile projection fits service policy");

            assert_eq!(sketches.len(), 1);
            assert_eq!(sketch_entities.len(), 1);
        }
    }

    #[test]
    fn hex_profile_accepts_explicit_and_omitted_origin_indices() {
        for origin_index in [Some(3), None] {
            let mut markers = vec![
                marker(0, origin_index, SketchInputKind::Point, Some([0.0, 0.0])),
                marker(1, Some(4), SketchInputKind::Point, Some([-2.0, 0.0])),
                marker(2, Some(5), SketchInputKind::Point, Some([2.0, 0.0])),
                marker(3, Some(7), SketchInputKind::Point, Some([0.0, -2.0])),
                marker(4, Some(8), SketchInputKind::Point, Some([0.0, 2.0])),
            ];
            for (index, coordinates) in [
                [1.0, 0.0],
                [0.5, 0.866],
                [-0.5, 0.866],
                [-1.0, 0.0],
                [-0.5, -0.866],
                [0.5, -0.866],
            ]
            .into_iter()
            .enumerate()
            {
                markers.push(marker(
                    5 + u32::try_from(index).unwrap(),
                    Some(9 + u32::try_from(index).unwrap()),
                    SketchInputKind::Point,
                    Some(coordinates),
                ));
            }
            markers.extend([
                marker(11, Some(15), SketchInputKind::Arc, Some([0.0, 0.0])),
                marker(12, Some(16), SketchInputKind::Point, Some([1.5, 0.0])),
                marker(13, Some(17), SketchInputKind::Point, Some([0.5, 0.0])),
            ]);
            for ordinal in 14..23 {
                markers.push(marker(ordinal, None, SketchInputKind::LineOrCircle, None));
            }
            let refs = markers.iter().collect::<Vec<_>>();
            let (projected, entities) =
                legacy_config_hex_sketch(&feature(), &sketch(), &refs, &|coordinates| {
                    Some(Point2::new(coordinates[0], coordinates[1]))
                })
                .expect("exact hex grammar");

            assert_eq!(
                projected.profiles.iter().map(Vec::len).collect::<Vec<_>>(),
                [6, 1]
            );
            assert_eq!(entities.len(), 10);
            assert_eq!(
                entities.iter().filter(|entity| entity.construction).count(),
                3
            );
            assert_eq!(
                entities
                    .iter()
                    .filter(|entity| matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Line { .. }
                    ))
                    .count(),
                8
            );
            assert_eq!(
                entities
                    .iter()
                    .filter(|entity| matches!(
                        *entity.geometry.definition(),
                        SketchGeometryDefinition::Circle { .. }
                    ))
                    .count(),
                2
            );
        }
    }

    /// A supplemental configuration lane holding one collinear dimension
    /// sketch object of the feature `feature`.
    fn collinear_lane() -> FeatureInputLane {
        let mut payload = vec![0; 400];
        payload[56..58].copy_from_slice(&[0x1e, 0x00]);
        payload[58..66].copy_from_slice(&(-1.0f64).to_le_bytes());
        payload[66..74].copy_from_slice(&0.0f64.to_le_bytes());
        let mut markers = (0..4)
            .map(|ordinal| marker(ordinal, None, SketchInputKind::LineOrCircle, None))
            .collect::<Vec<_>>();
        markers.extend([
            marker(4, None, SketchInputKind::Point, Some([0.0, 0.0])),
            marker(5, Some(18), SketchInputKind::Point, Some([1.0, 0.0])),
            marker(6, Some(19), SketchInputKind::Point, Some([2.0, 0.0])),
            marker(7, Some(21), SketchInputKind::Point, Some([3.0, 0.0])),
        ]);
        for ordinal in 8..14 {
            markers.push(marker(
                ordinal,
                Some(ordinal + 20),
                SketchInputKind::Point,
                Some([f64::from(ordinal), 1.0]),
            ));
        }
        FeatureInputLane {
            id: "sldprt:feature-input:config-objects#1".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: markers,
        }
    }

    #[test]
    fn collinear_dimension_grammar_projects_four_lines_and_unique_points() {
        let lane = collinear_lane();
        let refs = lane.sketch_entities.iter().collect::<Vec<_>>();
        let (_, entities) =
            legacy_config_collinear_sketch(&lane, &feature(), &sketch(), &refs, &|coordinates| {
                Some(Point2::new(coordinates[0], coordinates[1]))
            })
            .expect("exact collinear grammar");

        assert_eq!(
            entities
                .iter()
                .filter(|entity| matches!(
                    *entity.geometry.definition(),
                    SketchGeometryDefinition::Line { .. }
                ))
                .count(),
            4
        );
        assert_eq!(
            entities
                .iter()
                .filter(|entity| matches!(
                    *entity.geometry.definition(),
                    SketchGeometryDefinition::Point { .. }
                ))
                .count(),
            11
        );
    }

    /// A legacy configuration sketch on the Top frame reads its marker pairs as
    /// Top sketch coordinates (`sldprt.md` §2, §3.3), whether the feature's
    /// principal Top record or a stored frame gives the frame.
    #[test]
    fn legacy_configuration_sketch_reads_markers_as_top_sketch_coordinates() {
        use super::super::compact_reference_planes::principal_sketch_frame;
        use super::super::transforms::sketch_frame_marker_transform;
        use super::SupportFrame;
        use super::{project_detached_legacy_config_sketches, PlaneBinding, PlaneBindings};
        use crate::classification::PrincipalPlane;

        let histories = [FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature()],
        }];
        let lanes = [collinear_lane()];
        for binding in [
            PlaneBinding::Principal(PrincipalPlane::Top),
            PlaneBinding::Stored,
        ] {
            let mut features = [sketch_node(
                "synthetic:test:id#legacy-profile",
                "profile",
                "feature",
            )];
            let frames = HashMap::from([(
                "feature".to_owned(),
                SupportFrame {
                    frame: principal_sketch_frame(PrincipalPlane::Top),
                    binding,
                },
            )]);
            let mut sketches = Vec::new();
            let mut entities = Vec::new();
            project_detached_legacy_config_sketches(
                &mut features,
                &mut sketches,
                &mut entities,
                &crate::records::HistoryFeatures::new(&histories),
                &lanes,
                &frames,
                &mut PlaneBindings::default(),
            );
            let [sketch] = sketches.as_slice() else {
                panic!("one legacy sketch: {sketches:?}");
            };
            let points = entities
                .iter()
                .filter_map(|entity| match *entity.geometry.definition() {
                    SketchGeometryDefinition::Point { position } => Some(position.get()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(points.contains(&Point2::new(8000.0, 1000.0)), "{points:?}");
            assert!(
                !points.contains(&Point2::new(8000.0, -1000.0)),
                "{points:?}"
            );
            let stored = crate::resolved_features::grid::quantize(Point2::new(8.0, 1.0), 1.0);
            assert_eq!(
                sketch_frame_marker_transform(sketch, 1.0)
                    .and_then(|transform| transform.apply(stored)),
                Some((8, 1))
            );
        }
    }

    #[test]
    fn marker_profile_projection_accepts_history_without_lanes() {
        let history = FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature()],
        };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (service, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        project_marker_backed_sketches(
            &service,
            &mut [],
            &mut Vec::new(),
            MarkerSketchEntities {
                projected: &mut Vec::new(),
                held: &mut HeldMarkerGeometry::default(),
                texts: &mut Vec::new(),
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &[history],
                lanes: &[],
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut Vec::new(),
        )
        .unwrap();
    }

    #[test]
    fn repeated_block_placements_keep_their_own_endpoints() {
        use crate::design_v11::tests::state_zero::{project_extrude, read_fixture};
        use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityDefinition, PlanarCurve};

        let (mut ir, mut read) = read_fixture(10.0);
        let mut source = sketch();
        let source_id = source.id.clone();
        let line = |key: &str, start, end, refs: [&str; 2]| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#{key}")).unwrap(),
                source_id.clone(),
                SketchGeometryDefinition::Line { start, end }
                    .try_into()
                    .unwrap(),
            )
            .with_endpoint_refs(
                refs.map(|key| format!("synthetic:test:record#{key}"))
                    .into(),
            )
        };
        let first = line(
            "first",
            Point2::new(0.0, 0.0),
            Point2::new(5.0, 0.0),
            ["left", "joint"],
        );
        let second = line(
            "second",
            Point2::new(5.0, 0.0),
            Point2::new(0.0, 5.0),
            ["joint", "top"],
        );
        let third = line(
            "third",
            Point2::new(0.0, 5.0),
            Point2::new(0.0, 0.0),
            ["top", "left"],
        );
        source.profiles = vec![[&first, &second, &third]
            .into_iter()
            .map(|line| SketchEntityUse {
                entity: line.id().clone(),
                reversed: false,
            })
            .collect()]
        .try_into()
        .unwrap();
        let offset = Transform::affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let instances = [
            SketchBlockInstancePlacement {
                feature_id: "synthetic:test:id#block-1".into(),
                block_source: 23,
                transform: Transform::identity(),
            },
            SketchBlockInstancePlacement {
                feature_id: "synthetic:test:id#block-2".into(),
                block_source: 23,
                transform: offset,
            },
        ];
        let assembled = assemble_sketch_block_profile(&SketchBlockProfileInput {
            sketch_id: &read.sketches[0].id,
            native_profile: &feature(),
            native_ref: "lane",
            configuration: None,
            block_sketches: &HashMap::from([(23, source_id)]),
            instances: &instances,
            sketches: &[source],
            sketch_entities: &[first, second, third],
        })
        .unwrap();
        assert!(assembled
            .entities
            .iter()
            .all(|entity| entity.native_ref.is_none()));
        read.sketches[0].profiles = assembled.sketch.profiles;
        read.sketch_entities = assembled.entities;
        read.sketch_constraints.clear();
        project_extrude(&mut ir, &read, &std::collections::HashSet::new());
        assert_eq!(ir.design.sketch_entities.len(), 12);
        for (instance, u) in read.sketch_entities.chunks_exact(3).zip([5.0, 15.0]) {
            let (first, second) = (instance[0].id(), instance[1].id());
            let point = ir
                .design
                .sketch_entities
                .iter()
                .find(|point| {
                    point
                        .roles
                        .iter()
                        .any(|role| &role.of == first && role.role == DefiningRole::End)
                })
                .expect("placed joint");
            assert!(
                matches!(&point.definition, EntityDefinition::Free(PlanarCurve::Point(at)) if at.u == u && at.v == 0.0)
            );
            assert_eq!(point.roles.len(), 2);
            assert!(point
                .roles
                .iter()
                .any(|role| &role.of == second && role.role == DefiningRole::Start));
        }
    }

    #[test]
    fn sketch_block_profile_assembly_preserves_nurbs_weights() {
        let source_id = SketchId::mint("synthetic:test:id#source-sketch").unwrap();
        let curve_id = SketchEntityId::mint("synthetic:test:id#source-curve").unwrap();
        let mut source = sketch();
        source.id = source_id.clone();
        source.profiles = vec![vec![SketchEntityUse {
            entity: curve_id.clone(),
            reversed: false,
        }]]
        .try_into()
        .unwrap();
        let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 2.0)],
            Some(vec![1.0, 2.0]),
            false,
        )
        .unwrap();
        let entities = [SketchEntity::new(
            curve_id,
            source_id.clone(),
            SketchGeometry::nurbs(curve),
        )];
        let instances = [
            SketchBlockInstancePlacement {
                feature_id: "synthetic:test:id#first".into(),
                block_source: 23,
                transform: Transform::identity(),
            },
            SketchBlockInstancePlacement {
                feature_id: "synthetic:test:id#second".into(),
                block_source: 23,
                transform: Transform::affine([
                    [0.0, -1.0, 0.0, 5.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .unwrap(),
            },
        ];
        let sources = HashMap::from([(23, source_id)]);
        let assembled_id = SketchId::mint("synthetic:test:id#assembled-sketch").unwrap();
        let native = feature();
        let sketches = [source];
        let assembled = assemble_sketch_block_profile(&SketchBlockProfileInput {
            sketch_id: &assembled_id,
            native_profile: &native,
            native_ref: "lane",
            configuration: None,
            block_sketches: &sources,
            instances: &instances,
            sketches: &sketches,
            sketch_entities: &entities,
        })
        .unwrap();
        assert_eq!(assembled.entities.len(), 2);
        let SketchGeometryDefinition::Nurbs { curve } = assembled.entities[1].geometry.definition()
        else {
            panic!("transformed curve");
        };
        assert_eq!(curve.degree(), 1);
        assert_eq!(curve.knots().as_slice(), &[0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            curve.pole_rows().raw_points(),
            [Point2::new(5.0, 0.0), Point2::new(3.0, 1.0)]
        );
        assert_eq!(curve.pole_rows().weights(), Some(vec![1.0, 2.0]));
        assert!(!curve.periodic());
    }

    #[test]
    fn sketch_block_profile_assembly_projects_each_instance_into_one_frame() {
        let block_sketch_id = SketchId::mint("synthetic:test:id#block-sketch").unwrap();
        let block_entity_id = SketchEntityId::mint("synthetic:test:id#block-circle").unwrap();
        let block_line_id = SketchEntityId::mint("synthetic:test:id#block-line").unwrap();
        let block_sketch = Sketch {
            id: block_sketch_id.clone(),
            name: Some("block".into()),
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::try_from(vec![vec![
                SketchEntityUse {
                    entity: block_entity_id.clone(),
                    reversed: false,
                },
            ]])
            .unwrap(),
            native_ref: Some("lane".into()),
        };
        let block_entities = vec![
            SketchEntity::new(
                block_entity_id,
                block_sketch_id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                    center: Point2::new(1.0, 2.0),
                    radius: Length::new(3.0).unwrap(),
                })
                .unwrap(),
            )
            .with_native_ref(Some("circle".into()))
            .with_center_ref(Some("center".into())),
            SketchEntity::new(
                block_line_id,
                block_sketch_id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            )
            .with_construction(true)
            .with_native_ref(Some("line".into())),
            SketchEntity::new(
                SketchEntityId::mint("synthetic:test:id#block-center").unwrap(),
                block_sketch_id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(1.0, 2.0),
                })
                .unwrap(),
            )
            .with_native_ref(Some("center".into())),
        ];
        let quarter_turn = Transform::affine([
            [0.0, -1.0, 0.0, 5.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("affine transform");
        let assembled_id = SketchId::mint("sldprt:model:sketch#block-profile:test").unwrap();
        let block_sketches = HashMap::from([(23, block_sketch_id)]);
        let instances = [
            SketchBlockInstancePlacement {
                feature_id: "sldprt:model:feature#instance-1".into(),
                block_source: 23,
                transform: Transform::identity(),
            },
            SketchBlockInstancePlacement {
                feature_id: "sldprt:model:feature#instance-2".into(),
                block_source: 23,
                transform: quarter_turn,
            },
        ];
        let assembled = assemble_sketch_block_profile(&SketchBlockProfileInput {
            sketch_id: &assembled_id,
            native_profile: &feature(),
            native_ref: "lane",
            configuration: Some("configuration"),
            block_sketches: &block_sketches,
            instances: &instances,
            sketches: &[block_sketch],
            sketch_entities: &block_entities,
        })
        .expect("rigid coplanar block placements assemble");

        assert_eq!(assembled.sketch.profiles.len(), 2);
        assert_eq!(assembled.entities.len(), 6);
        for instance in assembled.entities.chunks_exact(3) {
            assert_eq!(instance[0].native_ref.as_deref(), Some("circle"));
            assert_eq!(instance[1].native_ref.as_deref(), Some("line"));
            assert_eq!(instance[2].native_ref.as_deref(), Some("center"));
            assert_eq!(instance[0].center_ref, instance[2].native_ref);
        }
        assert_eq!(
            assembled.sketch.placement,
            SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0)
            )
            .unwrap()
        );
        let circles = assembled
            .entities
            .iter()
            .filter_map(|entity| match *entity.geometry.definition() {
                SketchGeometryDefinition::Circle { center, radius } => {
                    Some((center.get(), Length::from(radius)))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            circles,
            [
                (Point2::new(1.0, 2.0), Length::new(3.0).unwrap()),
                (Point2::new(3.0, 1.0), Length::new(3.0).unwrap()),
            ]
        );
        let lines = assembled
            .entities
            .iter()
            .filter_map(|entity| match *entity.geometry.definition() {
                SketchGeometryDefinition::Line { start, end } => Some((start.get(), end.get())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(lines[1], (Point2::new(5.0, 0.0), Point2::new(5.0, 1.0)));
    }

    #[test]
    fn sketch_block_copies_in_the_owning_sketch_keep_each_placement() {
        let block_sketch_id = SketchId::mint("synthetic:test:id#block-sketch").unwrap();
        let block_entity_id = SketchEntityId::mint("synthetic:test:id#block-circle").unwrap();
        let block_sketch = Sketch {
            id: block_sketch_id.clone(),
            profiles: crate::design_read::sketches::SketchProfiles::try_from(vec![vec![
                SketchEntityUse {
                    entity: block_entity_id.clone(),
                    reversed: false,
                },
            ]])
            .unwrap(),
            ..sketch()
        };
        let mut sketch_entities = vec![SketchEntity::new(
            block_entity_id,
            block_sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(1.0, 2.0),
                radius: Length::new(3.0).unwrap(),
            })
            .unwrap(),
        )];
        let quarter_turn = Transform::affine([
            [0.0, -1.0, 0.0, 5.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("affine transform");
        let host = sketch();
        let mut sketches = vec![host.clone(), block_sketch];
        let block_sketches = HashMap::from([(23, block_sketch_id)]);
        let instances = [SketchBlockInstancePlacement {
            feature_id: "sldprt:model:feature#instance".into(),
            block_source: 23,
            transform: quarter_turn,
        }];
        let copies_of = |sketches: &[Sketch], sketch_entities: &[SketchEntity], host_local| {
            assemble_sketch_block_copies(
                &SketchBlockProfileInput {
                    sketch_id: &host.id,
                    native_profile: &feature(),
                    native_ref: "lane",
                    configuration: None,
                    block_sketches: &block_sketches,
                    instances: &instances,
                    sketches,
                    sketch_entities,
                },
                host_local,
            )
        };
        let center = |copies: &SketchBlockCopies| match *copies.entities[0].geometry.definition() {
            SketchGeometryDefinition::Circle { center, .. } => center.get(),
            _ => panic!("the copy of a circle is a circle"),
        };
        let first_frame = copies_of(&sketches, &sketch_entities, false).expect("assembles");
        assert_eq!(center(&first_frame), Point2::new(1.0, 2.0));
        let local = copies_of(&sketches, &sketch_entities, true).expect("assembles");
        assert_eq!(center(&local), Point2::new(3.0, 1.0));
        assert_eq!(local.profiles.len(), 1);
        assert_eq!(
            local.entities[0].projection_instance(),
            Some("sldprt:model:feature#instance")
        );

        add_sketch_block_copies_to_host(&host.id, local, &mut sketches, &mut sketch_entities);
        assert_eq!(sketches[0].profiles.len(), 1);
        assert_eq!(sketch_entities.len(), 2);
        assert_eq!(sketch_entities[1].sketch, host.id);
        let again = copies_of(&sketches, &sketch_entities, true).expect("assembles");
        add_sketch_block_copies_to_host(&host.id, again, &mut sketches, &mut sketch_entities);
        assert_eq!(sketches[0].profiles.len(), 1);
        assert_eq!(sketch_entities.len(), 2);
    }
}

#[cfg(test)]
mod compact_cycle_tests;

#[cfg(test)]
mod exact_tests;

#[cfg(test)]
mod index_tests;

#[cfg(test)]
mod configuration_binding_tests;

#[cfg(test)]
mod record_profile_tests;

#[cfg(test)]
mod stream_reading_tests;

#[cfg(test)]
mod unread_marker_tests;

#[cfg(test)]
mod listed_curve_tests;

#[cfg(test)]
mod hole_scope_tests;
