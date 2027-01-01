//! Sketch profile projection from marker and compact records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly::is_supplemental_config_lane;
use super::bindings::history_metadata_ids;
use super::compact_reference_planes::CompactReferencePlaneIndex;
use super::compact_reference_planes::{PlaneBinding, PlaneBindings};
use super::curve_cells::{marker_locus, Locus};
use super::curves::{
    closed_marker_profiles, closed_marker_profiles_allowing_shared_endpoints,
    compact_bounded_curve_tangent, compact_legacy_rectangle_line_endpoints,
    compact_line_chain_addresses, compact_line_region_addresses,
    complete_ordered_compact_line_profile, current_compact_rectangle_line_endpoints,
    current_wide_rectangle_line_endpoints, indexed_rectangle_from_line_cycle,
    lane_sketch_plane_frames, legacy_extended_rectangle_diagonal_endpoint,
    legacy_extended_rectangle_line_endpoints, ordered_rectangle_corners,
    resolve_connected_marker_arcs, resolve_slot_marker_arcs, resolve_two_center_semicircle_profile,
    spline_ends, tangent_bounded_curve, unique_dimensioned_rectangle_markers, CompactLine,
};
use super::endpoints::{
    auxiliary_profile_record, compact_legacy_code_one_line_endpoint_indices,
    compact_legacy_curve_endpoint_indices, compact_legacy_profile_full_circle,
    compact_legacy_terminal_diameter_circle, compact_profile_full_circle, coordinate_circle_radius,
    coordinate_ellipse_axes, coordinate_roster_arc_center, current_compact_roster_selected_axis,
    current_indexed_arc_reverses_center_sweep, current_long_full_circle,
    extended_declared_inline_line_endpoints, extended_dimensioned_full_circle,
    extended_identity_inline_line_endpoints, extended_linked_inline_line_endpoints,
    extended_wide_construction_line_roster_indices, implicit_coordinate_roster_curve_endpoints,
    indexed_arc_uses_coordinate_center, indexed_full_circle, inferred_point_coordinates_by_index,
    legacy_compact_diameter_arc_center, legacy_coordinate_circle_radius,
    legacy_direct_compact_selected_axis_endpoint_indices, legacy_marker104_arc_center,
    legacy_profile_radial_circle, legacy_undetailed_profile_line, legacy_unlocated_geometry_handle,
    marker_is_selected_construction_line, marker_profile_curve_role, minor_arc_geometry,
    output_curve_endpoint_markers, packed_compact_legacy_curve_endpoint_indices,
    relation_reference_curve_record, terminal_relation_class_offset, unique_arc_center_marker,
    wide_coordinate_roster_full_circle,
};
use super::grid::{located, native_cell, native_millimetres, quantize, QUANTUM};
use super::holes::SupportFrame;
use super::markers::{
    compact_legacy_142_profile_curve_endpoints, inline_arc_coordinates,
    legacy_140_profile_point_variant_coordinates,
};
use super::projections::bind_circular_profile_by_dimension;
use super::reference_geometry::reference_plane_frame_key;
use super::relation_geometry::{declared_entity_handle_circular_marker, owned_relation_parameters};
use super::relation_loci::{is_circular_at, same_dimension_length};
use super::scalars::{FeatureObjectNames, FeatureObjects};
use super::sketch_lists::{
    construction_record, external_record, helper_record, listed_entity, point_coordinates,
    unchecked_record_conflict, ChordConflict, ChordTest, FramedCurve, ListedEntity,
    SketchRecordLists, CURVE_RECORD_NOT_LISTED,
};
use super::sketch_projection::is_profile_stream_sketch;
use super::stream_readings::{
    addition, is_revolve_profile, marker_reading, note_dropped_reading, EntityIndex, MarkerReading,
    SolidEdges, UnboundMarkerReading, UnboundReason,
};
use super::terminations::WalkedFace;
use super::transforms::{
    is_compact_sketch, sketch_frame_marker_transform, COMPACT_SKETCH_KIND,
    LEGACY_CONFIG_SKETCH_KIND, MARKER_SKETCH_KIND,
};
use super::typed_relations::{
    current_undetailed_bounded_curve_is_line, marker_curve_endpoint_markers,
};
use super::SKETCH_POINT_TOLERANCE;
use crate::carchive::reader::WalkedEntity;
use crate::carchive::Walk;
use crate::classification::FeatureInputRelationFamily;
use crate::classification::{native_object_class, NativeClassKind};
use crate::design_read::nodes::{Node, Profile, Role};
use crate::design_read::relations::SketchConstraint;
use crate::design_read::sketches::{
    EllipseRadii, Helper, ListRecord, Sketch, SketchEntity, SketchEntityUse, SketchGeometry,
    SketchGeometryDefinition, SketchGeometryKind, SketchPlacement, SketchProfiles, SketchTextSize,
};
use crate::history::project::sketch::{BlockInPlane, BlockPlane, BLOCK_PROFILE_SKETCH_KEY};
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind};
use crate::sole;
use crate::sole::sole;
use crate::stored::NATIVE_TO_IR;
use crate::word::{class_tag_at, short_class_index, CLASS_TAG_BIT};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, View};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::regions::linear_form::Side;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::scalar::{FiniteVector3, UnitVector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::index_from_u64;
use cadmpeg_core::decode::u64_from_index;

pub(crate) struct SketchArenas<'a> {
    pub(crate) sketches: &'a mut Vec<Sketch>,
    pub(crate) sketch_entities: &'a mut Vec<SketchEntity>,
    pub(crate) sketch_constraints: &'a mut Vec<SketchConstraint>,
    pub(crate) annotations: &'a mut Annotations,
}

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

/// What the archive walks of the streams read (§2.3).
#[derive(Debug, Clone, Default)]
pub(crate) struct ExactProfiles {
    /// What the walk of each `Config-N` stream reads, by its lane.
    pub(crate) config_walks: HashMap<String, Option<Walk>>,
    /// The text font of the detailing settings, where each `Config-N` stream states the same one.
    pub(crate) document_text: Option<crate::carchive::reader::DocumentText>,
    /// What the walk of the stream of each lane reads.
    pub(crate) walks: HashMap<String, Walk>,
    /// The parameters of `Contents/Config-N` outside the feature objects, each with its length.
    pub(crate) loose_parameters: Vec<(String, f64)>,
    pub(crate) measured_lengths: HashMap<String, Vec<super::setbacks::MeasuredLength>>,
    pub(crate) draft_points: HashMap<String, Vec<super::setbacks::DraftPoints>>,
}

/// The items in `span`, where `before` tells whether an item stands before an offset.
fn in_span<'a, T>(
    items: &'a [T],
    span: &std::ops::Range<usize>,
    before: impl Fn(&T, usize) -> bool,
) -> &'a [T] {
    let [first, last] =
        [span.start, span.end].map(|at| items.partition_point(|item| before(item, at)));
    items.get(first..last).unwrap_or_default()
}

impl ExactProfiles {
    fn slice<T>(&self, lane: &str, of: impl Fn(&Walk) -> &Vec<T>) -> &[T] {
        self.walks.get(lane).map_or(&[], |walk| of(walk))
    }

    /// The walk of the lane `lane` where it did not stop before the end of `span`.
    fn through(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<&Walk> {
        let read = |walk: &&Walk| walk.stop().is_none_or(|stop| stop.at >= span.end);
        self.walks.get(lane).filter(read)
    }

    fn word(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
        of: impl Fn(&Walk) -> &Vec<(usize, u32)>,
    ) -> Option<u32> {
        sole::sole_in(self.slice(lane, of), |(at, _)| span.contains(at)).map(|(_, word)| *word)
    }

    pub(crate) fn by_lane<T: Clone>(&self, of: impl Fn(&Walk) -> &T) -> HashMap<String, T> {
        let read = self.walks.iter();
        read.map(|(lane, walk)| (lane.clone(), of(walk).clone()))
            .collect()
    }

    pub(crate) fn draft_points(&self, lane: &str) -> &[super::setbacks::DraftPoints] {
        self.draft_points.get(lane).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn measured_lengths(&self, lane: &str) -> &[super::setbacks::MeasuredLength] {
        self.measured_lengths.get(lane).map_or(&[], Vec::as_slice)
    }

    /// The motion of the one move or copy of bodies in `span` of the lane `lane`.
    pub(crate) fn body_motion(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::reader::BodyMotion> {
        sole::sole_in(&self.walks.get(lane)?.body_moves, |held| {
            span.contains(&held.at)
        })
        .map(|held| &held.motion)
    }

    /// The face at which the one revolution in `span` of the lane `lane` ends.
    pub(crate) fn turn_face(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::reader::WalkedEntity> {
        sole::sole_in(&self.walks.get(lane)?.turn_faces, |held| {
            span.contains(&held.0)
        })?
        .1
        .as_ref()
    }

    pub(crate) fn turn_end(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<u32> {
        self.word(lane, span, |walk| &walk.turn_ends)
    }

    /// The one flex whose data stands in `span` of the lane `lane`.
    pub(crate) fn flex(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::flex::WalkedFlex> {
        let flexes = self.walks.get(lane)?.flexes.iter();
        sole::sole(flexes.filter(|flex| span.contains(&flex.at)))
    }

    pub(crate) fn surface_turn(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<super::turn_sense::TurnSense> {
        use super::turn_sense::TurnSense;
        match self.word(lane, span, |walk| &walk.surface_turns)? {
            0 => Some(TurnSense::Stored),
            1 => Some(TurnSense::Reversed),
            _ => None,
        }
    }

    pub(crate) fn reference_lists(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::references::ReferenceList] {
        let lists = self.slice(lane, |walk| &walk.reference_lists);
        in_span(lists, span, |list, at| list.at < at)
    }

    /// The closing words of the one surface feature in `span` of the lane
    /// `lane`.
    pub(crate) fn surface_words(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<crate::carchive::surface_words::SurfaceWords> {
        let words = self.walks.get(lane)?.surfaces.words.iter();
        sole(words.filter(|(end, _)| span.start < *end && *end <= span.end))
            .map(|(_, first)| *first)
    }

    /// The one face move in `span` of the lane `lane`.
    pub(crate) fn face_move(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::face_moves::FaceMove> {
        let moves = self.walks.get(lane)?.surfaces.moves.iter();
        let mut moves = moves.filter(|read| span.start < read.end && read.end <= span.end);
        moves.next().filter(|_| moves.next().is_none())
    }

    /// The one cut by a surface in `span` of the lane `lane`.
    pub(crate) fn surface_cut(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::surface_cuts::SurfaceCut> {
        let cuts = self.walks.get(lane)?.surfaces.cuts.iter();
        let mut cuts = cuts.filter(|cut| span.start < cut.end && cut.end <= span.end);
        cuts.next().filter(|_| cuts.next().is_none())
    }

    /// The sections of boundary features in `span` of the lane `lane`, in stream order.
    pub(crate) fn boundary_sections(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::boundary::BoundarySection] {
        let surfaces = self.walks.get(lane).map(|walk| &walk.surfaces);
        let sections = surfaces.map_or(&[][..], |surfaces| surfaces.sections.as_slice());
        let first = sections.partition_point(|section| section.at < span.start);
        let last = sections.partition_point(|section| section.at < span.end);
        sections.get(first..last).unwrap_or_default()
    }

    /// The objects in `span` of the lane `lane` that can be parts of a loft, in stream order.
    pub(crate) fn loft_parts(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::lofts::LoftPart] {
        // A walk that stopped in the loft can miss a part of it.
        let walk = self.through(lane, span);
        let parts = walk.map_or(&[][..], |walk| &walk.surfaces.loft_parts);
        in_span(parts, span, |part, at| part.at < at)
    }

    /// The boxes of pieces in `span` of the lane `lane`, in stream order.
    pub(crate) fn piece_boxes(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::surface_words::PieceBox] {
        let surfaces = self.walks.get(lane).map(|walk| &walk.surfaces);
        let boxes = surfaces.map_or(&[][..], |surfaces| surfaces.boxes.as_slice());
        let first = boxes.partition_point(|piece| piece.at < span.start);
        let last = boxes.partition_point(|piece| piece.at < span.end);
        boxes.get(first..last).unwrap_or_default()
    }

    pub(crate) fn thin_wall(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<u32> {
        self.word(lane, span, |walk| &walk.thin_walls)
    }

    /// Whether a thin specification in `span` of the lane `lane` holds the
    /// dimension display of its cap ends.
    pub(crate) fn wall_caps(&self, lane: &str, span: &std::ops::Range<usize>) -> bool {
        let caps = self.slice(lane, |walk| &walk.wall_caps);
        caps.iter().any(|at| span.contains(at))
    }

    pub(crate) fn combine_word(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<u32> {
        self.word(lane, span, |walk| &walk.combine_words)
    }

    pub(crate) fn mesh_source(
        &self,
        lane: &str,
        object: u32,
    ) -> Option<crate::carchive::reader::MeshSource> {
        sole::sole_in(&self.walks.get(lane)?.mesh_sources, |held| held.0 == object)
            .map(|held| held.1)
    }

    /// The parts of a structural member in `span` of the lane `lane`, in stream order.
    pub(crate) fn member_parts(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[(usize, crate::carchive::reader::MemberPart)] {
        let parts = self.slice(lane, |walk| &walk.member_parts);
        let [first, last] =
            [span.start, span.end].map(|at| parts.partition_point(|part| part.0 < at));
        parts.get(first..last).unwrap_or_default()
    }

    /// The mold features in `span` of the lane `lane`, in stream order.
    pub(crate) fn molds(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[(usize, Option<crate::carchive::molds::WalkedMold>)] {
        let molds = self.slice(lane, |walk| &walk.molds);
        let [first, last] =
            [span.start, span.end].map(|at| molds.partition_point(|mold| mold.0 < at));
        molds.get(first..last).unwrap_or_default()
    }

    /// The weld beads in `span` of the lane `lane`, in stream order.
    pub(crate) fn weld_beads(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[(usize, Option<crate::carchive::references::WalkedBead>)] {
        let beads = self.slice(lane, |walk| &walk.weld_beads);
        let [first, last] =
            [span.start, span.end].map(|at| beads.partition_point(|bead| bead.0 < at));
        beads.get(first..last).unwrap_or_default()
    }

    /// The sole part of the macro feature `object`.
    pub(crate) fn macro_part(
        &self,
        lane: &str,
        object: u32,
    ) -> Option<&crate::carchive::reader::WalkedMacro> {
        let parts = self.walks.get(lane)?.macros.iter();
        let (_, part) = sole::sole(parts.filter(|(number, _)| *number == object))?;
        Some(part)
    }

    pub(crate) fn lines(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::reader::WalkedLine] {
        self.through(lane, span).map_or(&[], |walk| {
            in_span(&walk.lines, span, |line, at| line.at < at)
        })
    }

    pub(crate) fn chamfer(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedChamfer> {
        sole::sole_in(&self.walks.get(lane)?.chamfers, |held| held.name == name)
    }

    /// The lists of the two faces that bound `edge`, which has a reference without a list, where
    /// every component of the lane `lane` that names it gives the same two.
    pub(crate) fn unlisted_edge_faces(
        &self,
        lane: &str,
        edge: &crate::carchive::reader::WalkedEntity,
    ) -> Option<&[Vec<u32>]> {
        let edges = self.walks.get(lane)?.unlisted_edges.iter();
        let named = edges.filter(|(held, _)| held == edge);
        sole::unanimous(named.map(|(_, faces)| faces.as_slice()))
    }

    /// The lengths, in metres, of the parameters named `name` that stand
    /// outside a feature object.
    pub(crate) fn loose_lengths(&self, name: &str) -> Vec<f64> {
        let named = self.loose_parameters.iter();
        let named = named.filter(|(loose, _)| loose == name);
        named.map(|(_, length)| *length).collect()
    }

    pub(crate) fn displayed_lengths(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<f64>> {
        let displayed = self.through(lane, span)?.displayed.iter();
        displayed
            .filter(|(at, _)| span.contains(at))
            .map(|(_, length)| *length)
            .collect()
    }

    /// The bytes of the object of `feature` itself, in stream order: before,
    /// between and after the objects of the features that stand in place in it.
    /// `span` runs from the name of that object to the start of the next one in
    /// the lane `lane`, and `next` gives the start of the first object after an
    /// offset. An object that stands in another one ends with it.
    pub(crate) fn own_spans(
        &self,
        lane: &str,
        feature: u32,
        span: std::ops::Range<usize>,
        next: impl Fn(usize) -> usize,
    ) -> Vec<std::ops::Range<usize>> {
        let nested = self.slice(lane, |walk| &walk.nested_features);
        let around = nested
            .iter()
            .filter(|own| (own.at..own.end).contains(&span.start));
        // The data of a datum can stand after the ends of the objects that hold the datum.
        let datum = around
            .clone()
            .filter(|own| own.headed)
            .max_by_key(|own| own.at);
        let own = around.filter(|own| {
            let within = datum.is_none_or(|datum| own.at > datum.at || own.end >= datum.end);
            !own.headed && within
        });
        let end = own.map(|own| own.end).min();
        let within = |at: usize| end.map_or(at, |end| at.min(end));
        let mut spans = Vec::new();
        let mut last = span.start..within(span.end);
        // The bytes after the head of a datum are those of the datum.
        let mut own = true;
        while let Some(child) = nested.iter().find(|child| {
            child.parent == feature
                && last.contains(&child.at)
                && last.end <= child.end
                && (child.headed || end.is_none_or(|end| child.end < end))
        }) {
            if own {
                spans.push(last.start..child.at);
            }
            own = !child.headed;
            last = child.end..within(next(child.end)).max(child.end);
        }
        if own {
            spans.push(last);
        }
        spans
    }

    /// The places in the lane `lane` of the features whose objects the lane `config` holds, by
    /// their numbers. The place of such a feature is that of the reference to its object. A
    /// feature without one stands after the feature that holds it, by the place of its own object.
    pub(crate) fn referenced_places(&self, lane: &str, config: &str) -> HashMap<u32, (u64, u64)> {
        let (Some(top), Some(objects)) = (self.walks.get(lane), self.walks.get(config)) else {
            return HashMap::new();
        };
        let mut places = HashMap::new();
        for (at, index) in &top.top_references {
            let mut named = objects
                .numbered
                .iter()
                .filter(|object| object.index == *index);
            if let Some(object) = named.next() {
                places
                    .entry(object.number)
                    .or_insert((u64_from_index(*at), 0));
            }
        }
        for (owner, children) in self.slice(config, |walk| &walk.feature_children) {
            let Some(&(place, _)) = places.get(owner) else {
                continue;
            };
            for child in children {
                let mut own = objects
                    .numbered
                    .iter()
                    .filter(|object| object.number == *child);
                if let Some(object) = own.next() {
                    places
                        .entry(*child)
                        .or_insert((place, u64_from_index(object.at)));
                }
            }
        }
        places
    }

    /// The feature whose object holds the byte `at` after the end of an object that stands in
    /// place in it, where `start` lies in that inner object and no other feature starts between.
    pub(crate) fn holder_after_nested(&self, lane: &str, start: usize, at: usize) -> Option<u32> {
        let nested = self.slice(lane, |walk| &walk.nested_features).iter();
        let around = nested.filter(|own| !own.headed && own.at <= start && start < own.end);
        let ended = around.filter(|own| own.end <= at);
        ended.max_by_key(|own| own.end).map(|own| own.parent)
    }

    /// Whether an object that stands in place in the object of `feature` lies in `span`.
    pub(crate) fn nests_before(
        &self,
        lane: &str,
        feature: u32,
        span: std::ops::Range<usize>,
    ) -> bool {
        let mut nested = self.slice(lane, |walk| &walk.nested_features).iter();
        nested.any(|own| {
            own.parent == feature && !own.headed && span.start < own.at && own.end <= span.end
        })
    }

    pub(crate) fn children(&self, lane: &str, feature: u32) -> &[u32] {
        let held = self.slice(lane, |walk| &walk.feature_children).iter();
        let held = held.filter(|(owner, _)| *owner == feature);
        sole::unanimous(held.map(|(_, children)| children.as_slice())).unwrap_or_default()
    }

    pub(crate) fn edges_in(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let edges = self.entities_in(lane, span)?;
        edges.iter().all(|edge| edge.is_edge()).then_some(edges)
    }

    /// The faces that the first components in `span` of the lane `lane` name,
    /// before its first edge. `None` where the walk did not read one of them or
    /// stopped before the end of the span, and where a face follows that edge.
    pub(crate) fn first_faces(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        use crate::carchive::reader::WalkedEntity;
        let held = in_span(&self.through(lane, span)?.entities, span, |(end, _), at| {
            *end <= at
        })
        .iter();
        let mut held = held.map(|(_, entity)| entity.as_ref());
        let mut faces = Vec::new();
        for entity in held.by_ref() {
            let entity = entity?;
            if !entity.names_face() {
                let edge = matches!(
                    entity,
                    WalkedEntity::Edge(_) | WalkedEntity::Identity(_) | WalkedEntity::Beside(_)
                );
                let faced = held.flatten().any(WalkedEntity::names_face);
                return (edge && !faced).then_some(faces);
            }
            faces.push(entity);
        }
        Some(faces)
    }

    /// The faces that the components in `span` of the lane `lane` name, in stream order. A
    /// component that names something else, or whose reference the walk did not read, gives none.
    pub(crate) fn faces_among(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let held = in_span(&self.through(lane, span)?.entities, span, |(end, _), at| {
            *end <= at
        });
        let held = held.iter().filter_map(|(_, entity)| entity.as_ref());
        Some(held.filter(|entity| entity.names_face()).collect())
    }

    /// The members of the groups of entities (`moCompEntGroup_c`) in `span` of the lane `lane`, in
    /// stream order. A group with an unread member gives none.
    pub(crate) fn groups_in(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Vec<&[crate::carchive::reader::WalkedEntity]> {
        let Some(walk) = self.through(lane, span) else {
            return Vec::new();
        };
        let groups = &walk.groups;
        let [first, last] =
            [span.start, span.end].map(|at| groups.partition_point(|(end, _)| *end <= at));
        let held = groups.get(first..last).unwrap_or_default().iter();
        held.map(|(_, members)| &members[..]).collect()
    }

    pub(crate) fn entities_in(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let held = in_span(&self.through(lane, span)?.entities, span, |(end, _), at| {
            *end <= at
        });
        held.iter().map(|(_, entity)| entity.as_ref()).collect()
    }

    pub(crate) fn extension(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<(
        &crate::carchive::reader::WalkedExtension,
        Option<&crate::carchive::reader::WalkedEntity>,
    )> {
        let walk = self.walks.get(lane)?;
        let extension = sole::sole_in(&walk.extensions, |held| span.contains(&held.at))?;
        let entities = &walk.entities;
        let after = entities.partition_point(|(end, _)| *end <= extension.at);
        let limit = entities.get(after).filter(|(end, _)| *end <= span.end);
        Some((extension, limit.and_then(|(_, entity)| entity.as_ref())))
    }

    pub(crate) fn curve_contacts(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::reader::WalkedCurveContact] {
        self.through(lane, span).map_or(&[], |walk| {
            in_span(&walk.curve_contacts, span, |contact, at| contact.end <= at)
        })
    }

    /// The turn words of the one helix of the feature number `feature` in the
    /// lane `lane`.
    pub(crate) fn helix(
        &self,
        lane: &str,
        feature: u32,
    ) -> Option<crate::carchive::reader::HelixWords> {
        sole::sole_in(&self.walks.get(lane)?.helices, |held| {
            held.feature == feature
        })
        .copied()
    }

    pub(crate) fn loft_merge(&self, lane: &str, name: &str) -> Option<u32> {
        sole::sole_in(&self.walks.get(lane)?.loft_merges, |held| held.0 == name).map(|held| held.1)
    }

    /// The one split line of the lane `lane` whose feature has the number
    /// `feature`.
    pub(crate) fn split_line(
        &self,
        lane: &str,
        feature: u32,
    ) -> Option<&crate::carchive::reader::WalkedSplitLine> {
        sole::sole_in(&self.walks.get(lane)?.split_lines, |held| {
            held.feature == feature
        })
    }

    /// The one wrap of the lane `lane` whose feature has the number `feature`.
    pub(crate) fn wrap(
        &self,
        lane: &str,
        feature: u32,
    ) -> Option<&crate::carchive::reader::WalkedWrap> {
        sole::sole_in(&self.walks.get(lane)?.wraps, |held| held.feature == feature)
    }

    /// The one draft of the lane `lane` whose feature has the number `feature`.
    pub(crate) fn draft(
        &self,
        lane: &str,
        feature: u32,
    ) -> Option<&crate::carchive::reader::WalkedDraft> {
        sole::sole_in(&self.walks.get(lane)?.drafts, |held| {
            held.feature == feature
        })
    }

    /// The references of the one plane named `name` that the walk of the lane
    /// `lane` read.
    pub(crate) fn plane_references(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        sole::sole_in(&self.walks.get(lane)?.plane_references, |held| {
            held.name == name
        })
        .map(|held| &held.references[..])
    }

    /// The references of the one plane with the object number `number` that the walk of the lane
    /// `lane` read.
    pub(crate) fn numbered_plane(
        &self,
        lane: &str,
        number: u32,
    ) -> Option<&[crate::carchive::reader::WalkedPlaneReference]> {
        sole::sole_in(&self.walks.get(lane)?.plane_references, |held| {
            held.number == Some(number)
        })
        .map(|held| &held.references[..])
    }

    /// The one point reference that ends in `span` of the lane `lane`.
    pub(crate) fn point_reference(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::reader::WalkedPoint> {
        sole::sole_in(&self.walks.get(lane)?.point_references, |point| {
            span.contains(&point.end)
        })
    }

    /// The one fill pattern whose object stands in `span` of the lane `lane`.
    pub(crate) fn fill(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<&crate::carchive::reader::WalkedFill> {
        sole::sole_in(&self.walks.get(lane)?.fills, |fill| span.contains(&fill.at))
    }

    /// Whether the lane `lane` holds the dome `feature` with closing option bytes of
    /// zero.
    pub(crate) fn plain_dome(&self, lane: &str, feature: u32) -> bool {
        let walk = self.walks.get(lane);
        walk.is_some_and(|walk| walk.plain_domes.contains(&feature))
    }

    pub(crate) fn mirror(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedMirror> {
        sole::sole_in(&self.walks.get(lane)?.mirrors, |held| held.name == name)
    }

    /// The points at which the references of the lane `lane` name a face of the Hole Wizard feature
    /// `source`, by the identifier that ends the list of the face.
    pub(crate) fn drilled_points(&self, lane: &str, source: u32) -> HashSet<u32> {
        use super::hops::code;
        use crate::carchive::reader::WalkedEntity;

        let entities = self.slice(lane, |walk| &walk.entities).iter();
        let lists = entities.flat_map(|(_, entity)| match entity {
            Some(WalkedEntity::Face(list)) => std::slice::from_ref(list),
            Some(WalkedEntity::Edge(lists) | WalkedEntity::Vertex(lists)) => lists,
            _ => &[],
        });
        let points = lists.filter_map(|list| match list[..] {
            [code::WIZARD_HOLE, producer, _, _, _, point] => (producer == source).then_some(point),
            _ => None,
        });
        points.collect()
    }

    /// The bodies that the `count` references of the lane `lane` after `at` name, each by a face of
    /// the body that it names. `None` where one of them
    /// names no body of this part.
    pub(crate) fn bodies_at(
        &self,
        lane: &str,
        at: usize,
        count: usize,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let entities = &self.walks.get(lane)?.entities;
        let first = entities.partition_point(|(end, _)| *end <= at);
        let listed = entities.get(first..first.checked_add(count)?)?;
        let bodies = listed
            .iter()
            .map(|(_, entity)| entity.as_ref().filter(|entity| entity.is_body()));
        bodies.collect()
    }

    pub(crate) fn maker_of(&self, lane: &str, id: u32) -> Option<&str> {
        let heads = self.walks.get(lane)?.made_bodies.iter();
        let mut makers = heads.filter(|(_, made)| made.contains(&id));
        let (name, _) = makers.next()?;
        makers.all(|(other, _)| other == name).then_some(name)
    }

    pub(crate) fn hole_target(
        &self,
        lane: &str,
        object: u32,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        let holes = &self.walks.get(lane)?.hole_targets;
        let &(_, at, count) = sole::sole_in(holes, |(hole, ..)| *hole == object)?;
        self.bodies_at(lane, at, count)
    }

    pub(crate) fn edge_radii(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[crate::carchive::reader::WalkedRadius] {
        let radii = self.slice(lane, |walk| &walk.edge_radii);
        in_span(radii, span, |radius, at| radius.at < at)
    }

    pub(crate) fn fillet_lists(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&[Option<crate::carchive::reader::WalkedEntity>]>> {
        let lists = self.through(lane, span)?.fillet_lists.iter();
        let own = lists.filter(|list| span.contains(&list.at));
        Some(own.map(|list| list.members.as_slice()).collect())
    }

    /// The bodies that the first run of body references in `span` of the lane `lane` names, each by
    /// a face of it. `None` where a reference names no body of this part.
    pub(crate) fn bodies(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<Vec<&crate::carchive::reader::WalkedEntity>> {
        use crate::carchive::reader::WalkedEntity;
        let entities = in_span(&self.through(lane, span)?.entities, span, |(end, _), at| {
            *end <= at
        });
        let mut bodies = Vec::new();
        let body = |entity: &Option<WalkedEntity>| {
            matches!(
                entity,
                Some(WalkedEntity::Body(_) | WalkedEntity::BodyBy(_) | WalkedEntity::BodyIds(_))
            )
        };
        let run = entities
            .iter()
            .map(|(_, entity)| entity)
            .skip_while(|entity| !body(entity))
            .take_while(|entity| body(entity));
        // A component with no face reference and no identifier names no body.
        let absent = Some(WalkedEntity::BodyIds(Vec::new()));
        for entity in run.filter(|entity| **entity != absent) {
            let entity = entity.as_ref().filter(|entity| entity.is_body())?;
            if !bodies.contains(&entity) {
                bodies.push(entity);
            }
        }
        (!bodies.is_empty()).then_some(bodies)
    }

    pub(crate) fn edge_ref(&self, lane: &str, marker: u64) -> Option<&Vec<Vec<u32>>> {
        self.walks
            .get(lane)?
            .edge_refs
            .get(&usize::try_from(marker).ok()?)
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
            .and_then(|at| class_tag_at(payload, at))
            .filter(|&(_, tag_end)| tag_end == end)
            .and_then(|(index, _)| self.walks.get(lane)?.long_tags.get(&index));
        if let Some(class) = long {
            return Some(class);
        }
        let token = View::u16_le_at(payload, end.checked_sub(2)?)?;
        let index = short_class_index(token)?;
        self.walks
            .get(lane)?
            .known_tags
            .get(&index)
            .map(String::as_str)
    }

    pub(crate) fn sweep(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedSweep> {
        sole::sole_in(&self.walks.get(lane)?.sweeps, |held| held.name == name)
    }

    /// The guide curves of the one loft named `name` that the walk of the lane
    /// `lane` read.
    pub(crate) fn guides(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&[Option<crate::carchive::reader::GuideContour>]> {
        sole::sole_in(&self.walks.get(lane)?.guides, |held| held.name == name)
            .map(|held| &held.guides[..])
    }

    /// The parts of its sketch that the one profile feature named `name` that the walk of the
    /// lane `lane` read takes.
    pub(crate) fn selection(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedSelection> {
        sole::unanimous(
            self.slice(lane, |walk| &walk.selections)
                .iter()
                .filter(|held| held.name == name),
        )
    }

    pub(crate) fn thread_values(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<crate::carchive::reader::ThreadValues> {
        sole::sole_in(&self.walks.get(lane)?.thread_values, |held| {
            span.contains(&held.at)
        })
        .cloned()
    }

    /// The fixed face of the last object of the flat pattern `name`. A lane writes one object of it
    /// for each step that changes the sheet.
    pub(crate) fn flat_face(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::FixedFace> {
        let mut faces = self.walks.get(lane)?.flat_faces.iter().rev();
        faces.find(|(flat, _)| flat == name)?.1.as_ref()
    }

    /// The edges that the edge records of the edge flange `name` name, in stream order.
    pub(crate) fn flange_edges(&self, lane: &str, name: &str) -> Option<Vec<&WalkedEntity>> {
        let edges = self.walks.get(lane)?.flange_edges.iter();
        let edges = edges.filter(|(flange, _)| flange == name);
        let edges = edges
            .map(|(_, edge)| edge.as_ref())
            .collect::<Option<Vec<_>>>()?;
        (!edges.is_empty()).then_some(edges)
    }

    /// The hem edge chains that start in `span` of the lane `lane`, in stream order.
    pub(crate) fn hem_chains(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> &[(usize, crate::carchive::references::Named)] {
        let chains = self.slice(lane, |walk| &walk.hem_chains);
        in_span(chains, span, |(start, _), at| *start < at)
    }

    pub(crate) fn thread(
        &self,
        lane: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedThread> {
        sole::sole_in(&self.walks.get(lane)?.threads, |held| held.name == name)
    }

    pub(crate) fn sole_face(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<Vec<u32>> {
        let contexts = self.slice(lane, |walk| &walk.contexts);
        if contexts.iter().any(|context| span.contains(&context.at)) {
            return None;
        }
        self.one_face(lane, span)
    }

    pub(crate) fn sole_foreign_face(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
    ) -> Option<WalkedFace> {
        let contexts = self.walks.get(lane)?.contexts.iter();
        let place = |own| {
            let paths = contexts
                .clone()
                .filter(|context| span.contains(&context.at) && context.own == own)
                .map(|context| &context.path);
            sole::unanimous(paths).cloned()
        };
        Some(WalkedFace {
            list: self.one_face(lane, span)?,
            foreign: Some(crate::carchive::reader::ForeignEntity {
                target: Some(place(false)?),
                own: place(true),
            }),
            plane: None,
        })
    }

    fn one_face(&self, lane: &str, span: &std::ops::Range<usize>) -> Option<Vec<u32>> {
        let faces = self.through(lane, span)?.face_refs.iter();
        let lists = faces
            .filter(|face| span.contains(&face.start))
            .map(|face| face.hops.first()?.list());
        sole::unanimous(lists)?
    }

    pub(crate) fn hole_scope(&self, lane: &str, object: u32) -> Option<&[u32]> {
        sole::sole_in(&self.walks.get(lane)?.hole_scopes, |held| held.0 == object)
            .map(|held| &held.1[..])
    }

    pub(crate) fn planes(&self, lane: &str) -> &[crate::carchive::reader::SketchPlanePointer] {
        self.slice(lane, |walk| &walk.sketch_planes)
    }

    pub(crate) fn face_refs(&self, lane: &str) -> &[crate::carchive::reader::WalkedFaceReference] {
        self.slice(lane, |walk| &walk.face_refs)
    }

    pub(crate) fn plane_face_refs(&self, lane: &str, plane_start: usize) -> Option<&[usize]> {
        self.walks
            .get(lane)?
            .plane_face_refs
            .get(&plane_start)
            .map(Vec::as_slice)
    }

    pub(crate) fn known_tags(&self, lane: &str) -> Option<&HashMap<u16, String>> {
        self.walks.get(lane).map(|walk| &walk.known_tags)
    }

    /// What the sketch record whose object pointer stands at `at` names outside its sketch, where
    /// the walk of the lane read it.
    pub(crate) fn projection(
        &self,
        lane: &str,
        at: usize,
    ) -> Option<&crate::carchive::reader::WalkedProjection> {
        let projections = self.slice(lane, |walk| &walk.projections);
        let index = projections.binary_search_by_key(&at, |projection| projection.at);
        projections.get(index.ok()?)
    }

    /// The one profile feature whose sketch the profile feature `name` reuses, in each of `lanes`
    /// that states one.
    pub(crate) fn reused_profile(&self, lanes: &[FeatureInputLane], name: &str) -> Option<&str> {
        let stated = lanes.iter().flat_map(|lane| {
            let reused = self.slice(&lane.id, |walk| &walk.reused_profiles).iter();
            reused.filter(|(reuse, _)| reuse == name)
        });
        let bases = stated.map(|(_, base)| base.as_str());
        sole::sole(bases.collect::<std::collections::BTreeSet<_>>())
    }

    /// The sketch object that the profile feature `name` of the lane `lane` has in the earlier
    /// stream `config`.
    pub(crate) fn shared_sketch(
        &self,
        lane: &str,
        config: &str,
        name: &str,
    ) -> Option<&crate::carchive::reader::WalkedSketch> {
        let shared = self.slice(lane, |walk| &walk.shared_sketches);
        let (_, index) = sole::sole_in(shared, |(feature, _)| feature == name)?;
        let sketches = self.slice(config, |walk| &walk.sketches);
        sole::sole_in(sketches, |sketch| sketch.index == Some(*index))
    }

    /// Each sketch object of the stream `config` that profile features of the lane `lane` name, with
    /// the name of the feature.
    pub(crate) fn shared_sketch_owners(
        &self,
        lane: &str,
        config: &str,
    ) -> Vec<(&crate::carchive::reader::WalkedSketch, &str)> {
        let shared = self.slice(lane, |walk| &walk.shared_sketches).iter();
        let owned = shared.filter_map(|(name, _)| {
            let sketch = self.shared_sketch(lane, config, name)?;
            Some((sketch, name.as_str()))
        });
        owned.collect()
    }

    /// Whether a sketch of the lane, where the walk reached its end, has the dimension object that
    /// holds `offset`.
    pub(crate) fn reads_dimension(&self, lane: &str, offset: u64) -> bool {
        let sketches = self.walked_sketches(lane).into_iter().flatten();
        let sketches = sketches.filter(|sketch| !sketch.origin);
        let mut dimensions = sketches.flat_map(|sketch| &sketch.dimensions);
        dimensions.any(|dimension| {
            (u64_from_index(dimension.at)..u64_from_index(dimension.end)).contains(&offset)
        })
    }

    /// Whether the record at `offset` of the lane is the head of an `sgSlot_c` object.
    pub(crate) fn is_slot(&self, lane: &str, offset: u64) -> bool {
        let mut slots = self.slice(lane, |walk| &walk.slots).iter();
        slots.any(|&slot| u64_from_index(slot) == offset)
    }

    /// The sketches of the lane, where the walk reached its end.
    pub(crate) fn walked_sketches(
        &self,
        lane: &str,
    ) -> Option<&[crate::carchive::reader::WalkedSketch]> {
        let walk = self.walks.get(lane)?;
        walk.stop().is_none().then_some(&walk.sketches[..])
    }

    pub(crate) fn walk_stop(&self, lane: &str) -> Option<crate::carchive::WalkStop> {
        self.walks.get(lane)?.stop()
    }

    /// The class tags that the walk of each lane gives the class `class`, by
    /// lane id: bit 15 set over the class's map index.
    pub(crate) fn class_tags(&self, class: &str) -> HashMap<String, Vec<u16>> {
        self.walks
            .iter()
            .map(|(lane, walk)| {
                let tags = walk
                    .known_tags
                    .iter()
                    .filter(|(&index, name)| name.as_str() == class && index & CLASS_TAG_BIT == 0)
                    .map(|(&index, _)| index | CLASS_TAG_BIT)
                    .collect();
                (lane.clone(), tags)
            })
            .collect()
    }

    fn of(&self, lane: &str) -> Option<&[crate::carchive::SketchProfile]> {
        let walk = self.walks.get(lane)?;
        (walk.status == crate::carchive::Status::End).then_some(&walk.sketch_profiles)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holder {
    start: u64,
    end: u64,
    sketch: Option<usize>,
}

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

struct SortedOffsets(Vec<u64>);

struct UnreadRecords<'a> {
    payload: &'a [u8],
    lists: &'a SketchRecordLists,
    markers: &'a SortedOffsets,
    classes: Option<&'a HashMap<u16, String>>,
}

/// The sketch object of a profile feature that the `Config-N` stream of its lane holds.
struct SharedObject<'a> {
    lane: &'a FeatureInputLane,
    sketch: &'a crate::carchive::reader::WalkedSketch,
    lists: SketchRecordLists,
    classes: Option<&'a HashMap<u16, String>>,
}

/// What the records of a shared sketch object give.
#[derive(Default)]
struct SharedEntities {
    entities: Vec<SketchEntity>,
    outside_profile: HashSet<SketchEntityId>,
    /// The records that give no entity.
    unread: Vec<usize>,
}

impl<'a> SharedObject<'a> {
    fn of(
        context: super::lane_cache::CachedLaneContext<'_, 'a>,
        lanes: &'a [FeatureInputLane],
        lane: &FeatureInputLane,
        feature: &crate::records::Feature,
    ) -> Option<Self> {
        let exact = context.exact?;
        let mut configs = lanes.iter().filter(|other| {
            is_supplemental_config_lane(other) && other.configuration == lane.configuration
        });
        let (config, None) = (configs.next()?, configs.next()) else {
            return None;
        };
        let sketch = exact.shared_sketch(&lane.id, &config.id, &feature.name)?;
        Some(Self {
            lane: config,
            sketch,
            lists: SketchRecordLists::new(&config.native_payload),
            classes: exact.known_tags(&config.id),
        })
    }

    fn entities(
        &self,
        sketch: &SketchId,
        ordinal: u32,
        project: &impl Fn([f64; 2]) -> Option<Point2>,
    ) -> SharedEntities {
        let payload = &self.lane.native_payload;
        let lane = self.lane.key();
        let markers = self.lane.sketch_entities.iter();
        let markers = markers.map(|marker| (marker.offset(), marker.id()));
        let markers = markers.collect::<HashMap<_, _>>();
        let mut read = SharedEntities::default();
        for &(offset, _) in &self.sketch.records {
            if super::sketch_lists::external_record(payload, offset) {
                continue;
            }
            let listed = listed_entity(
                payload,
                &self.lists,
                offset,
                &|_| true,
                project,
                ChordTest::Required,
                self.classes,
            );
            let Some(Ok(listed)) = listed else {
                read.unread.push(offset);
                continue;
            };
            let Ok(id) = SketchEntityId::mint(format!(
                "sldprt:model:sketch-entity#markers:{lane}:{ordinal}:record:{offset}"
            )) else {
                continue;
            };
            let construction = marker_is_construction(
                payload,
                &self.lists,
                offset,
                &listed.geometry,
                listed.construction,
            );
            let mut entity = SketchEntity::new(id, sketch.clone(), listed.geometry)
                .with_native_ref(
                    markers
                        .get(&u64_from_index(offset))
                        .map(|id| (*id).to_owned()),
                )
                .with_read_construction(construction);
            entity.helper = helper_record(payload, &self.lists, offset, self.classes);
            entity.list_record = Some(ListRecord {
                lane: lane.to_owned(),
                offset,
            });
            if listed.outside_profile {
                read.outside_profile.insert(entity.id().clone());
            }
            read.entities.push(entity);
        }
        read
    }

    /// The loss of the curve records that give no entity.
    fn unread(
        &self,
        read: &SharedEntities,
        project: &impl Fn([f64; 2]) -> Option<Point2>,
        owner: (&SketchId, &str),
    ) -> Option<cadmpeg_ir::report::loss::LossNote> {
        let records = UnreadRecords {
            payload: &self.lane.native_payload,
            lists: &self.lists,
            markers: &SortedOffsets::new([]),
            classes: self.classes,
        };
        let curves = read.unread.iter().copied();
        let curves = curves
            .filter(|&offset| super::sketch_lists::curve_record(&self.lane.native_payload, offset));
        unread_curve_records_loss(&records, curves, project, owner)
    }
}

fn unread_curve_records_loss(
    lane: &UnreadRecords<'_>,
    offsets: impl IntoIterator<Item = usize>,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    (sketch, feature): (&SketchId, &str),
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
                ChordTest::Required,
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
        });
    let records = NamedCount::of(records);
    (!records.is_empty()).then(|| {
        crate::loss::SldprtLossCode::SketchCurveRecordUnread.note(format!(
            "Sketch {sketch} (feature {feature}): curve records that no marker stands on give no sketch curve, at {records}"
        )).about(sketch)
    })
}

impl SortedOffsets {
    fn new(offsets: impl IntoIterator<Item = u64>) -> Self {
        let mut offsets = offsets.into_iter().collect::<Vec<_>>();
        offsets.sort_unstable();
        Self(offsets)
    }

    fn within(&self, start: u64, end: u64) -> &[u64] {
        let first = self.0.partition_point(|&offset| offset < start);
        let last = self.0.partition_point(|&offset| offset < end);
        self.0.get(first..last).unwrap_or_default()
    }

    fn contains(&self, offset: u64) -> bool {
        self.0.binary_search(&offset).is_ok()
    }

    fn any_strictly_between(&self, start: u64, end: u64) -> bool {
        let first = self.0.partition_point(|&offset| offset <= start);
        self.0.get(first).is_some_and(|&offset| offset < end)
    }
}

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
    let lane_key = lane.key();
    owner == lane_key
        && offset.parse::<u64>().is_ok_and(|offset| {
            offset > start
                && offset < end.unwrap_or_else(|| u64_from_index(lane.native_payload.len()))
        })
}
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
        let counted = native_features
            .iter()
            .filter(|feature| !metadata_ids.contains(feature.id.as_str()));
        let objects = FeatureObjects::among(counted, lane);
        for (start, end, native_feature) in objects.intervals() {
            let Some(node) = node_positions
                .first(native_feature.id.as_str())
                .and_then(|position| nodes.get_mut(position))
            else {
                continue;
            };
            let start = u64_from_index(start);
            let end = end.map(u64_from_index);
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
            let Some(radius) = parameter.radius() else {
                continue;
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
    let Some(transform) = sketch_frame_marker_transform(sketch, QUANTUM) else {
        return true;
    };
    declared.iter().all(|CircleCarrier([u, v], radius)| {
        let Some(center) = transform.apply(native_cell([*u, *v])) else {
            return true;
        };
        entities.iter().any(|entity| {
            entity.sketch == sketch.id && is_circular_at(entity, center.into(), *radius)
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

pub(crate) struct CompactSketchEntities<'a> {
    pub(crate) projected: &'a mut Vec<SketchEntity>,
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
            cached.profile_objects().names()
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
            let end = object_index
                .checked_add(1)
                .and_then(|next| objects.get(next))
                .map_or(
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
                    .filter(|run| addresses.is_some_and(|addresses| run.len() == addresses.len()));
                let Some(run) = sole(runs) else {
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
            let lane_key = lane.key();
            let Some(sketch_id) = compact_sketch_id(lane_key, native_feature.ordinal) else {
                continue;
            };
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
            let frame = (origin, normal, u_axis);
            let inward = plane_index.inward_normal([context_start, start, end], frame);
            let sketch = empty_sketch(sketch_id.clone(), native_feature, lane, Some(frame), inward);
            let project_point = |position: [f64; 2]| native_millimetres(position);
            let project = |marker: &SketchInputEntity| project_point(marker.coordinates_m?.get());
            let line_id = |index: usize| {
                SketchEntityId::mint(format!(
                    "sldprt:model:sketch-entity#{COMPACT_SKETCH_KIND}:{lane_key}:{}:{index}",
                    native_feature.ordinal
                ))
                .ok()
            };
            let rectangle = || {
                let points = markers
                    .iter()
                    .map(|marker| project(marker))
                    .collect::<Option<Vec<_>>>()?;
                let corners = ordered_rectangle_corners(&points)?
                    .into_iter()
                    .map(|corner| {
                        let index = points.iter().position(|point| *point == corner)?;
                        Some((markers[index], corner))
                    })
                    .collect::<Option<Vec<_>>>()?;
                corner_loop(&corners, line_id)
            };
            let line_loop = if let (Some(curves), Some(vertices)) =
                (region_addresses.as_deref(), chain_addresses.as_deref())
            {
                let marker =
                    |address: u16| markers.get(usize::from(address).checked_sub(1)?).copied();
                let lines = curves
                    .iter()
                    .zip(vertices)
                    .enumerate()
                    .filter_map(|(index, (&curve, &vertex))| {
                        let (curve, vertex) = (marker(curve)?, marker(vertex)?);
                        let (start, end) = (project(curve)?, project(vertex)?);
                        (start != end).then_some(())?;
                        Some((line_id(index)?, curve, vertex, start, end))
                    })
                    .collect::<Vec<_>>();
                complete_ordered_compact_line_profile(&lines, markers.len())
                    .map(|profile| (lines, profile))
                    .or_else(rectangle)
            } else if let Some(addresses) = addresses {
                let corners = addresses
                    .iter()
                    .map(|address| {
                        let marker = *markers.get(usize::from(*address).checked_sub(1)?)?;
                        Some((marker, project(marker)?))
                    })
                    .collect::<Option<Vec<_>>>();
                corners.and_then(|corners| corner_loop(&corners, line_id))
            } else {
                rectangle()
            };
            let Some((lines, profile)) = line_loop else {
                continue;
            };
            let segments = lines
                .iter()
                .map(|line| (line.3, line.4))
                .collect::<Vec<_>>();
            let shape = compact_loop(&segments);
            let entities = lines
                .into_iter()
                .filter_map(|(id, start_marker, end_marker, start, end)| {
                    let line = SketchGeometryDefinition::Line { start, end };
                    Some(profile_entity(
                        id,
                        &sketch_id,
                        SketchGeometry::try_from(line).ok()?,
                        Some(start_marker.id()),
                        Some([start_marker.id(), end_marker.id()]),
                    ))
                })
                .collect::<Vec<_>>();
            let mut sketch = sketch;
            if entities.len() != segments.len() || shape == CompactLoop::Rejected {
                losses.push(
                    crate::loss::SldprtLossCode::SketchProfileRejected
                        .note(format!(
                            "Sketch {sketch_id} profile is not a simple closed line loop"
                        ))
                        .about(&sketch_id),
                );
            } else {
                if shape == CompactLoop::Crossing {
                    losses.push(
                        crate::loss::SldprtLossCode::SketchProfileCrossingKept
                            .note(format!(
                                "Sketch {sketch_id} profile crosses itself and is kept"
                            ))
                            .about(&sketch_id),
                    );
                }
                sketch.profiles = vec![profile].try_into().map_err(CodecError::malformed)?;
            }
            if entities.is_empty() {
                continue;
            }
            sketch_entities.extend(entities);
            place_walked_texts(
                (walked_texts, document_text(input_lanes.context)),
                lane,
                start..end,
                (&sketch_id, native_feature.source_value()),
                &project_point,
                texts,
            );
            sketches.push(sketch);
            plane_bindings.record(&sketch_id, binding);
            nodes[feature_index].role = Role::Sketch(Some(sketch_id));
        }
    }
    Ok(plane_bindings)
}

fn corner_loop<'a>(
    corners: &[(&'a SketchInputEntity, Point2)],
    id: impl Fn(usize) -> Option<SketchEntityId>,
) -> Option<(Vec<CompactLine<'a>>, Vec<SketchEntityUse>)> {
    let lines = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .enumerate()
        .map(|(index, (&(start_marker, start), &(end_marker, end)))| {
            (start != end).then_some(())?;
            Some((id(index)?, start_marker, end_marker, start, end))
        })
        .collect::<Option<Vec<_>>>()?;
    let chain = lines
        .iter()
        .map(|(id, ..)| SketchEntityUse {
            entity: id.clone(),
            reversed: false,
        })
        .collect();
    Some((lines, chain))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactLoop {
    Rejected,
    Simple,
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
    let opposite =
        |a: f64, b: f64| Side::of_values([a, b], CROSSING_DISTANCE_TOLERANCE) == Side::Both;
    if segments.len() < 3
        || !segments.iter().all(|&(a, b)| {
            let (_, length) = side(a, b, a);
            length.is_finite() && length > CROSSING_DISTANCE_TOLERANCE
        })
    {
        return CompactLoop::Rejected;
    }
    let crossing = segments.iter().enumerate().any(|(index, &(a, b))| {
        index
            .checked_add(1)
            .and_then(|next| segments.get(next..))
            .is_some_and(|rest| {
                rest.iter().any(|&(c, d)| {
                    opposite(side(a, b, c).0, side(a, b, d).0)
                        && opposite(side(c, d, a).0, side(c, d, b).0)
                })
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

const MARKER_GEOMETRY_PLACEHOLDER: &str = "sldprt:marker-geometry:";
pub(super) const DEGENERATE_LINE_PLACEHOLDER: &str = "sldprt:marker-geometry:degenerate-line";
pub(super) const DEGENERATE_ARC_PLACEHOLDER: &str = "sldprt:marker-geometry:degenerate-arc";
const ARC_POINTS_PLACEHOLDER: &str = "sldprt:marker-geometry:arc-points";

fn marker_placeholder(geometry: &SketchGeometry) -> Option<&str> {
    let SketchGeometryDefinition::Native { native_kind } = geometry.definition() else {
        return None;
    };
    native_kind
        .as_str()
        .strip_prefix(MARKER_GEOMETRY_PLACEHOLDER)
}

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

#[derive(Debug, Default)]
pub(crate) struct HeldMarkerGeometry {
    handles: Vec<SketchEntity>,
    /// The entity the `sgSketch` record of a marker gives by point-record
    /// position when the marker reading leaves the marker unread, with the
    /// losses the marker charges when it takes that entity, by sketch and
    /// marker reference: a point record the record indexes is no marker of the
    /// marker's feature object, or the record's arc ends off its endpoint
    /// point records.
    listed: HashMap<(SketchId, String), HeldListedEntity>,
    chord_conflicts: HashMap<(SketchId, String), ChordConflict>,
    unchecked: HashMap<String, ChordConflict>,
    /// The spline that each marker's `sgSketch` spline record gives in the
    /// coordinates of a marker sketch, with its start and end there, by
    /// marker reference: it replaces a line that a later reading gives the
    /// marker between those two points.
    splines: HashMap<String, (HeldListedEntity, [Point2; 2])>,
    unresolved_reasons: HashMap<String, &'static str>,
    finalized: HashSet<SketchEntityId>,
    /// Each marker that the marker layouts skip and only its `sgSketch`
    /// record admits, whose record then gives no entity in its sketch, by
    /// sketch and marker reference, with the record's conflict where it
    /// states one.
    unread_admitted: Vec<((SketchId, String), Option<ChordConflict>)>,
    unbound_readings: Vec<UnboundMarkerReading>,
    pub(crate) outside_profile: HashSet<SketchEntityId>,
}

impl HeldMarkerGeometry {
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

pub(crate) struct Finalized {
    pub(crate) unbound_readings: Vec<UnboundMarkerReading>,
    pub(crate) outside_profile: HashSet<SketchEntityId>,
}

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
        let listed_read = marker_placeholder(&entity.geometry)
            .and(entity.native_ref.clone())
            .and_then(|marker| listed.remove(&(entity.sketch.clone(), marker)));
        if let Some(read) = listed_read {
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
        }
        let Some(placeholder) = marker_placeholder(&entity.geometry) else {
            continue;
        };
        let (role, code) = match placeholder {
            "1" => ("line-or-circle", SldprtLossCode::SketchHandleUnresolved),
            "2" | "arc-points" => ("arc", SldprtLossCode::SketchHandleUnresolved),
            "degenerate-line" => ("line-or-circle", SldprtLossCode::SketchLineDegenerate),
            "degenerate-arc" => ("arc", SldprtLossCode::SketchArcDegenerate),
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
            SldprtLossCode::SketchArcDegenerate => format!(
                "sketch {} entity {}: the centre and the two ends of {role} handle {marker} coincide, so that the arc has no extent; the entity keeps its marker role",
                entity.sketch,
                entity.id()
            ),
            _ => format!(
                "sketch {} entity {}: no line, circle, or arc geometry was admitted for {role} handle {marker}; record reason {}; the entity keeps its marker role",
                entity.sketch,
                entity.id(),
                unresolved_reasons.get(marker).copied().unwrap_or("sketch-record-unavailable")
            ),
        }).about(&entity.sketch).with_entity(entity.id().as_str()));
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
        )).about(&entity.sketch).with_entity(entity.id().as_str()));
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
        )).about(&sketch));
    }
    Finalized {
        unbound_readings,
        outside_profile,
    }
}

fn finalizes_planar<'a>(
    entities: impl IntoIterator<Item = &'a SketchEntity>,
    listed: impl Fn(&str) -> bool,
) -> bool {
    entities
        .into_iter()
        .all(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Native { .. } => {
                marker_placeholder(&entity.geometry).is_some()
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
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            continue;
        };
        candidates.push(Point2::new(u * scale, v * scale));
    }
    candidates
}

pub(crate) struct TerminalRelationCarriers<'a> {
    lane: &'a FeatureInputLane,
    classes_by_offset: HashMap<u64, &'a str>,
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
    pub(crate) texts: &'a mut Vec<crate::design_read::sketches::SketchText>,
}

#[derive(Clone, Copy)]
pub(crate) struct MarkerSources<'a> {
    pub(crate) histories: &'a [crate::records::FeatureHistory],
    pub(crate) lanes: &'a [FeatureInputLane],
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

fn walked_texts<'a>(
    context: super::lane_cache::CachedLaneContext<'_, 'a>,
    lane: &FeatureInputLane,
) -> &'a [crate::carchive::reader::WalkedText] {
    context
        .exact
        .map_or(&[], |exact| exact.slice(&lane.id, |walk| &walk.texts))
}

fn document_text<'a>(
    context: super::lane_cache::CachedLaneContext<'_, 'a>,
) -> Option<&'a crate::carchive::reader::DocumentText> {
    context.exact?.document_text.as_ref()
}

fn walked_text_id(lane: &FeatureInputLane, at: usize) -> Option<SketchEntityId> {
    let lane_key = lane.key();
    SketchEntityId::mint(format!(
        "sldprt:model:sketch-entity#markers:{lane_key}:text:{at}"
    ))
    .ok()
}

/// The path of `text` of the sketch of the feature with the number `feature`, where each character
/// has a position in the sketch.
fn text_path(
    text: &crate::carchive::reader::WalkedText,
    feature: Option<u32>,
    project: &dyn Fn([f64; 2]) -> Option<Point2>,
) -> Option<crate::design_read::sketches::SketchTextPath> {
    let crate::carchive::reader::WalkedEntity::SketchCurve {
        sketch,
        handle,
        slot,
    } = text.path.as_ref()?
    else {
        return None;
    };
    if feature != Some(*sketch) {
        return None;
    }
    let placed = text.characters.iter().map(|character| {
        let [x, y, _] = character.position;
        let [right, up, _] = character.normal;
        let (at, tip) = (project([x, y])?, project([x + right, y + up])?);
        let (u, v) = (tip.u - at.u, tip.v - at.v);
        let length = u.hypot(v);
        let normal = Vector3::new(u / length, v / length, 0.0);
        Some((at, FiniteVector3::new(normal)?))
    });
    let (characters, normals) = placed.collect::<Option<Vec<_>>>()?.into_iter().unzip();
    Some(crate::design_read::sketches::SketchTextPath {
        kind: super::relation_table::class_kind(handle)?,
        slot: *slot,
        characters,
        normals,
    })
}

fn place_walked_texts(
    (walked, document): (
        &[crate::carchive::reader::WalkedText],
        Option<&crate::carchive::reader::DocumentText>,
    ),
    lane: &FeatureInputLane,
    span: std::ops::Range<usize>,
    (sketch, feature): (&SketchId, Option<u32>),
    project: &dyn Fn([f64; 2]) -> Option<Point2>,
    texts: &mut Vec<crate::design_read::sketches::SketchText>,
) {
    for text in walked.iter().filter(|text| span.contains(&text.at)) {
        let Some(id) = walked_text_id(lane, text.at) else {
            continue;
        };
        if texts.iter().any(|placed| placed.id == id) {
            continue;
        }
        let own = text.format.as_ref().map(|own| (&own.font, own.size));
        let format = own.or_else(|| document.map(|font| (&font.font, font.size)));
        let format = format.map(|(font, size)| {
            let size = match size {
                crate::carchive::reader::TextSize::CapHeight(metres) => {
                    cadmpeg_ir::scalar::PositiveLength::new(metres * NATIVE_TO_IR)
                        .map_or(SketchTextSize::Unread, SketchTextSize::CapHeight)
                }
                crate::carchive::reader::TextSize::Points(points) => {
                    std::num::NonZeroU32::new(points)
                        .map_or(SketchTextSize::Unread, SketchTextSize::Points)
                }
            };
            (font.clone(), size)
        });
        let [x, y, _] = text.position;
        let anchor = (!text.on_path).then_some([x, y]).and_then(project);
        texts.push(crate::design_read::sketches::SketchText {
            id,
            sketch: sketch.clone(),
            content: text.content.clone(),
            format,
            anchor,
            path: text_path(text, feature, project),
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
    // The markers and records of a sketch object state coordinates of the sketch itself.
    let project_coordinates = |position: [f64; 2]| native_millimetres(position);
    let snapped = |point: Point2| located(quantize(point, QUANTUM).cells()?);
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
        (&mut plane_bindings, losses),
    );
    let node_positions = NodePositions::new(nodes);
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
            let Some((spline, ends)) = index_from_u64(marker.offset()).and_then(|offset| {
                let spline = listed_entity(
                    &lane.native_payload,
                    record_lists,
                    offset,
                    &|_| true,
                    &project_coordinates,
                    ChordTest::Required,
                    classes,
                )?
                .ok()
                .filter(|read| {
                    matches!(
                        read.geometry.definition(),
                        SketchGeometryDefinition::Nurbs { .. }
                    )
                })?;
                let [start, end] = spline.endpoints?.map(|at| {
                    point_coordinates(&lane.native_payload, at).and_then(project_coordinates)
                });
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
            cached.profile_objects().names()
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
        let marked_lists = lane.sketch_entities.iter();
        let marked_lists = marked_lists.filter(|marker| marker.feature_ref.is_some());
        let marked_lists = marked_lists.filter_map(|marker| index_from_u64(marker.offset()));
        let marked_lists = marked_lists.filter_map(|offset| record_lists.list_of(offset));
        let marked_lists = marked_lists.collect::<BTreeSet<_>>();
        let marker_offsets =
            SortedOffsets::new(lane.sketch_entities.iter().map(SketchInputEntity::offset));
        let feature_of_marker = lane.sketch_entities.iter();
        let feature_of_marker = feature_of_marker
            .map(|marker| (marker.offset(), marker.feature_ref.as_deref()))
            .collect::<HashMap<_, _>>();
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
                    .of_sketch(feature)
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
            let end = object_index
                .checked_add(1)
                .and_then(|next| objects.get(next))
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
            let object_markers = super::endpoints::coordinate_rosters::CoordinateRosters::new(
                object_markers,
                record_lists,
            );
            let object_marker_ids = object_markers
                .iter()
                .map(|marker| (marker.offset(), marker.id()))
                .collect::<HashMap<_, _>>();
            let own_lists = object_markers.iter();
            let own_lists = own_lists.filter_map(|marker| index_from_u64(marker.offset()));
            let own_lists = own_lists.filter_map(|offset| record_lists.list_of(offset));
            let own_lists = own_lists.collect::<BTreeSet<_>>();
            let in_own_list = |at: usize| {
                let list = record_lists.list_of(at);
                list.is_some_and(|list| own_lists.contains(&list))
            };
            let owns = |at: usize| {
                object_marker_ids.contains_key(&u64_from_index(at))
                    || (in_own_list(at) && !marker_offsets.contains(u64_from_index(at)))
            };
            let in_object = |at: usize| {
                let offset = u64_from_index(at);
                owns(at) || (start..end).contains(&offset) && !marker_offsets.contains(offset)
            };
            let reads_from_record = |marker: &SketchInputEntity| {
                index_from_u64(marker.offset())
                    .and_then(|offset| {
                        listed_entity(
                            &lane.native_payload,
                            record_lists,
                            offset,
                            &owns,
                            &|[u, v]: [f64; 2]| Some(Point2::new(u, v)),
                            ChordTest::Required,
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
            let lane_key = lane.key();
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
                                ChordTest::Required,
                                classes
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
                        (&sketch_id, native_feature.name.as_str()),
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
                        let sketch =
                            empty_sketch(sketch_id.clone(), native_feature, lane, frame, inward);
                        let transform = sketch_frame_marker_transform(&sketch, QUANTUM);
                        place_walked_texts(
                            (walked_texts, document_text(cached_context)),
                            lane,
                            start..end,
                            (&sketch_id, native_feature.source_value()),
                            &|position: [f64; 2]| transform?.place_native(position),
                            texts,
                        );
                        let mut sketch = sketch;
                        if let Some(shared) =
                            SharedObject::of(cached_context, lanes, lane, native_feature)
                        {
                            let place =
                                |position: [f64; 2]| transform?.place(native_cell(position));
                            let read = shared.entities(&sketch_id, native_feature.ordinal, &place);
                            let owner = (&sketch_id, native_feature.name.as_str());
                            losses.extend(shared.unread(&read, &place, owner));
                            let closed = marker_sketch_profiles(
                                ctx,
                                &read.entities,
                                |_| true,
                                &read.outside_profile,
                            )?;
                            sketch.profiles = SketchProfiles::try_from(closed).unwrap_or_default();
                            sketch_entities.extend(read.entities);
                            held_geometry.outside_profile.extend(read.outside_profile);
                        }
                        sketches.push(sketch);
                        plane_bindings.record(&sketch_id, binding);
                    }
                    nodes[feature_index].role = Role::Sketch(Some(sketch_id));
                }
                continue;
            }
            let stream_reading = bound_sketch.clone().filter(is_profile_stream_sketch);
            if let Some(read) = sketches.iter().find(|sketch| sketch.id == sketch_id) {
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
                        MarkerReading::Binds(_) | MarkerReading::Untested(_)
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
                    .is_some_and(|sketch| !is_compact_sketch(sketch))
            {
                continue;
            }
            let mut sketch = empty_sketch(sketch_id.clone(), native_feature, lane, frame, inward);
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
                            ChordTest::Required,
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
                    let project = |marker: &SketchInputEntity| {
                        project_coordinates(marker.coordinates_m?.get())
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
                        SketchInputKind::LineOrCircle | SketchInputKind::Arc
                            if index_from_u64(marker.offset()).is_some_and(|offset| {
                                record_lists.states_circle(&lane.native_payload, offset)
                            }) =>
                        {
                            SketchGeometry::native(native_kind)
                        }
                        SketchInputKind::Point | SketchInputKind::ConstrainedPoint => {
                            let point = project(marker).ok_or(MarkerGeometryFailure::Absent)?;
                            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                                position: point,
                            })
                            .ok()
                            .ok_or(MarkerGeometryFailure::Absent)?
                        }
                        SketchInputKind::LineOrCircle => {
                            let circle = read_circle(
                                &LINE_OR_CIRCLE_READERS,
                                &lane.native_payload,
                                marker,
                                &object_markers,
                            );
                            if let Some((center, radius)) = circle {
                                let center = project_coordinates(center)
                                    .ok_or(MarkerGeometryFailure::Absent)?;
                                circle_geometry(center, radius)?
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
                                            SketchGeometry::native(cadmpeg_core::nonblank_const!(
                                                DEGENERATE_LINE_PLACEHOLDER
                                            ))
                                        } else {
                                            return Err(MarkerGeometryFailure::Absent);
                                        }
                                    } else {
                                        line_geometry(start, end)?
                                    }
                                } else if let Some([start, end]) = {
                                    let readers = [
                                        extended_declared_inline_line_endpoints,
                                        extended_linked_inline_line_endpoints,
                                        extended_identity_inline_line_endpoints,
                                    ];
                                    let stored =
                                        |ends: [cadmpeg_ir::scalar::FiniteVector<2>; 2]| {
                                            ends.map(cadmpeg_ir::scalar::FiniteVector::get)
                                        };
                                    let mut endpoints = readers
                                        .iter()
                                        .find_map(|read| {
                                            read(&lane.native_payload, marker, &object_markers)
                                        })
                                        .map(stored);
                                    if endpoints.is_none() {
                                        let inferred = match inferred_points.get() {
                                            Some(inferred) => inferred,
                                            None => {
                                                let inferred = inferred_point_coordinates_by_index(
                                                    ctx,
                                                    lane,
                                                    native_feature.id.as_str(),
                                                    losses,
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
                                        .map(stored)
                                    })
                                } {
                                    let (Some(start), Some(end)) =
                                        (project_coordinates(start), project_coordinates(end))
                                    else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    line_geometry(start, end)?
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
                            let circle = read_circle(
                                &ARC_READERS,
                                &lane.native_payload,
                                marker,
                                &object_markers,
                            );
                            if let Some((center, radius)) = circle {
                                let center = project_coordinates(center)
                                    .ok_or(MarkerGeometryFailure::Absent)?;
                                circle_geometry(center, radius)?
                            } else if let (Some(point), Some(radius)) = (project(marker), {
                                coordinate_circle_radius(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                )
                                .or_else(|| {
                                    legacy_coordinate_circle_radius(
                                        &lane.native_payload,
                                        marker,
                                        &object_markers,
                                    )
                                })
                            }) {
                                circle_geometry(point, radius)?
                            } else if let (Some(center), Some((major_axis, major, minor))) = (
                                project(marker),
                                coordinate_ellipse_axes(
                                    &lane.native_payload,
                                    marker,
                                    &object_markers,
                                ),
                            ) {
                                let axis =
                                    quantize(Point2::new(major_axis[0], major_axis[1]), QUANTUM)
                                        .cells()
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
                            } else if let ([start, end], Some(point)) =
                                (endpoints.as_slice(), project(marker))
                            {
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
                                        return line_geometry(start, end);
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
                                    if let Some(center) = legacy_center {
                                        let center = project_coordinates(center)
                                            .ok_or(MarkerGeometryFailure::Absent)?;
                                        return minor_arc_geometry(start, end, center, QUANTUM)
                                            .ok_or(MarkerGeometryFailure::Absent);
                                    }
                                    let stored = |marker: &SketchInputEntity| {
                                        let [u, v] = marker.coordinates_m?.get();
                                        Some(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR))
                                    };
                                    let (Some(stored_start), Some(stored_end)) =
                                        (stored(endpoints[0]), stored(endpoints[1]))
                                    else {
                                        return Err(MarkerGeometryFailure::Absent);
                                    };
                                    if indexed_arc_uses_coordinate_center(
                                        &lane.native_payload,
                                        offset,
                                    ) {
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
                                        let [center_start, center_end] =
                                            if current_indexed_arc_reverses_center_sweep(
                                                &lane.native_payload,
                                                offset,
                                            ) {
                                                [stored_end, stored_start]
                                            } else {
                                                [stored_start, stored_end]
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
                                            let center = snapped(center)
                                                .ok_or(MarkerGeometryFailure::Absent)?;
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
                                    let candidates = collect_marker_arc_centers(
                                        &object_markers,
                                        endpoints[0].id(),
                                        endpoints[1].id(),
                                        NATIVE_TO_IR,
                                    );
                                    if let Some(center) = unique_arc_center_marker(
                                        stored_start,
                                        stored_end,
                                        &candidates,
                                        QUANTUM,
                                    ) {
                                        let center =
                                            snapped(center).ok_or(MarkerGeometryFailure::Absent)?;
                                        return minor_arc_geometry(start, end, center, QUANTUM)
                                            .ok_or(MarkerGeometryFailure::Absent);
                                    }
                                    if let Some([tu, tv]) =
                                        compact_bounded_curve_tangent(&lane.native_payload, offset)
                                    {
                                        let tangent = snapped(Point2::new(tu, tv))
                                            .ok_or(MarkerGeometryFailure::Absent)?;
                                        return tangent_bounded_curve(
                                            start,
                                            end,
                                            [tangent.u, tangent.v],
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
                                    .then_some(line_geometry(start, end)?)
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
                            marker_locus(&lane.native_payload, offset) != Some(Locus::Geometry)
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
                                let chord = if off_chord {
                                    ChordTest::Waived
                                } else {
                                    ChordTest::Required
                                };
                                let read = listed_entity(
                                    &lane.native_payload,
                                    record_lists,
                                    offset,
                                    &|_| true,
                                    &project_coordinates,
                                    chord,
                                    classes,
                                )?;
                                Some((offset, read.ok()?))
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
                                    )).about(&sketch_id),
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
            let own_curves = own_lists.iter();
            let own_curves = own_curves.flat_map(|&list| record_lists.curves_of(list));
            let own_curves = own_curves.filter(|&offset| {
                let offset = u64_from_index(offset);
                let owner = feature_of_marker.get(&offset);
                !object_marker_ids.contains_key(&offset)
                    && owner.is_none_or(|owner| *owner == Some(native_feature.id.as_str()))
            });
            let other_curves = record_lists.curves_in(start..end).filter(|&offset| {
                let list = record_lists.list_of(offset);
                !in_own_list(offset)
                    && !marker_offsets.contains(u64_from_index(offset))
                    && !list.is_some_and(|list| marked_lists.contains(&list))
            });
            for offset in own_curves.chain(other_curves) {
                let listed = match listed_entity(
                    &lane.native_payload,
                    record_lists,
                    offset,
                    &in_object,
                    &project_coordinates,
                    ChordTest::Required,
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
                    .map(|at| object_marker_ids.get(&u64_from_index(at)))
                    .map(|id| id.map(|id| (*id).to_owned()))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default();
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
                let mut entity = SketchEntity::new(entity_id, sketch_id.clone(), listed.geometry)
                    .with_read_construction(construction)
                    .with_endpoint_refs(endpoint_refs)
                    .with_center_ref(center_ref);
                entity.helper = helper_record(&lane.native_payload, record_lists, offset, classes);
                entity.list_record = Some(ListRecord {
                    lane: lane_key.to_owned(),
                    offset,
                });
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
                (&sketch_id, native_feature.name.as_str()),
            ));
            let listed_curves = listed_entities.values().any(|(geometry, _, _)| {
                !matches!(
                    geometry.definition(),
                    SketchGeometryDefinition::Point { .. }
                )
            });
            if let Some(rectangle) = encoded_rectangle.filter(|_| !listed_curves) {
                let corners = rectangle.map(|corner| project_coordinates([corner.u, corner.v]));
                if let [Some(first), Some(second), Some(third), Some(fourth)] = corners {
                    let entity_key = format!(
                        "sldprt:model:sketch-entity#markers:{lane_key}:{}",
                        native_feature.ordinal
                    );
                    draw_rectangle(
                        &lane.native_payload,
                        &object_markers,
                        [first, second, third, fourth],
                        (&sketch_id, &entity_key),
                        &mut projected,
                    );
                } else {
                    losses.push(crate::loss::SldprtLossCode::SketchMarkerRecordUnread.note(format!(
                        "Sketch {sketch_id} (feature {}): a corner of its rectangle lies outside the range of sketch coordinates, so the rectangle is not drawn",
                        native_feature.name,
                    )).about(&sketch_id));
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
            let assumed_three_point = resolve_connected_marker_arcs(&mut projected, QUANTUM);
            if assumed_three_point > 0 {
                losses.push(
                    crate::loss::SldprtLossCode::SketchMarkerReadingUntested.note(format!(
                        "sketch {sketch_id}: {assumed_three_point} connected marker-arc component(s) \
                         fitted a circle from three endpoints, which admits any non-collinear triple \
                         without an independent witness."
                    )).about(&sketch_id),
                );
            }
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
                ctx,
                &projected,
                |id| listed_entities.contains_key(id),
                &outside_profile,
            )?;
            sketch.profiles = SketchProfiles::try_from(closed).unwrap_or_default();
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
                        MarkerReading::Untested(placement) => {
                            sketch.placement = placement;
                            losses.push(crate::loss::SldprtLossCode::SketchMarkerReadingUntested.note(format!(
                                "sketch {sketch_id}: feature {feature} takes this sketch from its marker records in place of profile-stream sketch {stream}; the edges of the solid are too many to compare the two with them"
                            )).about(&sketch_id));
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
                    text.path = walked.and_then(|(walked, _)| {
                        text_path(walked, native_feature.source_value(), &project_coordinates)
                    });
                    text.outline = walked.and_then(|(walked, texts)| {
                        super::text_outline::curves(walked, texts, &project_coordinates)
                    });
                }
            }
            sketch_entities.extend(projected);
            place_walked_texts(
                (walked_texts, document_text(cached_context)),
                lane,
                start..end,
                (&sketch_id, native_feature.source_value()),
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
    let mut dropped = NamedCount::default();
    let mut off_plane = NamedCount::default();
    for (id, text) in &walked {
        match texts.iter().find(|placed| placed.id == *id) {
            None => dropped.push(id.as_str()),
            Some(placed) if placed.anchor.is_some() && text.position[2] != 0.0 => {
                off_plane.push(id.as_str());
            }
            Some(_) => {}
        }
    }
    if !off_plane.is_empty() {
        losses.push(
            crate::loss::SldprtLossCode::DesignSketchTextOffPlane.note(format!(
                "{} sketch texts store a position off the sketch plane; their anchor is the \
                 position's first two coordinates: {off_plane}",
                off_plane.count()
            )),
        );
    }
    if !dropped.is_empty() {
        losses.push(crate::loss::SldprtLossCode::SketchTextDropped.note(format!(
            "{} sketch texts are not transferred: no sketch the compact or marker pass keeps \
             holds them: {dropped}",
            dropped.count()
        )));
    }
    Ok(plane_bindings)
}

/// A sketch without entities. A u axis that leans out of the plane is levelled; a frame that gives
/// no plane leaves the placement unresolved.
fn empty_sketch(
    id: SketchId,
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
    frame: Option<(Point3, Vector3, Vector3)>,
    inward: bool,
) -> Sketch {
    let placement = frame.and_then(|(origin, normal, u_axis)| {
        let placed = |axis| SketchPlacement::try_resolved(origin, normal, axis).ok();
        placed(u_axis).or_else(|| {
            let axis = UnitVector3::normalized(normal)?;
            let level = axis.perpendicular_direction(u_axis)?;
            placed(*level.as_raw())
        })
    });
    Sketch {
        id,
        name: Some(feature.name.clone()),
        configuration: lane.configuration.clone(),
        placement: placement.map_or(SketchPlacement::Unresolved {}, |placement| {
            placement.with_inward_normal(inward)
        }),
        profiles: SketchProfiles::default(),
        native_ref: Some(lane.id.clone()),
    }
}

/// The circle of `marker` by the first of `readers` that reads one, in metres.
fn read_circle(
    readers: &[CircleReader],
    payload: &[u8],
    marker: &SketchInputEntity,
    markers: &[&SketchInputEntity],
) -> Option<([f64; 2], f64)> {
    readers
        .iter()
        .find_map(|read| read(payload, marker, markers))
}

type CircleReader = fn(&[u8], &SketchInputEntity, &[&SketchInputEntity]) -> Option<([f64; 2], f64)>;

const LINE_OR_CIRCLE_READERS: [CircleReader; 7] = [
    indexed_full_circle,
    compact_profile_full_circle,
    legacy_profile_radial_circle,
    compact_legacy_terminal_diameter_circle,
    compact_legacy_profile_full_circle,
    current_long_full_circle,
    wide_coordinate_roster_full_circle,
];

const ARC_READERS: [CircleReader; 5] = [
    indexed_full_circle,
    compact_profile_full_circle,
    extended_dimensioned_full_circle,
    current_long_full_circle,
    wide_coordinate_roster_full_circle,
];

/// The circle at `center`, in millimetres, with a radius in metres.
fn circle_geometry(center: Point2, radius: f64) -> Result<SketchGeometry, MarkerGeometryFailure> {
    let radius = Length::new(radius * NATIVE_TO_IR).ok_or(MarkerGeometryFailure::Absent)?;
    SketchGeometry::try_from(SketchGeometryDefinition::Circle { center, radius })
        .map_err(|_| MarkerGeometryFailure::Absent)
}

fn line_geometry(start: Point2, end: Point2) -> Result<SketchGeometry, MarkerGeometryFailure> {
    SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end })
        .map_err(|_| MarkerGeometryFailure::Absent)
}

/// Draws the four sides of an indexed rectangle in place of the curves of its line markers, and
/// moves the one point off the corners to the one corner without a point.
fn draw_rectangle(
    payload: &[u8],
    markers: &[&SketchInputEntity],
    corners: [Point2; 4],
    (sketch, id_prefix): (&SketchId, &str),
    projected: &mut Vec<SketchEntity>,
) {
    let mut rectangle_marker_refs = HashSet::new();
    for marker in markers {
        let Some(marker_id) = (|| {
            let offset = index_from_u64(marker.offset())?;
            compact_legacy_curve_endpoint_indices(payload, offset)
                .or_else(|| compact_legacy_code_one_line_endpoint_indices(payload, offset))
                .or_else(|| legacy_extended_rectangle_line_endpoints(payload, offset))
                .or_else(|| current_compact_rectangle_line_endpoints(payload, offset))
                .or_else(|| compact_legacy_rectangle_line_endpoints(payload, offset))
                .or_else(|| current_wide_rectangle_line_endpoints(payload, offset))?;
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
    let point_matches_corner = |point: Point2, corner: Point2| {
        same_dimension_length(point.u, corner.u) && same_dimension_length(point.v, corner.v)
    };
    let mut misplaced_points = projected.iter().enumerate().filter_map(|(index, entity)| {
        let SketchGeometryDefinition::Point { position } = *entity.geometry.definition() else {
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
        if let Ok(geometry) =
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position: corner })
        {
            projected[point].geometry = geometry;
        }
    }
    for entity in projected.iter_mut() {
        let SketchGeometryDefinition::Native { .. } = *entity.geometry.definition() else {
            continue;
        };
        let Some(marker) = entity
            .native_ref
            .as_deref()
            .and_then(|native| markers.iter().copied().find(|marker| marker.id() == native))
        else {
            continue;
        };
        let Some(endpoint) = legacy_extended_rectangle_diagonal_endpoint(payload, marker)
            .and_then(|end| native_millimetres(end.get()))
        else {
            continue;
        };
        let matching = corners
            .iter()
            .enumerate()
            .filter(|(_, corner)| {
                same_dimension_length(corner.u, endpoint.u)
                    && same_dimension_length(corner.v, endpoint.v)
            })
            .map(|(index, _)| index);
        let Some(index) = sole(matching) else {
            continue;
        };
        let Some(opposite) = index
            .checked_add(2)
            .and_then(|n| n.checked_rem(corners.len()))
            .and_then(|i| corners.get(i))
            .copied()
        else {
            continue;
        };
        if let Ok(geometry) = line_geometry(endpoint, opposite) {
            entity.geometry = geometry;
        }
    }
    for (index, start) in corners.iter().enumerate() {
        let Ok(entity_id) = SketchEntityId::mint(format!("{id_prefix}:rectangle:{index}")) else {
            continue;
        };
        let Some(end) = index
            .checked_add(1)
            .and_then(|n| n.checked_rem(corners.len()))
            .and_then(|i| corners.get(i))
            .copied()
        else {
            continue;
        };
        let Ok(geometry) = line_geometry(*start, end) else {
            continue;
        };
        projected.push(SketchEntity::new(entity_id, sketch.clone(), geometry));
    }
}

fn compact_sketch_id(lane_key: &str, ordinal: u32) -> Option<SketchId> {
    SketchId::mint(format!(
        "sldprt:model:sketch#{COMPACT_SKETCH_KIND}:{lane_key}:{ordinal}"
    ))
    .ok()
}

fn marker_sketch_id(lane_key: &str, ordinal: u32) -> Option<SketchId> {
    SketchId::mint(format!(
        "sldprt:model:sketch#{MARKER_SKETCH_KIND}:{lane_key}:{ordinal}"
    ))
    .ok()
}

fn marker_sketch_ordinal(id: &SketchId) -> Option<u32> {
    let prefix = format!("sldprt:model:sketch#{MARKER_SKETCH_KIND}:");
    id.as_str()
        .strip_prefix(prefix.as_str())?
        .rsplit_once(':')?
        .1
        .parse()
        .ok()
}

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

fn final_definition<'a>(
    entity: &'a SketchEntity,
    listed: impl Fn(&str) -> Option<&'a SketchGeometry>,
) -> &'a SketchGeometryKind {
    marker_placeholder(&entity.geometry)
        .and(entity.native_ref.as_deref())
        .and_then(&listed)
        .map_or_else(|| entity.geometry.definition(), SketchGeometry::definition)
}

fn forget_sketch_notes(losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>, sketch: &SketchId) {
    losses.retain(|loss| !loss.is_about(sketch));
}

fn forget_projection_notes(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    from: usize,
    sketch: &SketchId,
) {
    let mut charged = losses.split_off(from.min(losses.len()));
    forget_sketch_notes(&mut charged, sketch);
    losses.append(&mut charged);
}

fn marker_sketch_profiles(
    ctx: &DecodeContext<'_>,
    projected: &[SketchEntity],
    record_read: impl Fn(&SketchEntityId) -> bool,
    outside_profile: &HashSet<SketchEntityId>,
) -> Result<Vec<Vec<SketchEntityUse>>, ResourceLimit> {
    let curves = projected
        .iter()
        .filter(|entity| !outside_profile.contains(entity.id()))
        .filter(|entity| entity.helper != Some(Helper::Deleted))
        .collect::<Vec<_>>();
    let ends = spline_ends(ctx, curves.iter().copied())?;
    let closed = closed_marker_profiles(&curves, &ends);
    let read = curves
        .iter()
        .copied()
        .filter(|entity| record_read(entity.id()))
        .collect::<Vec<_>>();
    let read = closed_marker_profiles(&read, &ends);
    Ok(if read.len() > closed.len() {
        read
    } else {
        closed
    })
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
    outside_profile: &'a HashSet<SketchEntityId>,
    spline_ends: &'a HashMap<SketchEntityId, [Point2; 2]>,
}

/// What the sketch block profiles are read from.
pub(crate) struct SketchBlockSources<'a> {
    pub(crate) outside_profile: &'a HashSet<SketchEntityId>,
    pub(crate) histories: &'a [crate::records::FeatureHistory],
    pub(crate) lanes: &'a [FeatureInputLane],
}

pub(crate) fn project_sketch_block_profiles(
    ctx: &DecodeContext<'_>,
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    sources: &SketchBlockSources<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), ResourceLimit> {
    let &SketchBlockSources {
        outside_profile,
        histories,
        lanes,
    } = sources;
    // Only a sketch without stated profiles has them rebuilt from its curves.
    let unprofiled = sketches
        .iter()
        .filter(|sketch| sketch.profiles.is_empty())
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let ends = spline_ends(
        ctx,
        sketch_entities
            .iter()
            .filter(|entity| unprofiled.contains(&entity.sketch)),
    )?;
    let metadata = histories
        .iter()
        .map(|history| crate::history::classify::HistoryMetadata::new(&history.features))
        .collect::<Vec<_>>();
    let node_positions = NodePositions::new(nodes);
    for lane in lanes {
        for (history, metadata) in histories.iter().zip(&metadata) {
            let counted = history
                .features
                .iter()
                .filter(|feature| !metadata.contains(feature));
            let objects = FeatureObjects::among(counted, lane);
            let objects = objects.in_order();
            for (profile_position, &(_, native_profile)) in objects.iter().enumerate() {
                if !super::component_paths::is_profile_feature_object(native_profile) {
                    continue;
                }
                let Ok(explicit_children) = dissectable_child_sources(native_profile) else {
                    continue;
                };
                let Some(after_profile) = profile_position.checked_add(1) else {
                    continue;
                };
                let end = objects
                    .iter()
                    .enumerate()
                    .skip(after_profile)
                    .find(|(_, (_, feature))| !is_sketch_block_object(feature))
                    .map_or(objects.len(), |(index, _)| index);
                let Some(intervening) = objects.get(after_profile..end) else {
                    continue;
                };
                if !super::component_paths::profile_owns_intervening_sketch_blocks(
                    native_profile,
                    intervening.iter().map(|(_, feature)| *feature),
                ) {
                    continue;
                }
                let inferred_children = if explicit_children.is_none() {
                    let mut children = HashSet::new();
                    for (_, feature) in intervening.iter().filter(|(_, feature)| {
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
                let Some(children) = explicit_children.or(inferred_children) else {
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
                for (_, native_definition) in intervening.iter().filter(|(_, feature)| {
                    native_object_class(feature.input_class.as_deref().unwrap_or_default())
                        == NativeClassKind::SketchBlockDefinition
                }) {
                    let Some(source) = native_definition
                        .source_value()
                        .filter(|source| children.contains(source))
                    else {
                        continue;
                    };
                    let Some(definition_index) =
                        node_positions.first(native_definition.id.as_str())
                    else {
                        continue;
                    };
                    let Role::Block(Some(sketch_id)) = &nodes[definition_index].role else {
                        continue;
                    };
                    let Some(sketch) = sketches.iter().find(|sketch| sketch.id == *sketch_id)
                    else {
                        continue;
                    };
                    if sketch.native_ref.as_deref() != Some(lane.id.as_str()) {
                        continue;
                    }
                    block_sketches.insert(source, sketch_id.clone());
                    block_feature_ids
                        .insert(source, nodes[definition_index].id.as_str().to_owned());
                }
                if block_sketches.is_empty()
                    || (own_host.is_none() && block_sketches.len() != children.len())
                {
                    losses.push(
                        crate::loss::SldprtLossCode::DesignSketchBlockInstanceNative.note(format!(
                            "block profile sketch {} ({}) dropped because one or more block definitions were unread",
                            native_profile.id, native_profile.name
                        )),
                    );
                    continue;
                }

                let mut placed = Vec::new();
                let mut skipped_instances = Vec::new();
                for (_, native_instance) in intervening.iter().filter(|(_, feature)| {
                    native_object_class(feature.input_class.as_deref().unwrap_or_default())
                        == NativeClassKind::SketchBlockInstance
                }) {
                    let placement =
                        node_positions
                            .first(native_instance.id.as_str())
                            .and_then(|index| {
                                let node = &nodes[index];
                                let Role::Instance {
                                    block: Some((block_source, block)),
                                    placement: Some(transform),
                                    ..
                                } = &node.role
                                else {
                                    return None;
                                };
                                (block_feature_ids.get(block_source).map(String::as_str)
                                    == Some(block.as_str()))
                                .then(|| SketchBlockInstancePlacement {
                                    feature_id: node.id.as_str().to_owned(),
                                    block_source: *block_source,
                                    transform: *transform,
                                })
                            });
                    match placement {
                        Some(placement) => placed.push(placement),
                        None => skipped_instances.push(native_instance),
                    }
                }
                for skipped in &skipped_instances {
                    losses.push(
                        crate::loss::SldprtLossCode::DesignSketchBlockInstanceNative.note(format!(
                            "block instance {} ({}) left out of sketch {} because its definition or placement was unread",
                            skipped.id, skipped.name, native_profile.id
                        )),
                    );
                }
                let instances: Vec<_> = if own_host.is_some() {
                    placed
                        .into_iter()
                        .filter(|instance| BlockPlane::HOST.place(instance.transform).is_some())
                        .collect()
                } else if skipped_instances.is_empty() {
                    placed
                } else {
                    Vec::new()
                };
                let Some(first) = instances.first() else {
                    continue;
                };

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
                            outside_profile,
                            spline_ends: &ends,
                        },
                        BlockPlane::HOST,
                    );
                    if let Some(copies) = copies {
                        add_sketch_block_copies_to_host(&host, copies, sketches, sketch_entities);
                    }
                    continue;
                }
                let lane_key = lane.key();
                let sketch_text = format!(
                    "sldprt:model:sketch#{BLOCK_PROFILE_SKETCH_KEY}{lane_key}:{}",
                    native_profile.ordinal
                );
                let Ok(sketch_id) = SketchId::mint(sketch_text) else {
                    continue;
                };
                let Some(plane) = BlockPlane::of_first(first.transform) else {
                    continue;
                };
                let Some(assembled) = assemble_sketch_block_profile(
                    &SketchBlockProfileInput {
                        sketch_id: &sketch_id,
                        native_profile,
                        native_ref: &lane.id,
                        configuration: lane.configuration.as_deref(),
                        block_sketches: &block_sketches,
                        instances: &instances,
                        sketches,
                        sketch_entities,
                        outside_profile,
                        spline_ends: &ends,
                    },
                    plane,
                ) else {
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
    Ok(())
}

/// A `DissectableChildren` list with an entry that is no source, is zero or
/// repeats.
pub(super) struct UnreadChildList;

/// The sources that the `DissectableChildren` list of `feature` states. `None`
/// where the feature states no list.
pub(super) fn dissectable_child_sources(
    feature: &crate::records::Feature,
) -> Result<Option<HashSet<u32>>, UnreadChildList> {
    let Some(entries) = feature.dissectable_children() else {
        return Ok(None);
    };
    let mut values = HashSet::new();
    for entry in entries {
        match entry.parse::<u32>() {
            Ok(source) if source != 0 && values.insert(source) => {}
            _ => return Err(UnreadChildList),
        }
    }
    Ok(Some(values))
}

fn is_sketch_block_object(feature: &crate::records::Feature) -> bool {
    matches!(
        native_object_class(feature.input_class.as_deref().unwrap_or_default()),
        NativeClassKind::SketchBlockDefinition | NativeClassKind::SketchBlockInstance
    )
}

struct SketchBlockCopies {
    entities: Vec<SketchEntity>,
    profiles: Vec<Vec<SketchEntityUse>>,
}

fn assemble_sketch_block_profile(
    input: &SketchBlockProfileInput<'_>,
    plane: BlockPlane,
) -> Option<AssembledSketchBlockProfile> {
    let copies = assemble_sketch_block_copies(input, plane)?;
    if copies.profiles.is_empty() {
        return None;
    }
    let placement = SketchPlacement::try_resolved(plane.origin, plane.normal, plane.u_axis).ok()?;
    let Ok(profiles) = SketchProfiles::try_from(copies.profiles) else {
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
    let Ok(profiles) = SketchProfiles::try_from(chains) else {
        return;
    };
    sketch.profiles = profiles;
    sketch_entities.extend(copies.entities);
}

fn assemble_sketch_block_copies(
    input: &SketchBlockProfileInput<'_>,
    plane: BlockPlane,
) -> Option<SketchBlockCopies> {
    let mut assembled_profiles = Vec::new();
    let mut assembled_entities = Vec::new();
    for instance in input.instances {
        let copied = BlockCopy {
            transform: instance.transform,
            plane,
            placed: plane.place(instance.transform)?,
        };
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
            entity_ids.insert(entity.id(), (id, copied.reverses(&entity.geometry)));
        }
        for source_entity in &source_entities {
            if without_neutral_geometry.contains(source_entity.id()) {
                continue;
            }
            let (id, _) = entity_ids.get(source_entity.id())?;
            let geometry = copied.geometry(&source_entity.geometry)?;
            let mut entity = SketchEntity::new(id.clone(), input.sketch_id.clone(), geometry)
                .with_construction(source_entity.construction)
                .with_projection_instance(Some(instance.feature_id.clone()))
                .with_projection_source(source_entity.id().clone())
                .with_native_ref(source_entity.native_ref.clone())
                .with_geometry_ref(source_entity.geometry_ref.clone())
                .with_endpoint_refs(copied.endpoint_refs(source_entity))
                .with_center_ref(source_entity.center_ref.clone());
            if source_entity.construction_read() {
                entity.read_construction(source_entity.construction);
            }
            assembled_entities.push(entity);
        }
        let recovered_profiles = if source_sketch.profiles.is_empty() {
            let eligible = source_entities
                .iter()
                .copied()
                .filter(|entity| !input.outside_profile.contains(entity.id()))
                .collect::<Vec<_>>();
            Some(closed_marker_profiles_allowing_shared_endpoints(
                &eligible,
                input.spline_ends,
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
                let (id, reversed) = entity_ids.get(&use_.entity)?;
                assembled_profile.push(SketchEntityUse {
                    entity: id.clone(),
                    reversed: use_.reversed != *reversed,
                });
            }
            assembled_profiles.push(assembled_profile);
        }
    }
    Some(SketchBlockCopies {
        entities: assembled_entities,
        profiles: assembled_profiles,
    })
}

fn id_key(id: &str) -> &str {
    id.rsplit_once('#').map_or(id, |(_, key)| key)
}

struct BlockCopy {
    transform: Transform,
    plane: BlockPlane,
    placed: BlockInPlane,
}

impl BlockCopy {
    /// Whether the copy of `geometry` runs against the image of `geometry`:
    /// a mirror turns the counterclockwise sweep of an arc.
    fn reverses(&self, geometry: &SketchGeometry) -> bool {
        self.placed.mirrored
            && matches!(
                geometry.definition(),
                SketchGeometryDefinition::Arc { .. }
                    | SketchGeometryDefinition::Ellipse {
                        bounds: Some(_),
                        ..
                    }
            )
    }

    fn endpoint_refs(&self, source: &SketchEntity) -> Vec<String> {
        let mut refs = source.endpoint_refs.clone();
        if self.reverses(&source.geometry) {
            refs.reverse();
        }
        refs
    }

    fn geometry(&self, geometry: &SketchGeometry) -> Option<SketchGeometry> {
        let BlockInPlane {
            angle: rotation,
            scale,
            mirrored,
            ..
        } = self.placed;
        let length = |value: cadmpeg_ir::scalar::PositiveLength| {
            cadmpeg_ir::scalar::PositiveLength::new(value.get() * scale.get())
        };
        let point = |value: FinitePoint2| {
            let image = self
                .transform
                .apply_point(Point3::new(value.u, value.v, 0.0))?;
            self.plane.foot(image.get())
        };
        let turned = |value: Angle| -> Option<Angle> {
            Angle::new(if mirrored {
                rotation.get() - value.get()
            } else {
                value.get() + rotation.get()
            })
        };
        let sweep = |start: Angle, end: Angle| {
            if mirrored {
                (end, start)
            } else {
                (start, end)
            }
        };
        SketchGeometry::from_parts(match geometry.definition() {
            SketchGeometryDefinition::Point { position } => SketchGeometryDefinition::Point {
                position: point(*position)?,
            },
            SketchGeometryDefinition::Line { start, end } => SketchGeometryDefinition::Line {
                start: point(*start)?,
                end: point(*end)?,
            },
            SketchGeometryDefinition::Circle { center, radius } => {
                SketchGeometryDefinition::Circle {
                    center: point(*center)?,
                    radius: length(*radius)?,
                }
            }
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let (start, end) = sweep(*start_angle, *end_angle);
                SketchGeometryDefinition::Arc {
                    center: point(*center)?,
                    radius: length(*radius)?,
                    start_angle: turned(start)?,
                    end_angle: turned(end)?,
                }
            }
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => SketchGeometryDefinition::Ellipse {
                center: point(*center)?,
                major_angle: turned(*major_angle)?,
                radii: EllipseRadii {
                    major_radius: length(radii.major())?,
                    minor_radius: length(radii.minor())?,
                },
                bounds: match *bounds {
                    Some([start, end]) if mirrored => {
                        Some([Angle::new(-end.get())?, Angle::new(-start.get())?])
                    }
                    bounds => bounds,
                },
            },
            SketchGeometryDefinition::Nurbs { curve } => {
                let mut copied = curve.clone();
                copied
                    .try_map_control_points_in_place(|pole| point(pole).ok_or(()))
                    .ok()?;
                SketchGeometryDefinition::Nurbs { curve: copied }
            }
            SketchGeometryDefinition::Native { .. } => return None,
        })
        .ok()
    }
}

fn project_detached_legacy_config_sketches_with_cache(
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    sketch_entities: &mut Vec<SketchEntity>,
    native_features: &crate::records::HistoryFeatures<'_>,
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
    feature_frames: &HashMap<String, SupportFrame>,
    (plane_bindings, losses): (
        &mut PlaneBindings,
        &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ),
) {
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;

    for lane in lanes
        .iter()
        .filter(|lane| is_supplemental_config_lane(lane))
    {
        let cached = cache.and_then(|cache| cache.get(lane));
        let lane_key = lane.key();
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
                let SupportFrame { frame, binding } = feature_frames
                    .get(native_ref)
                    .copied()
                    .unwrap_or(detached_frame);
                let Ok(sketch_id) = SketchId::mint(format!(
                    "sldprt:model:sketch#{LEGACY_CONFIG_SKETCH_KIND}:{lane_key}:{}",
                    native_feature.ordinal
                )) else {
                    break 'feature_edit;
                };
                let sketch = empty_sketch(sketch_id, native_feature, lane, Some(frame), false);
                let project = |position: [f64; 2]| native_millimetres(position);

                let mut curves = markers
                    .iter()
                    .copied()
                    .filter(|marker| {
                        marker.coordinates_m.is_none()
                            && marker.kind() == SketchInputKind::LineOrCircle
                    })
                    .collect::<Vec<_>>();
                curves.sort_unstable_by_key(|marker| marker.offset());
                let hex =
                    legacy_config_hex_sketch(native_feature, &sketch, markers, &curves, &project);
                let projected = hex.or_else(|| {
                    legacy_config_collinear_sketch(
                        lane,
                        native_feature,
                        &sketch,
                        markers,
                        &curves,
                        &project,
                        losses,
                    )
                });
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
    curves: &[&SketchInputEntity],
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<(Sketch, Vec<SketchEntity>)> {
    let prepared = (|| {
        let unique_object = |object_index: u32| {
            sole(markers.iter().copied().filter(|marker| {
                marker.object_index() == Some(object_index) && marker.coordinates_m.is_some()
            }))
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
            sole(markers.iter().copied().filter(|marker| {
                marker.object_index().is_none()
                    && marker.coordinates_m.is_some_and(|coordinates| {
                        same_dimension_length(coordinates[0], 0.0)
                            && same_dimension_length(coordinates[1], 0.0)
                    })
            }))
        })?;
        let horizontal = [unique_object(4)?, unique_object(5)?];
        let vertical = [unique_object(7)?, unique_object(8)?];
        let circle = unique_object(15)?;
        let circle_radial = unique_object(17)?;
        let construction_radial = unique_object(16)?;
        let [horizontal_curve, vertical_curve, construction_circle, line0, line1, line2, line3, line4, line5] =
            curves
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
        let end = index
            .checked_add(1)
            .and_then(|n| n.checked_rem(vertices.len()))
            .and_then(|i| vertices.get(i))
            .copied()?;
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
    curves: &[&SketchInputEntity],
    project: &impl Fn([f64; 2]) -> Option<Point2>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<(Sketch, Vec<SketchEntity>)> {
    let prepared = (|| {
        let [negative_curve, first_curve, second_curve, third_curve] = curves else {
            return None;
        };
        let negative_offset = usize::try_from(negative_curve.offset()).ok()?;
        let negative_u =
            super::markers::tagged_point_body(&lane.native_payload, negative_offset, false)?.get()
                [0];
        if negative_offset
            .checked_add(66)
            .zip(negative_offset.checked_add(74))
            .and_then(|(s, e)| lane.native_payload.get(s..e))
            != Some(&0.0f64.to_le_bytes())
        {
            return None;
        }
        if negative_u >= 0.0 {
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
    let origins = markers
        .iter()
        .copied()
        .filter(|marker| marker.object_index().is_none())
        .filter_map(|marker| Some((marker, marker.coordinates_m?.get())))
        .collect::<Vec<_>>();
    let origin = origins
        .iter()
        .copied()
        .min_by_key(|(marker, _)| marker.offset())?;
    if origins.len() > 1 {
        losses.push(crate::loss::SldprtLossCode::SketchSecondReading.note(format!(
            "sketch {} ({}): {} markers without an object index; earliest marker offset {} is assumed as the collinear origin",
            sketch.id,
            native_feature.name,
            origins.len(),
            origin.0.offset()
        )).about(&sketch.id));
    }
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
    use super::{
        assemble_sketch_block_copies, assemble_sketch_block_profile, compact_linear_dimensions,
        HeldMarkerGeometry, MarkerSketchEntities, SketchBlockInstancePlacement,
        SketchBlockProfileInput, SortedOffsets,
    };
    use crate::classification::FeatureInputRelationFamily;
    use crate::design_read::nodes::{Node, Role};
    use crate::design_read::sketches::Sketch;
    use crate::design_read::sketches::SketchEntity;
    use crate::design_read::sketches::SketchEntityUse;
    use crate::design_read::sketches::SketchGeometry;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::design_read::sketches::{SketchPlacement, SketchProfiles};
    use crate::history::project::sketch::BlockPlane;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureSource;
    use crate::records::ObjectId;
    use crate::records::SketchInputEntity;
    use crate::records::SketchInputKind;
    use crate::records::{Feature, FeatureHistory, FeatureInputRelationInstance};
    use crate::stored::NATIVE_TO_IR;
    use crate::test_support::history::bare_feature;
    use crate::test_support::history::bare_lane;
    use crate::test_support::records::feature_node;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_test_support::bytes::push_fields;
    use cadmpeg_test_support::ids::mint;
    use std::collections::BTreeMap;
    use std::collections::HashMap;

    fn feature() -> Feature {
        Feature {
            xml_tag: "Sketch".into(),
            source_id: FeatureSource::from_value(30),
            ordinal: 30,
            name: "profile".into(),
            kind: "ProfileFeature".into(),
            ..bare_feature("feature")
        }
    }

    fn sketch_node(id: &str, name: &str, native: &str) -> Node {
        feature_node(
            cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar"),
            Some(name),
            native,
            Role::Sketch(None),
        )
    }

    fn sketch() -> Sketch {
        Sketch {
            id: mint::<SketchId>("synthetic:test:id#sketch"),
            name: Some("profile".into()),
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: SketchProfiles::default(),
            native_ref: Some("lane".into()),
        }
    }

    pub(super) fn project_compact(
        history: &FeatureHistory,
        lane: &FeatureInputLane,
        node: &Node,
    ) -> (
        Node,
        Vec<Sketch>,
        Vec<SketchEntity>,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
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
        let mut admitted = [node.clone()];
        super::project_compact_sketch_profiles(
            &service,
            &mut admitted,
            &mut sketches,
            &mut entities,
            std::slice::from_ref(history),
            std::slice::from_ref(lane),
            &mut losses,
        )
        .unwrap();
        let [node] = admitted;
        (node, sketches, entities, losses)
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
        push_fields(&mut payload, "00*24 f64:1.0 u16:4");
        for address in [3u32, 2, 1, 4] {
            payload.extend(address.to_le_bytes());
        }
        push_fields(
            &mut payload,
            "u32:1 u16:0 u32:6 ff*4 00*8 u32:5 u32:5 ff fe ff 00 00 00 ff*4",
        );
        let lane = FeatureInputLane {
            native_payload: payload.into(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: "lane#1".into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(30),
                value: "profile".into(),
            }],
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
            ..bare_lane("lane#1")
        };
        let feature = crate::design_read::nodes::Node {
            id: mint::<cadmpeg_ir::design::ids::FeatureId>("synthetic:test:id#profile-feature"),
            name: None,
            suppressed: false,
            native_ref: "feature".into(),
            role: crate::design_read::nodes::Role::Sketch(None),
            references: Vec::new(),
            repeats: None,
        };
        (history, lane, feature)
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
                coordinates_m.and_then(cadmpeg_ir::scalar::FiniteVector::new);
            constructed_marker.links = None;
            constructed_marker
        }
    }

    fn xorshift(state: &mut u64, bound: u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state % bound
    }

    #[test]
    fn a_spline_without_end_knots_is_turned_to_follow_the_line() {
        let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("synthetic:test:sketch#open");
        // The knots are not clamped: the curve runs from (0.5, 1) to (3.5, 1).
        let spline = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 2.0),
                Point2::new(4.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let line = SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(3.5, 1.0),
            end: Point2::new(0.5, 1.0),
        })
        .unwrap();
        let entity = |name: &str, geometry, refs: [&str; 2]| {
            SketchEntity::new(
                mint::<cadmpeg_ir::design::ids::SketchEntityId>(name),
                sketch.clone(),
                geometry,
            )
            .with_endpoint_refs(refs.map(str::to_owned).to_vec())
        };
        // The spline's point records stand in the order opposite to its curve.
        let entities = [
            entity("synthetic:test:entity#line", line, ["b", "a"]),
            entity(
                "synthetic:test:entity#spline",
                SketchGeometry::nurbs(spline),
                ["b", "a"],
            ),
        ];
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");

        let profiles = super::marker_sketch_profiles(
            &ctx,
            &entities,
            |_| true,
            &std::collections::HashSet::new(),
        )
        .expect("profile fixture fits service policy");

        assert_eq!(profiles.len(), 1);
        let turned = profiles[0]
            .iter()
            .map(|use_| use_.reversed)
            .collect::<Vec<_>>();
        assert_eq!(turned, [false, false]);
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
                scalars,
                relation_instances,
                ..bare_lane("lane")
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
            native_payload: vec![0; 64].into(),
            names: vec![crate::records::FeatureInputName {
                id: "name".into(),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 8,
                object_id: ObjectId::from_value(30),
                value: "label".into(),
            }],
            ..bare_lane(lane_id)
        };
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
            path: None,
        };
        let mut exact = ExactProfiles::default();
        crate::test_support::carchive::walk_of(&mut exact, lane_id).texts = vec![
            walked(4, TextSize::CapHeight(0.004), false),
            walked(20, TextSize::CapHeight(0.004), false),
            walked(30, TextSize::Points(0), true),
            walked(40, TextSize::CapHeight(-2.0), false),
            WalkedText {
                format: None,
                ..walked(41, TextSize::Points(0), false)
            },
        ];
        exact.document_text = Some(crate::carchive::reader::DocumentText {
            font: "Font B".to_owned(),
            size: TextSize::Points(18),
        });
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

        let sketch = mint::<SketchId>("sldprt:model:sketch#markers:1:30");
        assert_eq!(sketches.len(), 1);
        assert_eq!(sketches[0].id, sketch);
        let id = |at: usize| format!("sldprt:model:sketch-entity#markers:1:text:{at}");
        let [placed, on_path, unread, plain] = texts.as_slice() else {
            panic!("four placed texts: {texts:#?}")
        };
        let points = SketchTextSize::Points(18.try_into().unwrap());
        assert_eq!(plain.format, Some(("Font B".to_owned(), points)));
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
        let assembled = assemble_sketch_block_profile(
            &SketchBlockProfileInput {
                sketch_id: &read.sketches[0].id,
                native_profile: &feature(),
                native_ref: "lane",
                configuration: None,
                block_sketches: &HashMap::from([(23, source_id)]),
                instances: &instances,
                sketches: &[source],
                sketch_entities: &[first, second, third],
                outside_profile: &std::collections::HashSet::new(),
                spline_ends: &HashMap::new(),
            },
            BlockPlane::of_first(instances[0].transform).unwrap(),
        )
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
        let source_id = mint::<SketchId>("synthetic:test:id#source-sketch");
        let curve_id = mint::<SketchEntityId>("synthetic:test:id#source-curve");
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
        let assembled_id = mint::<SketchId>("synthetic:test:id#assembled-sketch");
        let native = feature();
        let sketches = [source];
        let assembled = assemble_sketch_block_profile(
            &SketchBlockProfileInput {
                sketch_id: &assembled_id,
                native_profile: &native,
                native_ref: "lane",
                configuration: None,
                block_sketches: &sources,
                instances: &instances,
                sketches: &sketches,
                sketch_entities: &entities,
                outside_profile: &std::collections::HashSet::new(),
                spline_ends: &HashMap::new(),
            },
            BlockPlane::of_first(instances[0].transform).unwrap(),
        )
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
    fn copies_of_arcs_end_at_the_images_of_their_ends() {
        let block = mint::<SketchId>("synthetic:test:id#block-sketch");
        let angle = |value| cadmpeg_ir::scalar::Angle::new(value).unwrap();
        let center = Point2::new(1.0, 2.0);
        let arc = SketchGeometry::try_from(SketchGeometryDefinition::Arc {
            center,
            radius: Length::new(3.0).unwrap(),
            start_angle: angle(0.2),
            end_angle: angle(1.7),
        });
        let ellipse = SketchGeometry::try_from(SketchGeometryDefinition::Ellipse {
            center,
            major_angle: angle(0.4),
            radii: crate::design_read::sketches::EllipseRadii {
                major_radius: Length::new(3.0).unwrap(),
                minor_radius: Length::new(1.5).unwrap(),
            },
            bounds: Some([angle(0.2), angle(1.7)]),
        });
        let ends = |geometry: &SketchGeometry| match geometry.definition() {
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => [start_angle, end_angle].map(|at| {
                let (sin, cos) = at.get().sin_cos();
                [center.u + radius.get() * cos, center.v + radius.get() * sin]
            }),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                bounds: Some(bounds),
            } => bounds.map(|at| {
                let (sin, cos) = at.get().sin_cos();
                let (along, across) = (radii.major().get() * cos, radii.minor().get() * sin);
                let (sin, cos) = major_angle.get().sin_cos();
                [
                    center.u + along * cos - across * sin,
                    center.v + along * sin + across * cos,
                ]
            }),
            _ => panic!("an arc"),
        };
        for (rows, mirrored) in [
            (
                [
                    [0.0, -2.0, 0.0, 5.0],
                    [2.0, 0.0, 0.0, 1.0],
                    [0.0, 0.0, 2.0, 0.0],
                ],
                false,
            ),
            (
                [
                    [0.0, 1.0, 0.0, 5.0],
                    [1.0, 0.0, 0.0, 1.0],
                    [0.0, 0.0, -1.0, 0.0],
                ],
                true,
            ),
        ] {
            for geometry in [arc.clone().unwrap(), ellipse.clone().unwrap()] {
                let curve = mint::<SketchEntityId>("synthetic:test:id#curve");
                let source = Sketch {
                    id: block.clone(),
                    profiles: vec![vec![SketchEntityUse {
                        entity: curve.clone(),
                        reversed: false,
                    }]]
                    .try_into()
                    .unwrap(),
                    ..sketch()
                };
                let entity = SketchEntity::new(curve, block.clone(), geometry.clone())
                    .with_endpoint_refs(vec!["start".into(), "end".into()]);
                let copies = assemble_sketch_block_copies(
                    &SketchBlockProfileInput {
                        sketch_id: &sketch().id,
                        native_profile: &feature(),
                        native_ref: "lane",
                        configuration: None,
                        block_sketches: &HashMap::from([(23, block.clone())]),
                        instances: &[SketchBlockInstancePlacement {
                            feature_id: "synthetic:test:id#instance".into(),
                            block_source: 23,
                            transform: Transform::affine(rows).unwrap(),
                        }],
                        sketches: &[source],
                        sketch_entities: &[entity],
                        outside_profile: &std::collections::HashSet::new(),
                        spline_ends: &HashMap::new(),
                    },
                    BlockPlane::HOST,
                )
                .unwrap();
                let [copy] = copies.entities.as_slice() else {
                    panic!("one copy")
                };
                let mut expected = ends(&geometry).map(|[u, v]| {
                    [
                        rows[0][0] * u + rows[0][1] * v + rows[0][3],
                        rows[1][0] * u + rows[1][1] * v + rows[1][3],
                    ]
                });
                let mut refs = ["start", "end"];
                if mirrored {
                    expected.reverse();
                    refs.reverse();
                }
                let actual = ends(&copy.geometry);
                for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
                    assert!((actual - expected).abs() < 1.0e-9, "{actual} {expected}");
                }
                assert_eq!(copy.endpoint_refs, refs);
                assert_eq!(copies.profiles[0][0].reversed, mirrored);
            }
        }
    }

    #[test]
    fn a_block_copy_keeps_curves_outside_the_profile_out_of_recovered_profiles() {
        let block = mint::<SketchId>("synthetic:test:id#outside-block");
        let source = Sketch {
            id: block.clone(),
            profiles: SketchProfiles::default(),
            ..sketch()
        };
        let corners = [
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 5.0),
            Point2::new(0.0, 5.0),
        ];
        let entities = (0..4)
            .map(|index| {
                let id = mint::<SketchEntityId>(&format!("synthetic:test:id#side-{index}"));
                let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: corners[index],
                    end: corners[(index + 1) % 4],
                })
                .unwrap();
                SketchEntity::new(id, block.clone(), geometry)
            })
            .collect::<Vec<_>>();
        let outside = entities
            .iter()
            .map(|entity| entity.id().clone())
            .collect::<std::collections::HashSet<_>>();
        let copies = assemble_sketch_block_copies(
            &SketchBlockProfileInput {
                sketch_id: &sketch().id,
                native_profile: &feature(),
                native_ref: "lane",
                configuration: None,
                block_sketches: &HashMap::from([(23, block)]),
                instances: &[SketchBlockInstancePlacement {
                    feature_id: "synthetic:test:id#instance".into(),
                    block_source: 23,
                    transform: Transform::identity(),
                }],
                sketches: &[source],
                sketch_entities: &entities,
                outside_profile: &outside,
                spline_ends: &HashMap::new(),
            },
            BlockPlane::HOST,
        )
        .unwrap();
        assert_eq!(copies.entities.len(), 4);
        assert!(copies.profiles.is_empty(), "{:?}", copies.profiles);
    }

    #[test]
    fn a_damaged_sibling_block_keeps_the_readable_instance_and_charges_a_loss() {
        use crate::test_support::records::history_feature;
        let host_id = mint::<SketchId>("synthetic:test:id#host");
        let good_id = mint::<SketchId>("synthetic:test:id#good-block");
        let lane = FeatureInputLane {
            names: vec![
                crate::records::FeatureInputName {
                    id: "n0".into(),
                    parent: "lane".into(),
                    ordinal: 0,
                    offset: 10,
                    object_id: crate::records::ObjectId::try_from(1).ok(),
                    value: "Host".into(),
                },
                crate::records::FeatureInputName {
                    id: "n1".into(),
                    parent: "lane".into(),
                    ordinal: 1,
                    offset: 20,
                    object_id: crate::records::ObjectId::try_from(2).ok(),
                    value: "GoodDef".into(),
                },
                crate::records::FeatureInputName {
                    id: "n2".into(),
                    parent: "lane".into(),
                    ordinal: 2,
                    offset: 30,
                    object_id: crate::records::ObjectId::try_from(3).ok(),
                    value: "BadDef".into(),
                },
                crate::records::FeatureInputName {
                    id: "n3".into(),
                    parent: "lane".into(),
                    ordinal: 3,
                    offset: 40,
                    object_id: crate::records::ObjectId::try_from(4).ok(),
                    value: "GoodInst".into(),
                },
                crate::records::FeatureInputName {
                    id: "n4".into(),
                    parent: "lane".into(),
                    ordinal: 4,
                    offset: 50,
                    object_id: crate::records::ObjectId::try_from(5).ok(),
                    value: "BadInst".into(),
                },
            ],
            ..crate::test_support::history::bare_lane("lane")
        };
        let mut host_feature =
            history_feature("host", "Host", "Profile", Some("moProfileFeature_c"));
        host_feature.source_id = crate::records::FeatureSource::from_value(1);
        host_feature.properties.insert(
            cadmpeg_core::nonblank_const!("DissectableChildren"),
            "2,3".into(),
        );
        let mut good_def =
            history_feature("good-def", "GoodDef", "Block", Some("moSketchBlockDef_c"));
        good_def.source_id = crate::records::FeatureSource::from_value(2);
        let mut bad_def = history_feature("bad-def", "BadDef", "Block", Some("moSketchBlockDef_c"));
        bad_def.source_id = crate::records::FeatureSource::from_value(3);
        let mut good_inst =
            history_feature("good-inst", "GoodInst", "Inst", Some("moSketchBlockInst_c"));
        good_inst.source_id = crate::records::FeatureSource::from_value(4);
        let mut bad_inst =
            history_feature("bad-inst", "BadInst", "Inst", Some("moSketchBlockInst_c"));
        bad_inst.source_id = crate::records::FeatureSource::from_value(5);
        let history = crate::test_support::history::history(vec![
            host_feature,
            bad_def,
            good_def,
            good_inst,
            bad_inst,
        ]);
        let fid = |name: &str| {
            mint::<cadmpeg_ir::design::ids::FeatureId>(&format!("synthetic:test:id#{name}"))
        };
        let node = |name: &str, role: Role| Node {
            id: fid(name),
            name: Some(name.into()),
            suppressed: false,
            native_ref: name.into(),
            role,
            references: Vec::new(),
            repeats: None,
        };
        let mut nodes = vec![
            node("host", Role::Sketch(Some(host_id.clone()))),
            node("good-def", Role::Block(Some(good_id.clone()))),
            node("bad-def", Role::Block(None)),
            node(
                "good-inst",
                Role::Instance {
                    block: Some((2, fid("good-def"))),
                    host: Some(fid("host")),
                    origin: None,
                    placement: Some(Transform::identity()),
                },
            ),
            node(
                "bad-inst",
                Role::Instance {
                    block: Some((3, fid("bad-def"))),
                    host: Some(fid("host")),
                    origin: None,
                    placement: Some(Transform::identity()),
                },
            ),
        ];
        let good_line = SketchEntity::new(
            mint::<SketchEntityId>("synthetic:test:id#good-line"),
            good_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(5.0, 0.0),
            })
            .unwrap(),
        );
        let mut sketches = vec![
            Sketch {
                id: host_id,
                native_ref: Some("lane".into()),
                ..sketch()
            },
            Sketch {
                id: good_id,
                native_ref: Some("lane".into()),
                profiles: vec![vec![SketchEntityUse {
                    entity: good_line.id().clone(),
                    reversed: false,
                }]]
                .try_into()
                .unwrap(),
                ..sketch()
            },
        ];
        let mut entities = vec![good_line];
        let mut losses = Vec::new();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("profile fixture fits service policy");
        super::project_sketch_block_profiles(
            &ctx,
            &mut nodes,
            &mut sketches,
            &mut entities,
            &super::SketchBlockSources {
                outside_profile: &std::collections::HashSet::new(),
                histories: &[history],
                lanes: &[lane],
            },
            &mut losses,
        )
        .expect("profile fixture fits service policy");
        assert!(
            entities
                .iter()
                .any(|entity| entity.projection_instance() == Some("synthetic:test:id#good-inst")),
            "readable instance should receive copies"
        );
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::SldprtLossCode::DesignSketchBlockInstanceNative.kind()
                    && loss.message.contains("bad-inst")
            }),
            "{losses:?}"
        );
    }

    #[test]
    fn multiple_null_index_collinear_origins_take_the_first_and_charge_a_loss() {
        let mut payload = vec![0u8; 80];
        payload[56..58].copy_from_slice(&[0x1e, 0x00]);
        payload[58..66].copy_from_slice(&(-0.005f64).to_le_bytes());
        payload[66..74].copy_from_slice(&0.0f64.to_le_bytes());
        let lane = FeatureInputLane {
            native_payload: payload.into(),
            ..crate::test_support::history::bare_lane("lane")
        };
        let curve = |id: &str, offset: u64| {
            crate::test_support::sketch_records::unstated_marker(
                id,
                "feature",
                0,
                offset,
                SketchInputKind::LineOrCircle,
                None,
            )
        };
        let point = |id: &str, index: Option<u32>, offset: u64, u: f64| {
            let mut marker = crate::test_support::sketch_records::unstated_marker(
                id,
                "feature",
                0,
                offset,
                SketchInputKind::Point,
                Some([u, 0.0]),
            );
            marker.object_index = index;
            marker
        };
        let c = [
            curve("c0", 0),
            curve("c1", 1),
            curve("c2", 2),
            curve("c3", 3),
        ];
        let p = [
            point("o1", None, 10, 0.0),
            point("o2", None, 20, 0.001),
            point("p18", Some(18), 30, 0.002),
            point("p19", Some(19), 40, 0.004),
            point("p21", Some(21), 50, 0.006),
        ];
        let curve_refs = c.iter().collect::<Vec<_>>();
        let marker_refs = p.iter().collect::<Vec<_>>();
        let mut losses = Vec::new();
        let projected = super::legacy_config_collinear_sketch(
            &lane,
            &feature(),
            &sketch(),
            &marker_refs,
            &curve_refs,
            &|pos| super::native_millimetres(pos),
            &mut losses,
        );
        assert!(projected.is_some());
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::SldprtLossCode::SketchSecondReading.kind()
                    && loss.message.contains("offset 10")
            }),
            "{losses:?}"
        );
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

#[cfg(test)]
mod nested_tests;
