// SPDX-License-Identifier: Apache-2.0
//! Record shadow-layer structs and their `ContainerScan` mappers, moved
//! verbatim from `decode.rs`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::sha256;
use serde::Serialize;

use crate::curve::{FcCurveCoordinateToken, FcCurveOpaqueSpan};
use crate::surface::{
    SurfaceParameterOpaqueSpan, SurfaceParameterScalar, SurfaceParameterScalarFrame,
};

pub(super) mod double_xar;

use crate::container::ContainerScan;
use crate::feature::definitions::{FeatureRelationTable, ScalarLane, VariableType};
use crate::feature::entity::loop_boundary_surface;
use crate::feature::rows::loop_history_prior_loop;
use crate::feature::schema::SchemaClass;

use super::coverage::{source_section_ref, surface_family, surface_variant};
use super::curve_expressions::curve_expression_record_id;
use super::expanded::{affected_kind, extent_source, half_edge_ref};
use super::feature_history::round::replayed_torus_minor_radius;
use super::native_records::{
    CreoConeHalfAngleOverride, CreoCurveExpressionAssignment, CreoCurveExpressionEquation,
    CreoCurveExpressionLine, CreoCurveExpressionLocalSystem, CreoCurveExpressionSolveBlock,
    CreoFeatureFieldValue, CreoFeatureOperationState, CreoFeatureOutline,
    CreoFeatureParameterFrame, CreoHalfEdgeRef, CreoOperationNameRecord, CreoPlaneEnvelope,
    CreoPositionalConeFrame, CreoPositionalCylinderFrame, CreoPositionalTorusFrame,
    CreoSketchBoundedCurveSegment, CreoSketchCenteredLineSegment, CreoSketchCircleSegment,
    CreoSketchConicSegment, CreoSketchDimension, CreoSketchDimensionReference,
    CreoSketchDimensionReferenceTable, CreoSketchEquation, CreoSketchOpaqueSegment,
    CreoSketchOrderRow, CreoSketchPointSegment, CreoSketchPointState,
    CreoSketchReferenceLineSegment, CreoSketchRelation, CreoSketchRelationTriple,
    CreoSketchSavedEntity, CreoSketchSection3d, CreoSketchSectionOrientation,
    CreoSketchSectionPoint, CreoSketchSegment, CreoSketchSkamp, CreoSketchSkampItem,
    CreoSketchTableHeader, CreoSketchTrimEntity, CreoSketchTrimVertex, CreoSketchVariable,
    CreoTabulatedCylinderFrame, CreoTorusOutlineFrame, CreoTorusRadiusOverrides,
    CreoType26FiveCoordinateEnvelope, CreoType26SplitCoordinateEnvelope, ProjectSeq,
};
use super::sketch::coordinates::resolved_section_coordinates;
use super::sketch::equations_scalar::section_scalar_values_with_coordinates;
use super::sketch::radii::section_radii_with_coordinates;
use super::sketch_ids::{
    binary_flag_value, definition_id_counts, definition_scoped_id,
    feature_definition_has_sketch_design, model_sketch_id_with_counts, sketch_table_headers,
};

#[derive(Serialize)]
pub(super) struct CreoSketchRecord<'a> {
    pub(super) id: String,
    definition_id: u32,
    owner_feature_id: Option<u32>,
    pub(super) source_section: String,
    pub(super) offset: usize,
    section_3d: Option<CreoSketchSection3d<'a>>,
    table_headers: Vec<CreoSketchTableHeader>,
    section_points: Vec<CreoSketchSectionPoint>,
    solved_external_ids: Vec<u32>,
    variables: Vec<CreoSketchVariable>,
    equations: Vec<CreoSketchEquation>,
    segments: Vec<CreoSketchSegment<&'static str, [u32; 2]>>,
    circle_segments: Vec<CreoSketchCircleSegment>,
    point_segments: Vec<CreoSketchPointSegment>,
    centered_line_segments: Vec<CreoSketchCenteredLineSegment>,
    reference_line_segments: Vec<CreoSketchReferenceLineSegment>,
    bounded_curve_segments: Vec<CreoSketchBoundedCurveSegment>,
    conic_segments: Vec<CreoSketchConicSegment>,
    opaque_segments: Vec<CreoSketchOpaqueSegment>,
    trim_entities: Vec<CreoSketchTrimEntity>,
    trim_vertices: Vec<CreoSketchTrimVertex>,
    order_rows: Vec<CreoSketchOrderRow>,
    saved_entities: Vec<CreoSketchSavedEntity<'a>>,
    dimensions: Vec<CreoSketchDimension>,
    relations: Vec<CreoSketchRelation>,
    skamps: Vec<CreoSketchSkamp>,
    relation_triples: Vec<CreoSketchRelationTriple>,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureDefinitionRecord<'a> {
    pub(super) id: String,
    definition_id: u32,
    owner_feature_id: Option<u32>,
    sketch_segment_count: usize,
    dimension_count: usize,
    section_profiles: Vec<CreoDefinitionProfile>,
    pub(super) source_section: &'a str,
    body: NativeBytes<&'a [u8]>,
    parameter_frames: Vec<CreoFeatureParameterFrame<'a>>,
    outlines: Vec<CreoFeatureOutline<'a>>,
    pub(super) offset: usize,
}

#[derive(Serialize)]
struct CreoDefinitionProfile {
    owner_feature_id: Option<u32>,
    sketch: String,
    normal: [f64; 3],
}

#[derive(Serialize)]
pub(super) struct CreoCurveExpressionRecord<'a> {
    pub(super) id: String,
    entity_type: &'static str,
    entity_id: u32,
    backup: bool,
    local_system: Option<CreoCurveExpressionLocalSystem<'a>>,
    lines: Vec<CreoCurveExpressionLine<'a>>,
    assignments: Vec<CreoCurveExpressionAssignment<'a>>,
    solve_blocks: Vec<CreoCurveExpressionSolveBlock<'a>>,
    unresolved_solve_control: bool,
    prohibited_constructs: &'a [String],
}

#[derive(Debug, Serialize)]
pub(super) struct CreoFeatureReferenceNameRecord {
    pub(super) id: String,
    owner_feature_id: u32,
    name: String,
    name_bytes: NativeBytes<Vec<u8>>,
    own_reference_id: u32,
    reference_type: u32,
    pub(super) offset: usize,
}

pub(super) struct CreoFamilyTableRecord {
    pointer: crate::container::FamilyTablePointer,
    pub(super) offset: usize,
}

impl CreoFamilyTableRecord {
    pub(super) const ID: &'static str = "creo:family_info:driver_table#root";
}

impl Serialize for CreoFamilyTableRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("CreoFamilyTableRecord", 4)?;
        record.serialize_field("id", Self::ID)?;
        let (kind, entity_id) = match self.pointer {
            crate::container::FamilyTablePointer::Null => ("null", None),
            crate::container::FamilyTablePointer::Entity(id) => ("entity_reference", Some(id)),
        };
        record.serialize_field("pointer_kind", kind)?;
        record.serialize_field("table_entity_id", &entity_id)?;
        record.serialize_field("offset", &self.offset)?;
        record.end()
    }
}

#[derive(Serialize)]
pub(super) struct CreoFeatureEntityRecord<'a> {
    pub(super) id: String,
    entity_id: u32,
    type_byte: u8,
    name: &'a str,
    pub(super) offset: usize,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureEntityReferenceRecord {
    pub(super) id: String,
    source_entity_id: Option<u32>,
    target_entity_id: u32,
    target_resolved: bool,
    pub(super) offset: usize,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureEntityTableRecord {
    pub(super) id: String,
    owner_feature_id: u32,
    table_class_id: u32,
    entry_ids: Vec<u32>,
    entries: Vec<CreoFeatureEntityTableEntryRecord>,
    surface_ids: Vec<u32>,
    non_surface_entity_ids: Vec<u32>,
    pub(super) offset: usize,
}

#[derive(Serialize)]
struct CreoFeatureEntityTableEntryRecord {
    entity_id: u32,
    class_id: u32,
    source_entity_id: Option<u32>,
    related_entity_id: Option<u32>,
    related_entity_state: Option<u8>,
    loop_head_id: Option<u32>,
    loop_tail_id: Option<u32>,
    prefixed: bool,
    offset: usize,
    end_offset: usize,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureGeometryTableRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    #[serde(flatten, serialize_with = "serialize_geometry_table_kind")]
    kind: &'a crate::feature::rows::FeatureGeometryTableKind,
    declared_count: u32,
    entity_class_id: u32,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

fn serialize_geometry_table_kind<S: serde::Serializer>(
    kind: &crate::feature::rows::FeatureGeometryTableKind,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use crate::feature::rows::FeatureGeometryTableKind;
    use serde::ser::SerializeMap;
    let name = match kind {
        FeatureGeometryTableKind::EdgeIds => "edge_ids",
        FeatureGeometryTableKind::LoopIds => "loop_ids",
        FeatureGeometryTableKind::Boundaries => "boundaries",
        FeatureGeometryTableKind::UsedBodies => "used_bodies",
        FeatureGeometryTableKind::GeometryLists => "geometry_lists",
        FeatureGeometryTableKind::DatumIds(_) => "datum_ids",
    };
    let mut map = serializer.serialize_map(Some(2))?;
    map.serialize_entry("kind", name)?;
    map.serialize_entry("entry_ids", &kind.datum_ids())?;
    map.end()
}

#[derive(Serialize)]
pub(super) struct CreoFeatureLoopHistoryEntryRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    ordinal: u32,
    loop_id: u32,
    lo_subtype: Option<u32>,
    operands: [Option<u32>; 3],
    lo_type: Option<u32>,
    boundary_surface_id: Option<u32>,
    prior_loop_id: Option<u32>,
    #[serde(serialize_with = "serialize_loop_history_fields")]
    field_bytes: &'a crate::feature::rows::FeatureLoopHistoryEntry,
    #[serde(flatten, serialize_with = "serialize_loop_history_boundary")]
    boundary: &'a crate::feature::rows::FeatureLoopHistoryBoundary,
    pub(super) offset: usize,
    end_offset: usize,
    pub(super) source_section: &'a str,
}

fn serialize_loop_history_fields<S: serde::Serializer>(
    entry: &crate::feature::rows::FeatureLoopHistoryEntry,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(entry.fields().map(NativeBytes::from))
}

fn serialize_loop_history_boundary<S: serde::Serializer>(
    boundary: &crate::feature::rows::FeatureLoopHistoryBoundary,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use crate::feature::rows::FeatureLoopHistoryBoundary;
    use serde::ser::SerializeMap;
    let (boundary, reference) = match boundary {
        FeatureLoopHistoryBoundary::CompoundClose => ("compound_close", None),
        FeatureLoopHistoryBoundary::ReferenceContinue(reference) => {
            ("reference_continue", Some(*reference))
        }
        FeatureLoopHistoryBoundary::ReferenceFinal(reference) => {
            ("reference_final", Some(*reference))
        }
        FeatureLoopHistoryBoundary::TableSeparator(reference) => {
            ("table_separator", Some(*reference))
        }
        FeatureLoopHistoryBoundary::NamedRecord => ("named_record", None),
    };
    let mut map = serializer.serialize_map(Some(2))?;
    map.serialize_entry("boundary", &boundary)?;
    map.serialize_entry("boundary_reference", &reference)?;
    map.end()
}

#[derive(Serialize)]
pub(super) struct CreoFeatureAffectedIdsRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    kind: &'static str,
    ids: &'a [u32],
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureReplayAffectedIdsRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    geometry_ids: &'a [u32],
    edge_ids: &'a [u32],
    geometry_extent: &'static str,
    edge_extent: &'static str,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoSurfaceMergeReplayAffectedIdsRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    geometry_ids: &'a [u32],
    edge_ids: &'a [u32],
    quilt_ids: &'a [u32],
    geometry_extent: &'static str,
    edge_extent: &'static str,
    quilt_extent: &'static str,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureLoopRestoreDirectionRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    lane: &'static str,
    value: u32,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureRevolutionExtentRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    kind: &'static str,
    angle_radians: f64,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureChoiceRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    label: &'a str,
    type_byte: Option<u8>,
    payload: NativeBytes<&'a [u8]>,
    payload_offset: usize,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureRowRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    header: NativeBytes<[u8; 2]>,
    root_schema_class: Option<u32>,
    stream_offset: usize,
    body: NativeBytes<&'a [u8]>,
    body_offset: usize,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureChoiceFieldRecord<'a> {
    pub(super) id: String,
    owner_feature_id: u32,
    choice_label: &'a str,
    name: &'a str,
    type_byte: u8,
    value: CreoFeatureFieldValue<'a>,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoHalfEdgeRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    side: crate::topology::Side,
    face_id: u32,
    next: Option<CreoHalfEdgeRef>,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoLoopRecord<'a> {
    id: String,
    face_id: u32,
    half_edges: ProjectSeq<'a, crate::topology::HalfEdgeId, CreoHalfEdgeRef>,
}

#[derive(Serialize)]
pub(super) struct CreoLoopArrayFrameRecord<'a> {
    id: String,
    variant: Option<crate::loop_array::LayoutMarker>,
    declared_count: u32,
    class_id: u32,
    materialized_count: usize,
    overfull: bool,
    offset: usize,
    prototype_end: usize,
    end: usize,
    source_section: &'a str,
}

pub(super) struct CreoLoopArrayRecord<'a> {
    pub(super) id: String,
    frame_offset: usize,
    lo_id: u32,
    lo_type: u32,
    lo_subtype: u32,
    feature_id: u32,
    attributes: u32,
    direction: u32,
    next_lo_ptr: u32,
    body: cadmpeg_ir::native::bytes::NativeBytes<&'a [u8]>,
    pub(super) offset: usize,
    body_offset: usize,
    pub(super) source_section: &'a str,
}

impl Serialize for CreoLoopArrayRecord<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("CreoLoopArrayRecord", 14)?;
        record.serialize_field("id", &self.id)?;
        record.serialize_field("frame_offset", &self.frame_offset)?;
        record.serialize_field("lo_id", &self.lo_id)?;
        record.serialize_field("lo_type", &self.lo_type)?;
        record.serialize_field("lo_subtype", &self.lo_subtype)?;
        record.serialize_field("feature_id", &self.feature_id)?;
        record.serialize_field("attributes", &self.attributes)?;
        record.serialize_field("direction", &self.direction)?;
        record.serialize_field("next_lo_ptr", &self.next_lo_ptr)?;
        record.serialize_field("body", &self.body)?;
        record.serialize_field("offset", &self.offset)?;
        record.serialize_field("body_offset", &self.body_offset)?;
        let end = self
            .body_offset
            .checked_add(self.body.len())
            .ok_or_else(|| serde::ser::Error::custom("loop array record end overflows usize"))?;
        record.serialize_field("end", &end)?;
        record.serialize_field("source_section", &self.source_section)?;
        record.end()
    }
}

#[derive(Serialize)]
pub(super) struct CreoTopologicalVertexRecord<'a> {
    id: String,
    vertex_id: u32,
    half_edges: ProjectSeq<'a, crate::topology::HalfEdgeId, CreoHalfEdgeRef>,
}

#[derive(Serialize)]
pub(super) struct CreoHalfEdgeVertexIncidenceRecord {
    id: String,
    half_edge: CreoHalfEdgeRef,
    start_vertex_id: u32,
    end_vertex_id: Option<u32>,
}

#[derive(Serialize)]
pub(super) struct CreoFaceComponentRecord<'a> {
    id: String,
    face_ids: &'a [u32],
    curve_ids: &'a [u32],
}

#[derive(Serialize)]
pub(super) struct CreoFaceAdmissionRejectionRecord {
    pub(super) id: String,
    pub(super) face_id: u32,
    pub(super) reason: &'static str,
    pub(super) boundary_half_edges: Vec<CreoHalfEdgeRef>,
    pub(super) vertex_ids: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub(super) struct CreoExpandedSectionRecord {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) source_offset: usize,
    compressed_length: usize,
    expanded_length: usize,
    sha256: String,
}

#[derive(Serialize)]
pub(super) struct CreoPrimitiveScalarArrayRecord<'a> {
    pub(super) id: String,
    pub(super) field: &'static str,
    pub(super) expanded_offset: usize,
    pub(super) count: usize,
    pub(super) values: &'a [cadmpeg_ir::scalar::FiniteReal],
}

#[derive(Debug, Serialize)]
pub(super) struct CreoReferenceLineRecord {
    pub(super) id: String,
    #[serde(flatten, serialize_with = "serialize_reference_line_kind")]
    kind: crate::reference::ReferenceLineKind,
    start: [f64; 3],
    end: [f64; 3],
    pub(super) offset: usize,
}

fn serialize_reference_line_kind<S: serde::Serializer>(
    kind: &crate::reference::ReferenceLineKind,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use crate::reference::ReferenceLineKind;
    use serde::ser::SerializeMap;
    let (family, entity_id, original_length) = match kind {
        ReferenceLineKind::Line => ("line", None, None),
        ReferenceLineKind::Line3d {
            entity_id,
            original_length,
        } => ("line3d", Some(*entity_id), Some(original_length.get())),
    };
    let mut map = serializer.serialize_map(Some(3))?;
    map.serialize_entry("family", &family)?;
    map.serialize_entry("entity_id", &entity_id)?;
    map.serialize_entry("original_length", &original_length)?;
    map.end()
}

#[derive(Serialize)]
pub(super) struct CreoReferenceCircleRecord {
    pub(super) id: String,
    entity_id: u32,
    center: [f64; 3],
    center_source: &'static str,
    radius: f64,
    axis: [f64; 3],
    endpoints: [[f64; 3]; 2],
    pub(super) offset: usize,
}

#[derive(Serialize)]
pub(super) struct CreoReferenceConicRecord<'a> {
    pub(super) id: String,
    entity_id: u32,
    type_id: crate::reference::ConicType,
    flip: u32,
    endpoints: [[f64; 3]; 2],
    parameter_interval: [Option<f64>; 2],
    coefficients: [f64; 2],
    local_system: Option<[f64; 12]>,
    body: NativeBytes<&'a [u8]>,
    pub(super) offset: usize,
}

#[derive(Serialize)]
pub(super) struct CreoReferenceEllipseRecord {
    pub(super) id: String,
    source_conic_id: String,
    source_entity_id: u32,
    center: [f64; 3],
    axis: [f64; 3],
    major_direction: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
    pub(super) offset: usize,
}

pub(super) fn reference_line_records(scan: &ContainerScan) -> Vec<CreoReferenceLineRecord> {
    let family = |kind: &crate::reference::ReferenceLineKind| match kind {
        crate::reference::ReferenceLineKind::Line => "line",
        crate::reference::ReferenceLineKind::Line3d { .. } => "line3d",
    };
    let mut records = Vec::new();
    for line in &scan.references.lines {
        let id = format!(
            "creo:mdl_ref_info:{}_record#{}",
            family(line.kind()),
            line.offset
        );
        records.push(CreoReferenceLineRecord {
            id,
            kind: line.kind().clone(),
            start: line.start().get().into(),
            end: line.end().get().into(),
            offset: line.offset,
        });
    }
    records
}

pub(super) fn reference_circle_records(scan: &ContainerScan) -> Vec<CreoReferenceCircleRecord> {
    let mut records = Vec::new();
    for circle in &scan.references.circles {
        let id = offset_record_id("creo:mdl_ref_info:arc_z_record", circle.offset);
        records.push(CreoReferenceCircleRecord {
            id,
            entity_id: circle.entity_id,
            center: circle.center().get().into(),
            center_source: if circle.center_stored() {
                "stored"
            } else {
                "endpoint_midpoint"
            },
            radius: circle.radius().get(),
            axis: (*circle.axis().as_raw()).into(),
            endpoints: [circle.start().get().into(), circle.end().get().into()],
            offset: circle.offset,
        });
    }
    records
}

pub(super) fn reference_conic_records<'a>(
    scan: &'a ContainerScan<'_>,
) -> Vec<CreoReferenceConicRecord<'a>> {
    let mut records = Vec::new();
    for conic in &scan.references.conics {
        let id = offset_record_id("creo:mdl_ref_info:conic_record", conic.offset);
        records.push(CreoReferenceConicRecord {
            id,
            entity_id: conic.entity_id,
            type_id: conic.type_id,
            flip: conic.flip,
            endpoints: [conic.start.get().into(), conic.end.get().into()],
            parameter_interval: [
                conic
                    .parameter_start
                    .map(cadmpeg_ir::scalar::FiniteReal::get),
                conic.parameter_end.map(cadmpeg_ir::scalar::FiniteReal::get),
            ],
            coefficients: [conic.coefficient_1.get(), conic.coefficient_2.get()],
            local_system: conic
                .local_system
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            body: (&conic.body).into(),
            offset: conic.offset,
        });
    }
    records
}

pub(super) fn reference_ellipse_records(scan: &ContainerScan) -> Vec<CreoReferenceEllipseRecord> {
    let mut records = Vec::new();
    for ellipse in &scan.references.ellipses {
        let id = offset_record_id("creo:mdl_ref_info:ellipse_carrier", ellipse.offset);
        let source_conic_id = offset_record_id("creo:mdl_ref_info:conic_record", ellipse.offset);
        records.push(CreoReferenceEllipseRecord {
            id,
            source_conic_id,
            source_entity_id: ellipse.source_entity_id,
            center: ellipse.center().get().into(),
            axis: (*ellipse.axis().as_raw()).into(),
            major_direction: (*ellipse.major_direction().as_raw()).into(),
            major_radius: ellipse.major_radius().get(),
            minor_radius: ellipse.minor_radius().get(),
            offset: ellipse.offset,
        });
    }
    records
}

struct HexDigest([u8; 32]);

impl std::fmt::Display for HexDigest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

pub(super) fn expanded_section_records(scan: &ContainerScan) -> Vec<CreoExpandedSectionRecord> {
    let mut records = Vec::new();
    for section in &scan.framing.expanded_sections {
        let id = format!(
            "creo:container:expanded_section#{}:{}",
            section.name, section.source_offset
        );
        let name = section.name.clone();
        let sha256 = format!("{}", HexDigest(sha256(&section.data)));
        records.push(CreoExpandedSectionRecord {
            id,
            name,
            source_offset: section.source_offset,
            compressed_length: section.compressed_length,
            expanded_length: section.data.len(),
            sha256,
        });
    }
    records
}

#[derive(Serialize)]
pub(super) struct CreoFcCurveCoordinateRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    subtype: u8,
    body: NativeBytes<&'a [u8]>,
    values_mm: &'a [f64],
    tokens: &'a [FcCurveCoordinateToken],
    opaque_spans: &'a [FcCurveOpaqueSpan],
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoPrototypePcurveRecord<'a> {
    id: String,
    curve_id: u32,
    face_0_endpoints: [[f64; 2]; 2],
    face_1_endpoints: [[f64; 2]; 2],
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoCurvePrototypeTopologyRecord<'a> {
    id: String,
    curve_id: u32,
    faces: [u32; 2],
    next_edges: [u32; 2],
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoCurvePrototypeRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    type_byte: u8,
    generating_feature_id: Option<u32>,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoPlaneLocalSystemRecord<'a> {
    id: String,
    surface_id: u32,
    body: NativeBytes<&'a [u8]>,
    slots: &'a [Option<f64>],
    origin: Option<[f64; 3]>,
    u_axis: Option<[f64; 3]>,
    normal: Option<[f64; 3]>,
    classification: &'static str,
    row_offset: usize,
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoPlaneEnvelopeRecord<'a> {
    id: String,
    surface_id: u32,
    body: NativeBytes<&'a [u8]>,
    envelope: CreoPlaneEnvelope,
    corner_coordinate_equal: [Option<bool>; 3],
    scalar_tokens: &'a [NativeBytes<Vec<u8>>],
    row_offset: usize,
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoOutlinePlaneRecord<'a> {
    id: String,
    surface_id: u32,
    origin: [f64; 3],
    normal: [f64; 3],
    u_axis: [f64; 3],
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoDatumPlaneRecord<'a> {
    id: String,
    datum_id: u32,
    owner_feature_id: u32,
    normal: [f64; 3],
    plane_offset: f64,
    corners: [[Option<f64>; 3]; 2],
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoDatumCylinderRecord<'a> {
    id: String,
    datum_id: u32,
    owner_feature_id: u32,
    reversed: bool,
    origin: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
    length: Option<f64>,
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeatureSectionTransformRecord<'a> {
    id: String,
    definition_id: u32,
    owner_feature_id: Option<u32>,
    origin: [f64; 3],
    u_axis: [f64; 3],
    v_axis: [f64; 3],
    normal: [f64; 3],
    offset: usize,
    source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoFeaturePlacementInstructionRecord<'a> {
    pub(super) id: String,
    definition_id: u32,
    owner_feature_id: Option<u32>,
    instruction_type: u32,
    pub(super) offset_value: crate::feature::definitions::PlacementInstructionOffset,
    dimension_id: Option<u32>,
    reference_id: Option<u32>,
    geometry1_id: Option<u32>,
    geometry2_id: Option<u32>,
    member1: u32,
    member2: u32,
    offset: usize,
    source_section: &'a str,
}

fn offset_record_id(prefix: &str, offset: usize) -> String {
    format!("{prefix}#{offset}")
}

fn repeated_number_id(prefix: &str, number: u32, offset: usize, unique: &HashSet<u32>) -> String {
    if unique.contains(&number) {
        format!("{prefix}{number}")
    } else {
        format!("{prefix}{number}-{offset:020}")
    }
}

pub(super) fn feature_entity_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureEntityRecord<'a>> {
    let unique = cadmpeg_core::decode::unique_keys(
        scan.features.entities.iter().map(|entity| entity.entity_id),
    );
    let mut records = Vec::new();
    for entity in &scan.features.entities {
        let id = repeated_number_id(
            "creo:allfeatur:entity#",
            entity.entity_id,
            entity.offset,
            &unique,
        );
        records.push(CreoFeatureEntityRecord {
            id,
            entity_id: entity.entity_id,
            type_byte: entity.type_byte,
            name: &entity.name,
            offset: entity.offset,
        });
    }
    records
}

pub(super) fn feature_entity_reference_records(
    scan: &ContainerScan,
) -> Vec<CreoFeatureEntityReferenceRecord> {
    let mut records = Vec::new();
    for reference in &scan.features.entity_references {
        let id = offset_record_id("creo:allfeatur:entity_reference", reference.offset);
        records.push(CreoFeatureEntityReferenceRecord {
            id,
            source_entity_id: reference.source_entity_id,
            target_entity_id: reference.target_entity_id,
            target_resolved: cadmpeg_core::decode::index_from_u32(reference.target_entity_id)
                < scan.features.entities.len(),
            offset: reference.offset,
        });
    }
    records
}

pub(super) fn feature_entity_table_records(
    scan: &ContainerScan,
) -> Vec<CreoFeatureEntityTableRecord> {
    let mut records = Vec::new();
    for table in &scan.features.entity_tables {
        let mut entry_ids = Vec::new();
        let mut entries = Vec::new();
        let mut surface_ids = Vec::new();
        let mut non_surface_entity_ids = Vec::new();
        for entry in &table.entries {
            entry_ids.push(entry.entity_id);
            entries.push(CreoFeatureEntityTableEntryRecord {
                entity_id: entry.entity_id,
                class_id: entry.class_id(),
                source_entity_id: entry.source_entity_id(),
                related_entity_id: entry.related_entity_id(),
                related_entity_state: entry.related_entity_state(),
                loop_head_id: entry.loop_head_id(),
                loop_tail_id: entry.loop_tail_id(),
                prefixed: entry.prefixed,
                offset: entry.offset,
                end_offset: entry.end_offset,
            });
            if table.contains_surface_id(entry.entity_id) {
                surface_ids.push(entry.entity_id);
            } else {
                non_surface_entity_ids.push(entry.entity_id);
            }
        }
        let id = offset_record_id("creo:allfeatur:entity_table", table.offset);
        records.push(CreoFeatureEntityTableRecord {
            id,
            owner_feature_id: table.feature_id,
            table_class_id: table.table_class_id,
            entry_ids,
            entries,
            surface_ids,
            non_surface_entity_ids,
            offset: table.offset,
        });
    }
    records
}

pub(super) fn feature_geometry_table_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureGeometryTableRecord<'a>> {
    let mut records = Vec::new();
    for table in &scan.features.geometry_tables {
        records.push(CreoFeatureGeometryTableRecord {
            id: offset_record_id("creo:feature:geometry_table", table.offset),
            owner_feature_id: table.feature_id,
            kind: &table.kind,
            declared_count: table.count,
            entity_class_id: table.entity_class,
            offset: table.offset,
            source_section: source_section_ref(scan, table.offset),
        });
    }
    records
}

pub(super) fn feature_loop_history_entry_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureLoopHistoryEntryRecord<'a>> {
    let mut records = Vec::new();
    for entry in &scan.features.loop_history_entries {
        records.push(CreoFeatureLoopHistoryEntryRecord {
            id: offset_record_id("creo:feature:loop_history_entry", entry.offset),
            owner_feature_id: entry.feature_id,
            ordinal: entry.ordinal,
            loop_id: entry.loop_id,
            lo_subtype: entry.logical_fields[0],
            operands: [
                entry.logical_fields[1],
                entry.logical_fields[2],
                entry.logical_fields[3],
            ],
            lo_type: entry.logical_fields[4],
            boundary_surface_id: loop_boundary_surface(entry, &scan.features.entity_tables),
            prior_loop_id: loop_history_prior_loop(entry, &scan.features.loop_history_entries),
            field_bytes: entry,
            boundary: &entry.boundary,
            offset: entry.offset,
            end_offset: entry.end_offset,
            source_section: source_section_ref(scan, entry.offset),
        });
    }
    records
}

pub(super) fn feature_affected_id_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureAffectedIdsRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.affected_ids {
        records.push(CreoFeatureAffectedIdsRecord {
            id: offset_record_id("creo:feature:affected_ids", record.offset),
            owner_feature_id: record.feature_id,
            kind: affected_kind(record.kind),
            ids: &record.ids,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn feature_replay_affected_id_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureReplayAffectedIdsRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.replay_affected_ids {
        records.push(CreoFeatureReplayAffectedIdsRecord {
            id: offset_record_id("creo:feature:replay_affected_ids", record.offset),
            owner_feature_id: record.feature_id,
            geometry_ids: &record.geometry_ids,
            edge_ids: &record.edge_ids,
            geometry_extent: extent_source(record.geometry_extent),
            edge_extent: extent_source(record.edge_extent),
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn surface_merge_replay_affected_id_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoSurfaceMergeReplayAffectedIdsRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.surface_merge_replay_affected_ids {
        records.push(CreoSurfaceMergeReplayAffectedIdsRecord {
            id: offset_record_id(
                "creo:feature:surface_merge_replay_affected_ids",
                record.offset,
            ),
            owner_feature_id: record.feature_id,
            geometry_ids: &record.geometry_ids,
            edge_ids: &record.edge_ids,
            quilt_ids: &record.quilt_ids,
            geometry_extent: extent_source(record.geometry_extent),
            edge_extent: extent_source(record.edge_extent),
            quilt_extent: extent_source(record.quilt_extent),
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn feature_loop_restore_direction_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureLoopRestoreDirectionRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.loop_restore_directions {
        records.push(CreoFeatureLoopRestoreDirectionRecord {
            id: offset_record_id("creo:feature:loop_restore_direction", record.offset),
            owner_feature_id: record.feature_id,
            lane: match record.lane {
                crate::feature::rows::LoopRestoreDirectionLane::Primary => "primary",
                crate::feature::rows::LoopRestoreDirectionLane::Secondary => "secondary",
            },
            value: record.value,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn feature_revolution_extent_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureRevolutionExtentRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.revolution_extents {
        records.push(CreoFeatureRevolutionExtentRecord {
            id: offset_record_id("creo:feature:revolution_extent", record.offset),
            owner_feature_id: record.feature_id,
            kind: "full_turn",
            angle_radians: std::f64::consts::TAU,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn feature_choice_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureChoiceRecord<'a>> {
    let mut records = Vec::new();
    for choice in &scan.features.choices {
        records.push(CreoFeatureChoiceRecord {
            id: offset_record_id("creo:feature:choice", choice.offset),
            owner_feature_id: choice.feature_id,
            label: &choice.label,
            type_byte: choice.type_byte,
            payload: (&choice.payload).into(),
            payload_offset: choice.payload_offset,
            offset: choice.offset,
            source_section: source_section_ref(scan, choice.offset),
        });
    }
    records
}

pub(super) fn feature_row_records<'a>(scan: &'a ContainerScan) -> Vec<CreoFeatureRowRecord<'a>> {
    scan.features
        .rows
        .iter()
        .map(|row| {
            feature_row_record(
                scan,
                row,
                offset_record_id("creo:allfeatur:feature_row", row.offset),
                row.body.header(),
            )
        })
        .collect()
}

pub(super) fn depdb_recipe_row_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureRowRecord<'a>> {
    scan.features
        .depdb_recipe_rows
        .iter()
        .map(|row| {
            feature_row_record(
                scan,
                row,
                offset_record_id("creo:depdb:recipe_row", row.offset),
                [0; 2],
            )
        })
        .collect()
}

fn feature_row_record<'a>(
    scan: &'a ContainerScan,
    row: &'a crate::feature::rows::FeatureRow,
    id: String,
    header: [u8; 2],
) -> CreoFeatureRowRecord<'a> {
    CreoFeatureRowRecord {
        id,
        owner_feature_id: row.feature_id,
        header: header.into(),
        root_schema_class: row.root_schema_class.map(SchemaClass::code),
        stream_offset: row.stream_offset,
        body: (&(*row.body)).into(),
        body_offset: row.body_offset,
        offset: row.offset,
        source_section: source_section_ref(scan, row.offset),
    }
}

pub(super) fn feature_choice_field_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureChoiceFieldRecord<'a>> {
    let mut records = Vec::new();
    for field in &scan.features.choice_fields {
        records.push(CreoFeatureChoiceFieldRecord {
            id: offset_record_id("creo:feature:choice_field", field.offset),
            owner_feature_id: field.feature_id,
            choice_label: &field.choice_label,
            name: &field.name,
            type_byte: field.type_byte,
            value: match &field.value {
                crate::feature::rows::FeatureFieldValue::Empty => CreoFeatureFieldValue::Empty,
                crate::feature::rows::FeatureFieldValue::CompactInt(value) => {
                    CreoFeatureFieldValue::CompactInt { value: *value }
                }
                crate::feature::rows::FeatureFieldValue::CompactIntArray(values) => {
                    CreoFeatureFieldValue::CompactIntArray { values }
                }
                crate::feature::rows::FeatureFieldValue::EntityReference {
                    entity_id,
                    terminated,
                } => CreoFeatureFieldValue::EntityReference {
                    entity_id: *entity_id,
                    terminated: *terminated,
                },
                crate::feature::rows::FeatureFieldValue::ScalarArray {
                    dimensions,
                    count,
                    body,
                    decoded_values,
                } => CreoFeatureFieldValue::ScalarArray {
                    dimensions: *dimensions,
                    count: *count,
                    body: body.into(),
                    decoded_values: decoded_values.as_deref(),
                },
                crate::feature::rows::FeatureFieldValue::Raw(bytes) => CreoFeatureFieldValue::Raw {
                    bytes: bytes.into(),
                },
            },
            offset: field.offset,
            source_section: source_section_ref(scan, field.offset),
        });
    }
    records
}

pub(super) fn half_edge_records<'a>(scan: &'a ContainerScan) -> Vec<CreoHalfEdgeRecord<'a>> {
    let mut topology_rows = BTreeMap::new();
    for row in &scan.curves.topology_rows {
        topology_rows.insert(row.id, row);
    }
    let mut records = Vec::new();
    for edge in &scan.topology.half_edges {
        let Some(row) = topology_rows.get(&edge.id.curve_id) else {
            continue;
        };
        let id = format!(
            "creo:topology:half_edge#{}:{}",
            edge.id.curve_id, edge.id.side
        );
        records.push(CreoHalfEdgeRecord {
            id,
            curve_id: edge.id.curve_id,
            side: edge.id.side,
            face_id: edge.face_id.map_or(0, std::num::NonZeroU32::get),
            next: edge.next.map(half_edge_ref),
            offset: row.offset,
            source_section: source_section_ref(scan, row.offset),
        });
    }
    records
}

pub(super) fn loop_records<'a>(scan: &'a ContainerScan) -> Vec<CreoLoopRecord<'a>> {
    let mut records = Vec::new();
    for (ordinal, record) in (1_usize..).zip(&scan.topology.loops) {
        let id = format!("creo:topology:loop#{ordinal}");
        records.push(CreoLoopRecord {
            id,
            face_id: record.face_id().map_or(0, std::num::NonZeroU32::get),
            half_edges: ProjectSeq(record.half_edges(), |edge| half_edge_ref(*edge)),
        });
    }
    records
}

pub(super) fn loop_array_frame_records<'a>(
    scan: &'a ContainerScan,
) -> Result<Vec<CreoLoopArrayFrameRecord<'a>>, CodecError> {
    let mut counts = BTreeMap::<usize, usize>::new();
    for record in &scan.loop_arrays.records {
        let count = match counts.entry(record.frame_offset) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(0_usize),
        };
        *count = count.checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo native loop array frame counts overflows")
        })?;
    }
    let mut records = Vec::new();
    for frame in &scan.loop_arrays.frames {
        let id = offset_record_id("creo:loop_array:frame", frame.offset);
        records.push(CreoLoopArrayFrameRecord {
            id,
            variant: frame.variant,
            declared_count: frame.declared_count,
            class_id: frame.class_id,
            materialized_count: counts.get(&frame.offset).copied().unwrap_or_default(),
            overfull: frame.overfull,
            offset: frame.offset,
            prototype_end: frame.prototype_end,
            end: frame.end,
            source_section: source_section_ref(scan, frame.offset),
        });
    }
    Ok(records)
}

pub(super) fn loop_array_record_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoLoopArrayRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.loop_arrays.records {
        records.push(CreoLoopArrayRecord {
            id: offset_record_id("creo:loop_array:record", record.offset),
            frame_offset: record.frame_offset,
            lo_id: record.lo_id,
            lo_type: record.lo_type,
            lo_subtype: record.lo_subtype,
            feature_id: record.feature_id,
            attributes: record.attributes,
            direction: record.direction,
            next_lo_ptr: record.next_lo_ptr,
            body: (&record.body).into(),
            offset: record.offset,
            body_offset: record.body_offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn topological_vertex_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoTopologicalVertexRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.topology.vertices {
        let id = format!("creo:topology:vertex#{}", record.id);
        records.push(CreoTopologicalVertexRecord {
            id,
            vertex_id: record.id.get(),
            half_edges: ProjectSeq(record.half_edges(), |edge| half_edge_ref(*edge)),
        });
    }
    records
}

pub(super) fn half_edge_vertex_incidence_records(
    scan: &ContainerScan,
) -> Vec<CreoHalfEdgeVertexIncidenceRecord> {
    let mut records = Vec::new();
    for record in &scan.topology.half_edge_vertex_incidence {
        let id = format!(
            "creo:topology:half_edge_vertex_incidence#{}:{}",
            record.half_edge.curve_id, record.half_edge.side
        );
        records.push(CreoHalfEdgeVertexIncidenceRecord {
            id,
            half_edge: half_edge_ref(record.half_edge),
            start_vertex_id: record.start_vertex_id.get(),
            end_vertex_id: record.end_vertex_id.map(std::num::NonZeroU32::get),
        });
    }
    records
}

pub(super) fn face_component_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFaceComponentRecord<'a>> {
    let mut records = Vec::new();
    for (ordinal, record) in (1_usize..).zip(&scan.topology.face_components) {
        let id = format!("creo:topology:face_component#{ordinal}");
        records.push(CreoFaceComponentRecord {
            id,
            face_ids: record.face_ids(),
            curve_ids: record.curve_ids(),
        });
    }
    records
}

pub(super) fn fc_curve_coordinate_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFcCurveCoordinateRecord<'a>> {
    let unique =
        cadmpeg_core::decode::unique_keys(scan.curves.fc_coordinates.iter().map(|r| r.curve_id));
    scan.curves
        .fc_coordinates
        .iter()
        .map(|record| CreoFcCurveCoordinateRecord {
            id: repeated_number_id(
                "creo:curve:fc_coordinates#",
                record.curve_id,
                record.offset,
                &unique,
            ),
            curve_id: record.curve_id,
            subtype: record.subtype,
            body: (&record.body).into(),
            values_mm: &record.values_mm,
            tokens: &record.tokens,
            opaque_spans: &record.opaque_spans,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        })
        .collect()
}

pub(super) fn prototype_pcurve_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoPrototypePcurveRecord<'a>> {
    let unique =
        cadmpeg_core::decode::unique_keys(scan.curves.prototype_pcurves.iter().map(|r| r.curve_id));
    scan.curves
        .prototype_pcurves
        .iter()
        .map(|record| CreoPrototypePcurveRecord {
            id: repeated_number_id(
                "creo:curve:prototype_pcurve#",
                record.curve_id,
                record.offset,
                &unique,
            ),
            curve_id: record.curve_id,
            face_0_endpoints: record.face_0_endpoints,
            face_1_endpoints: record.face_1_endpoints,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        })
        .collect()
}

pub(super) fn curve_prototype_topology_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoCurvePrototypeTopologyRecord<'a>> {
    let unique = cadmpeg_core::decode::unique_keys(
        scan.curves.prototype_topology.iter().map(|r| r.curve_id),
    );
    scan.curves
        .prototype_topology
        .iter()
        .map(|record| CreoCurvePrototypeTopologyRecord {
            id: repeated_number_id(
                "creo:curve:prototype_topology#",
                record.curve_id,
                record.offset,
                &unique,
            ),
            curve_id: record.curve_id,
            faces: record.stored_face_ids(),
            next_edges: record.next_edges,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        })
        .collect()
}

pub(super) fn curve_prototype_records<'a>(
    scan: &'a ContainerScan,
    prototypes: &'a [crate::curve::CurvePrototype],
    id_prefix: &str,
) -> Vec<CreoCurvePrototypeRecord<'a>> {
    let mut records = Vec::new();
    for record in prototypes {
        let id = format!("{id_prefix}#{}:{}", record.offset, record.id);
        records.push(CreoCurvePrototypeRecord {
            id,
            curve_id: record.id,
            type_byte: record.type_byte,
            generating_feature_id: record.feature_id,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn plane_local_system_records<'a>(
    scan: &'a ContainerScan,
    systems: &'a [crate::surface::PlaneLocalSystem],
    id_prefix: &str,
) -> Vec<CreoPlaneLocalSystemRecord<'a>> {
    let mut records = Vec::new();
    for record in systems {
        let frame = record.frame();
        let id = format!("{id_prefix}#{}:{}", record.offset, record.surface_id);
        records.push(CreoPlaneLocalSystemRecord {
            id,
            surface_id: record.surface_id,
            body: (&record.body).into(),
            slots: &record.slots,
            origin: frame.origin,
            u_axis: frame.u_axis(),
            normal: frame.normal(),
            classification: match record.classification {
                crate::surface::LocalSystemClassification::Simple => "simple",
                crate::surface::LocalSystemClassification::Unclassified
                | crate::surface::LocalSystemClassification::StoredRow => "unclassified",
            },
            row_offset: record.row_offset,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn plane_envelope_records<'a>(
    scan: &'a ContainerScan,
    envelopes: &'a [crate::surface::PlaneEnvelopeRecord],
    id_prefix: &str,
) -> Vec<CreoPlaneEnvelopeRecord<'a>> {
    let mut records = Vec::new();
    for record in envelopes {
        let id = format!("{id_prefix}#{}:{}", record.offset, record.surface_id);
        records.push(CreoPlaneEnvelopeRecord {
            id,
            surface_id: record.surface_id,
            body: (&record.body).into(),
            envelope: match &record.envelope {
                crate::surface::PlaneEnvelope::Standard {
                    bounds_2d,
                    corners_3d,
                } => CreoPlaneEnvelope::Standard {
                    bounds_2d: *bounds_2d,
                    corners_3d: *corners_3d,
                },
                crate::surface::PlaneEnvelope::Compact { prefix, corners_3d } => {
                    CreoPlaneEnvelope::Compact {
                        prefix: *prefix,
                        corners_3d: *corners_3d,
                    }
                }
            },
            corner_coordinate_equal: record.corner_coordinate_equal,
            scalar_tokens: &record.scalar_tokens,
            row_offset: record.row_offset,
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn outline_plane_records<'a>(
    scan: &'a ContainerScan,
    planes: &'a [crate::surface::OutlinePlane],
    id_prefix: &str,
) -> Vec<CreoOutlinePlaneRecord<'a>> {
    let mut records = Vec::new();
    for record in planes {
        let id = format!("{id_prefix}#{}:{}", record.offset, record.surface_id);
        records.push(CreoOutlinePlaneRecord {
            id,
            surface_id: record.surface_id,
            origin: record.origin,
            normal: record.normal(),
            u_axis: record.u_axis(),
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn datum_plane_records<'a>(scan: &'a ContainerScan) -> Vec<CreoDatumPlaneRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.planes.datums {
        let id = format!(
            "creo:datum:plane#{}:{}",
            record.offset_in_payload, record.id
        );
        records.push(CreoDatumPlaneRecord {
            id,
            datum_id: record.id,
            owner_feature_id: record.feature_id,
            normal: record.plane().normal(),
            plane_offset: record.plane().offset(),
            corners: record.corners(),
            offset: record.offset_in_payload,
            source_section: source_section_ref(scan, record.offset_in_payload),
        });
    }
    records
}

pub(super) fn datum_cylinder_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoDatumCylinderRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.planes.datum_cylinders {
        let id = format!(
            "creo:datum:cylinder#{}:{}",
            record.offset_in_payload, record.id
        );
        records.push(CreoDatumCylinderRecord {
            id,
            datum_id: record.id,
            owner_feature_id: record.feature_id,
            reversed: record.reversed,
            origin: record.frame.frame().origin(),
            axis: record.frame.frame().axis(),
            ref_direction: record.frame.frame().ref_direction(),
            radius: record.frame.radius().get(),
            length: record
                .frame
                .length()
                .map(cadmpeg_ir::scalar::PositiveLength::get),
            offset: record.offset_in_payload,
            source_section: source_section_ref(scan, record.offset_in_payload),
        });
    }
    records
}

pub(super) fn feature_section_transform_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureSectionTransformRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.features.section_transforms {
        let id = format!(
            "creo:feature:section_transform#{}:{}",
            record.definition_id, record.offset
        );
        records.push(CreoFeatureSectionTransformRecord {
            id,
            definition_id: record.definition_id,
            owner_feature_id: record.feature_id,
            origin: record.origin(),
            u_axis: record.u_axis(),
            v_axis: record.v_axis(),
            normal: record.normal(),
            offset: record.offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
        .as_mut_slice()
        .sort_by(|left, right| left.id.cmp(&right.id));
    records.dedup_by(|left, right| left.id == right.id);
    records
}

pub(super) fn feature_placement_instruction_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeaturePlacementInstructionRecord<'a>> {
    let counts = super::sketch_ids::definition_id_counts(scan);
    let mut records = Vec::new();
    for definition in &scan.features.definitions {
        let def_scope = super::sketch_ids::definition_scoped_id(
            &counts,
            definition,
            "creo:featdefs:placement_instruction",
        );
        for instruction in crate::feature::definitions::placement_instructions(definition) {
            let id = format!("{def_scope}:{}", instruction.offset);
            records.push(CreoFeaturePlacementInstructionRecord {
                id,
                definition_id: definition.identity.id(),
                owner_feature_id: definition.identity.owner_feature_id(),
                instruction_type: instruction.kind,
                offset_value: instruction.offset_value,
                dimension_id: instruction.dimension_id,
                reference_id: instruction.reference_id,
                geometry1_id: instruction.geometry1_id,
                geometry2_id: instruction.geometry2_id,
                member1: instruction.member1,
                member2: instruction.member2,
                offset: instruction.offset,
                source_section: source_section_ref(scan, instruction.offset),
            });
        }
    }
    records
}

#[cfg(test)]
pub(super) fn placement_instruction_test_record(
    id: &str,
    offset_value: crate::feature::definitions::PlacementInstructionOffset,
) -> CreoFeaturePlacementInstructionRecord<'static> {
    CreoFeaturePlacementInstructionRecord {
        id: id.to_owned(),
        definition_id: 42,
        owner_feature_id: Some(42),
        instruction_type: 20_127,
        offset_value,
        dimension_id: None,
        reference_id: None,
        geometry1_id: None,
        geometry2_id: None,
        member1: 0,
        member2: 0,
        offset: 0,
        source_section: "test",
    }
}

#[derive(Serialize)]
pub(super) struct CreoSurfaceParameterRecord<'a> {
    pub(super) id: String,
    surface_id: u32,
    surface_type_byte: u8,
    surface_family: &'static str,
    boundary: &'static str,
    body: NativeBytes<&'a [u8]>,
    slots: &'a [SurfaceParameterScalar],
    opaque_spans: &'a [SurfaceParameterOpaqueSpan],
    scalar_frames: &'a [SurfaceParameterScalarFrame],
    terminal_scalar_frame: Option<&'a SurfaceParameterScalarFrame>,
    tabulated_cylinder_frame: Option<CreoTabulatedCylinderFrame>,
    positional_cylinder_frame: Option<CreoPositionalCylinderFrame>,
    split_cylinder_outline_bounds: Option<[[f64; 2]; 2]>,
    positional_cone_frame: Option<CreoPositionalConeFrame>,
    positional_torus_frame: Option<CreoPositionalTorusFrame>,
    torus_outline_frame: Option<CreoTorusOutlineFrame>,
    type26_five_coordinate_envelope: Option<CreoType26FiveCoordinateEnvelope>,
    type26_split_coordinate_envelope: Option<CreoType26SplitCoordinateEnvelope>,
    torus_radius_overrides: Option<CreoTorusRadiusOverrides>,
    replayed_torus_minor_radius: Option<f64>,
    cone_half_angle_override: Option<CreoConeHalfAngleOverride>,
    extrusion_direction: Option<[f64; 3]>,
    row_offset: usize,
    pub(super) body_offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoSurfaceRowRecord<'a> {
    pub(super) id: String,
    surface_id: u32,
    type_byte: u8,
    surface_family: &'static str,
    surface_variant: Option<&'static str>,
    feature_id: u32,
    reversed: bool,
    boundary_type: u8,
    next_surface: u32,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoSurfaceContourRecord<'a> {
    pub(super) id: String,
    surface_id: u32,
    chain_index: usize,
    curve_header_id: u32,
    trv: u8,
    parameter_envelope: [Option<f64>; 4],
    separator_reference: Option<u32>,
    body: NativeBytes<&'a [u8]>,
    pub(super) offset: usize,
    envelope_offset: usize,
    surface_row_offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoSurfacePrototypeRecord<'a> {
    pub(super) id: String,
    declared_family: &'a str,
    family: std::borrow::Cow<'a, str>,
    parameters: Vec<CreoSurfaceNamedParameterRecord<'a>>,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoSurfaceNamedParameterRecord<'a> {
    pub(super) name: &'a str,
    #[serde(flatten, serialize_with = "serialize_projected_surface_named_value")]
    value: SurfaceNamedValueProjection<'a>,
    pub(super) body: NativeBytes<&'a [u8]>,
    pub(super) offset: usize,
    pub(super) value_offset: usize,
}

enum SurfaceNamedValueProjection<'a> {
    Generic(&'a crate::surface::SurfaceNamedValue),
    CubicKnots([f64; 8]),
}

fn serialize_projected_surface_named_value<S: serde::Serializer>(
    value: &SurfaceNamedValueProjection<'_>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    match value {
        SurfaceNamedValueProjection::Generic(value) => {
            serialize_surface_named_value(value, serializer)
        }
        SurfaceNamedValueProjection::CubicKnots(knots) => {
            let mut map = serializer.serialize_map(Some(7))?;
            map.serialize_entry("value_kind", "cubic_knots")?;
            let empty_compact: &[u32] = &[];
            map.serialize_entry("compact_values", &empty_compact)?;
            map.serialize_entry("scalar_dimensions", &Option::<u32>::None)?;
            map.serialize_entry("scalar_count", &Some(8_u32))?;
            map.serialize_entry("scalar_values", &ScalarValues::Sequence(knots))?;
            map.serialize_entry("scalar_tokens", &ScalarTokens::Empty)?;
            map.serialize_entry("opaque", &NativeBytes::from(&[][..]))?;
            map.end()
        }
    }
}

enum ScalarValues<'a> {
    Empty,
    Optional(&'a [Option<f64>]),
    Sequence(&'a [f64]),
}

impl Serialize for ScalarValues<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Empty => serializer.collect_seq(std::iter::empty::<Option<f64>>()),
            Self::Optional(values) => serializer.collect_seq(values.iter()),
            Self::Sequence(values) => serializer.collect_seq(values.iter().copied().map(Some)),
        }
    }
}

enum ScalarTokens<'a> {
    Empty,
    Present(&'a [NativeBytes]),
    Missing(usize),
}

impl Serialize for ScalarTokens<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Empty => serializer.collect_seq(std::iter::empty::<NativeBytes<&[u8]>>()),
            Self::Present(tokens) => serializer.collect_seq(
                tokens
                    .iter()
                    .map(|token| NativeBytes::from(token.as_slice())),
            ),
            Self::Missing(count) => {
                let empty: &[u8] = &[];
                serializer.collect_seq(std::iter::repeat_n(NativeBytes::from(empty), *count))
            }
        }
    }
}

fn serialize_surface_named_value<S: serde::Serializer>(
    value: &crate::surface::SurfaceNamedValue,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use crate::surface::SurfaceNamedValue;
    use serde::ser::SerializeMap;
    let stored_one;
    let stored_one_slice: &[u32] = if let SurfaceNamedValue::CompactInt(value) = value {
        stored_one = [*value];
        &stored_one
    } else {
        &[]
    };
    let (kind, compact, dimensions, count, scalars, tokens, opaque) = match value {
        SurfaceNamedValue::Empty => (
            "empty",
            &[][..],
            None,
            None,
            ScalarValues::Empty,
            ScalarTokens::Empty,
            &[][..],
        ),
        SurfaceNamedValue::CompactInt(_) => (
            "compact_int",
            stored_one_slice,
            None,
            None,
            ScalarValues::Empty,
            ScalarTokens::Empty,
            &[][..],
        ),
        SurfaceNamedValue::CompactIntArray(values) => (
            "compact_int_array",
            values.as_slice(),
            None,
            None,
            ScalarValues::Empty,
            ScalarTokens::Empty,
            &[][..],
        ),
        SurfaceNamedValue::ContiguousEntityReferences(ids) => (
            "contiguous_entity_references",
            ids.as_slice(),
            None,
            None,
            ScalarValues::Empty,
            ScalarTokens::Empty,
            &[][..],
        ),
        SurfaceNamedValue::ScalarArray(array) => (
            "scalar_array",
            &[][..],
            Some(array.dimensions()),
            Some(array.count()),
            ScalarValues::Optional(array.values()),
            array
                .tokens()
                .map_or(ScalarTokens::Empty, ScalarTokens::Present),
            &[][..],
        ),
        SurfaceNamedValue::CountedScalarArray(array) => (
            "counted_scalar_array",
            &[][..],
            None,
            Some(array.count()),
            ScalarValues::Optional(array.values()),
            array.tokens().map_or(
                ScalarTokens::Missing(array.values().len()),
                ScalarTokens::Present,
            ),
            &[][..],
        ),
        SurfaceNamedValue::ScalarSequence(values) => (
            "scalar_sequence",
            &[][..],
            None,
            None,
            ScalarValues::Sequence(values),
            ScalarTokens::Empty,
            &[][..],
        ),
        SurfaceNamedValue::Opaque(bytes) => (
            "opaque",
            &[][..],
            None,
            None,
            ScalarValues::Empty,
            ScalarTokens::Empty,
            bytes.as_slice(),
        ),
    };
    let mut map = serializer.serialize_map(Some(7))?;
    map.serialize_entry("value_kind", kind)?;
    map.serialize_entry("compact_values", &compact)?;
    map.serialize_entry("scalar_dimensions", &dimensions)?;
    map.serialize_entry("scalar_count", &count)?;
    map.serialize_entry("scalar_values", &scalars)?;
    map.serialize_entry("scalar_tokens", &tokens)?;
    map.serialize_entry("opaque", &NativeBytes::from(opaque))?;
    map.end()
}

#[derive(Serialize)]
pub(super) struct CreoCurveParameterRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    type_byte: u8,
    body: NativeBytes<&'a [u8]>,
    scalar_values: ProjectSeq<'a, crate::curve::CurveParameterScalar, f64>,
    scalar_tokens: ProjectSeq<'a, crate::curve::CurveParameterScalar, CurveScalarToken<'a>>,
    skipped_references: ProjectSeq<'a, crate::curve::CurveParameterReference, u32>,
    references: ProjectSeq<'a, crate::curve::CurveParameterReference, CurveReference<'a>>,
    opaque_spans: ProjectSeq<'a, crate::curve::CurveParameterOpaqueSpan, CurveOpaqueSpan<'a>>,
    reference_geometry: [Option<u32>; 2],
    suffix: &'static str,
    suffix_candidate_count: Option<usize>,
    pub(super) offset: usize,
    body_offset: usize,
    suffix_offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoCurveTopologyRowRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    type_byte: u8,
    feature_id: u32,
    directions: NativeBytes<[u8; 2]>,
    faces: [u32; 2],
    next_edges: [u32; 2],
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoCrossSectionCurveRowRecord<'a> {
    pub(super) id: String,
    curve_id: u32,
    type_byte: u8,
    feature_id: u32,
    directions: NativeBytes<[u8; 2]>,
    suffix: crate::curve::DepdbCurveSuffix,
    body: NativeBytes<&'a [u8]>,
    scalar_values: ProjectSeq<'a, crate::curve::CurveParameterScalar, f64>,
    scalar_tokens: ProjectSeq<'a, crate::curve::CurveParameterScalar, CurveScalarToken<'a>>,
    references: ProjectSeq<'a, crate::curve::CurveParameterReference, CurveReference<'a>>,
    opaque_spans: ProjectSeq<'a, crate::curve::CurveParameterOpaqueSpan, CurveOpaqueSpan<'a>>,
    pub(super) offset: usize,
    pub(super) source_section: &'a str,
}

#[derive(Serialize)]
pub(super) struct CreoTabulatedCylinderCurveReplayRecord<'a> {
    pub(super) id: String,
    body: NativeBytes<&'a [u8]>,
    surface_id: u32,
    curve_id: u32,
    curve_type: u8,
    flip: u8,
    tangent_condition: u8,
    degree: u8,
    parameter_body: NativeBytes<&'a [u8]>,
    control_point_ids: [u32; 4],
    successor_reference: u32,
    control_point_bodies: &'a [NativeBytes<Vec<u8>>; 4],
    control_points: [Option<[f64; 2]>; 4],
    terminal_reference: u32,
    pub(super) offset: usize,
    surface_row_offset: usize,
    pub(super) source_section: &'a str,
}

struct CurveScalarToken<'a>(&'a crate::curve::CurveParameterScalar);

impl Serialize for CurveScalarToken<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("CreoCurveParameterScalar", 4)?;
        record.serialize_field("value", &self.0.value)?;
        record.serialize_field("raw", &NativeBytes::from(self.0.raw.as_slice()))?;
        record.serialize_field("offset", &self.0.offset)?;
        record.serialize_field("length", &self.0.raw.len())?;
        record.end()
    }
}

struct CurveReference<'a>(&'a crate::curve::CurveParameterReference);

impl Serialize for CurveReference<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("CreoCurveParameterReference", 3)?;
        record.serialize_field("entity_id", &self.0.entity_id)?;
        record.serialize_field("offset", &self.0.offset)?;
        record.serialize_field("length", &self.0.length)?;
        record.end()
    }
}

struct CurveOpaqueSpan<'a>(&'a crate::curve::CurveParameterOpaqueSpan);

impl Serialize for CurveOpaqueSpan<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut record = serializer.serialize_struct("CreoCurveParameterOpaqueSpan", 3)?;
        record.serialize_field("raw", &NativeBytes::from(self.0.raw.as_slice()))?;
        record.serialize_field("offset", &self.0.offset)?;
        record.serialize_field("length", &self.0.raw.len())?;
        record.end()
    }
}

pub(super) fn surface_row_records<'a>(
    scan: &'a ContainerScan,
    rows: &'a [crate::surface::SurfaceRow],
    namespace: &str,
) -> Vec<CreoSurfaceRowRecord<'a>> {
    rows.iter()
        .map(|row| CreoSurfaceRowRecord {
            id: format!("creo:{namespace}:surface_row#{}", row.id),
            surface_id: row.id,
            type_byte: row.kind.canonical_type_byte(),
            surface_family: surface_family(row.kind),
            surface_variant: surface_variant(row.kind),
            feature_id: row.feature_id,
            reversed: row.reversed,
            boundary_type: row.boundary_type.code(),
            next_surface: row.next_surface,
            offset: row.offset,
            source_section: source_section_ref(scan, row.offset),
        })
        .collect()
}

pub(super) fn surface_prototype_records<'a>(
    scan: &'a ContainerScan,
    prototypes: &'a [crate::surface::SurfacePrototypeRecord],
    id_namespace: &str,
) -> Vec<CreoSurfacePrototypeRecord<'a>> {
    use crate::surface::SurfacePrototypeFamily;
    let mut unique_knots = BTreeMap::new();
    for record in prototypes {
        cadmpeg_core::decode::insert_unique_with(&mut unique_knots, record.offset, || {
            record.tabulated_cylinder_cubic_knots()
        });
    }
    let mut records = Vec::new();
    for record in prototypes {
        let id = format!("creo:{id_namespace}:surface_prototype#{}", record.offset);
        let source_section = source_section_ref(scan, record.offset);
        let family = match &record.family {
            SurfacePrototypeFamily::Plane => std::borrow::Cow::Borrowed("plane"),
            SurfacePrototypeFamily::Cylinder => std::borrow::Cow::Borrowed("cylinder"),
            SurfacePrototypeFamily::Cone => std::borrow::Cow::Borrowed("cone"),
            SurfacePrototypeFamily::Torus(_) => std::borrow::Cow::Borrowed("torus_or_sphere"),
            SurfacePrototypeFamily::Spline(_) => std::borrow::Cow::Borrowed("spline"),
            SurfacePrototypeFamily::Fillet(_) => std::borrow::Cow::Borrowed("fillet"),
            SurfacePrototypeFamily::Extrusion(_) => std::borrow::Cow::Borrowed("extrusion"),
            SurfacePrototypeFamily::Other(name) => std::borrow::Cow::Owned(format!("other:{name}")),
        };
        let knots = unique_knots.get(&record.offset).copied().flatten();
        let mut parameters = Vec::new();
        for parameter in &record.parameters {
            let value = if parameter.name == "params" {
                knots.map_or(
                    SurfaceNamedValueProjection::Generic(&parameter.value),
                    SurfaceNamedValueProjection::CubicKnots,
                )
            } else {
                SurfaceNamedValueProjection::Generic(&parameter.value)
            };
            parameters.push(CreoSurfaceNamedParameterRecord {
                name: &parameter.name,
                value,
                body: (&parameter.body).into(),
                offset: parameter.offset,
                value_offset: parameter.value_offset,
            });
        }
        records.push(CreoSurfacePrototypeRecord {
            id,
            declared_family: record.family.name(),
            family,
            parameters,
            offset: record.offset,
            source_section,
        });
    }
    records
}

pub(super) fn surface_contour_records<'a>(
    scan: &'a ContainerScan,
    contours: &'a [crate::surface::SurfaceContourRecord],
    namespace: &str,
) -> Vec<CreoSurfaceContourRecord<'a>> {
    let mut records = Vec::new();
    for record in contours {
        let id = format!(
            "creo:{namespace}:surface_contour#{}-{}",
            record.surface_id, record.offset
        );
        records.push(CreoSurfaceContourRecord {
            id,
            surface_id: record.surface_id,
            chain_index: record.chain_index,
            curve_header_id: record.curve_header_id,
            trv: record.trv,
            parameter_envelope: record.parameter_envelope,
            separator_reference: record.separator_reference,
            body: (&record.body).into(),
            offset: record.offset,
            envelope_offset: record.envelope_offset,
            surface_row_offset: record.surface_row_offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

#[cfg(test)]
mod surface_projection_tests {
    use super::surface_prototype_records;
    use crate::surface::arrays::CountedScalars;
    use crate::surface::{
        SurfaceNamedParameter, SurfaceNamedValue, SurfacePrototypeFamily, SurfacePrototypeRecord,
    };
    use cadmpeg_core::serde_erase::json;

    fn owned_cubic_prototype() -> SurfacePrototypeRecord {
        let values = [
            ("type", SurfaceNamedValue::CompactInt(19), vec![19]),
            ("degree", SurfaceNamedValue::CompactInt(3), vec![3]),
            (
                "params",
                SurfaceNamedValue::CountedScalarArray(
                    CountedScalars::empty(8).expect("generic diagnostic slots"),
                ),
                vec![0xf8, 8, 0x18, 0xe6, 0x0f, 0xe6],
            ),
            (
                "c_pnts",
                SurfaceNamedValue::ContiguousEntityReferences(vec![1, 2, 3, 4]),
                vec![0xf8, 4, 0xf7, 1, 0xfb, 0xe2],
            ),
        ];
        SurfacePrototypeRecord {
            family: SurfacePrototypeFamily::Extrusion(
                crate::surface::ExtrusionLabel::TabulatedCylinder,
            ),
            parameters: values
                .into_iter()
                .enumerate()
                .map(|(offset, (name, value, body))| SurfaceNamedParameter {
                    name: name.into(),
                    value,
                    body,
                    offset,
                    value_offset: offset + 1,
                })
                .collect(),
            offset: 11,
        }
    }

    #[test]
    fn owned_cubic_params_project_knots_without_mutating_generic_diagnostics() {
        let scan = crate::test_support::empty_container_scan();
        let prototype = owned_cubic_prototype();
        let unchanged = prototype.clone();
        let records =
            surface_prototype_records(&scan, std::slice::from_ref(&prototype), "visibgeom");
        let value = json::to_value(&records[0]).expect("owned parameter serializes");
        let params = &value["parameters"][2];
        assert_eq!(params["value_kind"], "cubic_knots");
        assert_eq!(
            params["scalar_values"],
            cadmpeg_core::json!([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
        );
        assert_eq!(params["scalar_count"], 8);
        assert_eq!(params["scalar_tokens"], cadmpeg_core::json!([]));
        assert_eq!(
            crate::test_support::native_bytes(&params["body"]),
            [0xf8, 8, 0x18, 0xe6, 0x0f, 0xe6]
        );
        assert_eq!(prototype, unchanged);
        let SurfaceNamedValue::CountedScalarArray(generic) = &prototype.parameters[2].value else {
            panic!("generic representation retained")
        };
        assert_eq!(generic.values(), &[None; 8]);
    }

    #[test]
    fn owned_cubic_params_abstain_on_incomplete_or_conflicting_owners() {
        let scan = crate::test_support::empty_container_scan();
        let original = owned_cubic_prototype();
        let mut cases = Vec::new();
        let mut other = original.clone();
        other.family = SurfacePrototypeFamily::Plane;
        cases.push(other);
        let mut other = original.clone();
        other.parameters[0].value = SurfaceNamedValue::CompactInt(12);
        cases.push(other);
        let mut other = original.clone();
        other.parameters[1].value = SurfaceNamedValue::CompactInt(2);
        cases.push(other);
        let mut other = original.clone();
        other.parameters.remove(2);
        cases.push(other);
        let mut other = original.clone();
        other.parameters.push(other.parameters[2].clone());
        cases.push(other);
        let mut other = original.clone();
        other.parameters.push(other.parameters[0].clone());
        cases.push(other);
        let mut other = original.clone();
        other.parameters[3].value = SurfaceNamedValue::ContiguousEntityReferences(vec![1, 2, 3]);
        cases.push(other);
        let mut other = original.clone();
        other.parameters[3].value = SurfaceNamedValue::ContiguousEntityReferences(vec![1, 2, 2, 3]);
        cases.push(other);
        let mut other = original.clone();
        other.parameters[3].value = SurfaceNamedValue::ContiguousEntityReferences(vec![1, 2, 4, 5]);
        cases.push(other);
        for body in [
            vec![0xf8, 7, 0x18, 0xe6, 0x0f, 0xe6],
            vec![0xf8, 8, 0x18, 0xe6, 0x18, 0xe6],
            vec![0xf8, 8, 0x18, 0xe6, 0x0f, 0xe6, 0xe3],
            vec![0xf8, 8, 0x18, 0xe6, 0x0f],
        ] {
            let mut other = original.clone();
            other.parameters[2].body = body;
            cases.push(other);
        }
        for prototype in cases {
            assert!(prototype.tabulated_cylinder_cubic_knots().is_none());
            let records =
                surface_prototype_records(&scan, std::slice::from_ref(&prototype), "visibgeom");
            let value = json::to_value(&records[0]).expect("unqualified parameter serializes");
            assert!(value["parameters"]
                .as_array()
                .expect("parameters")
                .iter()
                .all(|p| p["value_kind"] != "cubic_knots"));
        }
        let duplicates = [original.clone(), original];
        for record in surface_prototype_records(&scan, &duplicates, "visibgeom") {
            let value = json::to_value(record).expect("duplicate diagnostic record");
            assert_eq!(value["parameters"][2]["value_kind"], "counted_scalar_array");
        }
    }
}

pub(super) fn curve_parameter_records<'a>(
    scan: &'a ContainerScan,
    parameters: &'a [crate::curve::CurveParameterRecord],
    id_namespace: &str,
) -> Vec<CreoCurveParameterRecord<'a>> {
    let unique = cadmpeg_core::decode::unique_keys(parameters.iter().map(|r| r.curve_id));
    let prefix = format!("creo:{id_namespace}:curve_parameter#");
    parameters
        .iter()
        .map(|record| CreoCurveParameterRecord {
            id: repeated_number_id(&prefix, record.curve_id, record.offset, &unique),
            curve_id: record.curve_id,
            type_byte: record.type_byte,
            body: (&record.body).into(),
            scalar_values: ProjectSeq(&record.scalar_tokens, |token| token.value),
            scalar_tokens: ProjectSeq(&record.scalar_tokens, CurveScalarToken),
            skipped_references: ProjectSeq(&record.references, |reference| reference.entity_id),
            references: ProjectSeq(&record.references, CurveReference),
            opaque_spans: ProjectSeq(&record.opaque_spans, CurveOpaqueSpan),
            reference_geometry: record.reference_geometry,
            suffix: "unique",
            suffix_candidate_count: None,
            offset: record.offset,
            body_offset: record.body_offset,
            suffix_offset: record.suffix_offset,
            source_section: source_section_ref(scan, record.offset),
        })
        .collect()
}

pub(super) fn cross_section_curve_row_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoCrossSectionCurveRowRecord<'a>> {
    let unique =
        cadmpeg_core::decode::unique_keys(scan.curves.cross_section_rows.iter().map(|r| r.id));
    scan.curves
        .cross_section_rows
        .iter()
        .map(|row| CreoCrossSectionCurveRowRecord {
            id: repeated_number_id(
                "creo:cross_section_geometry:curve_row#",
                row.id,
                row.offset,
                &unique,
            ),
            curve_id: row.id,
            type_byte: row.type_byte,
            feature_id: row.feature_id,
            directions: (row.directions).into(),
            suffix: row.suffix,
            body: (&row.body).into(),
            scalar_values: ProjectSeq(&row.scalar_tokens, |token| token.value),
            scalar_tokens: ProjectSeq(&row.scalar_tokens, CurveScalarToken),
            references: ProjectSeq(&row.references, CurveReference),
            opaque_spans: ProjectSeq(&row.opaque_spans, CurveOpaqueSpan),
            offset: row.offset,
            source_section: source_section_ref(scan, row.offset),
        })
        .collect()
}

pub(super) fn curve_topology_row_records<'a>(
    scan: &'a ContainerScan,
    rows: &'a [crate::curve::CurveTopologyRow],
    id_namespace: &str,
) -> Vec<CreoCurveTopologyRowRecord<'a>> {
    let unique = cadmpeg_core::decode::unique_keys(rows.iter().map(|r| r.id));
    let prefix = format!("creo:{id_namespace}:curve_topology#");
    rows.iter()
        .map(|row| CreoCurveTopologyRowRecord {
            id: repeated_number_id(&prefix, row.id, row.offset, &unique),
            curve_id: row.id,
            type_byte: row.type_byte,
            feature_id: row.feature_id,
            directions: (row.directions).into(),
            faces: row.stored_face_ids(),
            next_edges: row.next_edges,
            offset: row.offset,
            source_section: source_section_ref(scan, row.offset),
        })
        .collect()
}

pub(super) fn tabulated_cylinder_curve_replay_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoTabulatedCylinderCurveReplayRecord<'a>> {
    let unique = cadmpeg_core::decode::unique_keys(
        scan.curves
            .tabulated_cylinder_replays
            .iter()
            .map(|record| record.surface_id),
    );
    let mut records = Vec::new();
    for record in &scan.curves.tabulated_cylinder_replays {
        let id = repeated_number_id(
            "creo:visibgeom:tabulated_cylinder_curve_replay#",
            record.surface_id,
            record.offset,
            &unique,
        );
        records.push(CreoTabulatedCylinderCurveReplayRecord {
            id,
            body: (&record.body).into(),
            surface_id: record.surface_id,
            curve_id: record.curve_id,
            curve_type: record.curve_type,
            flip: record.flip,
            tangent_condition: record.tangent_condition,
            degree: record.degree,
            parameter_body: (&record.parameter_body).into(),
            control_point_ids: record.control_point_ids,
            successor_reference: record.successor_reference,
            control_point_bodies: &record.control_point_bodies,
            control_points: record.control_points,
            terminal_reference: record.terminal_reference,
            offset: record.offset,
            surface_row_offset: record.surface_row_offset,
            source_section: source_section_ref(scan, record.offset),
        });
    }
    records
}

pub(super) fn surface_parameter_records<'a>(
    scan: &'a ContainerScan,
    rows: impl IntoIterator<Item = &'a crate::surface::SurfaceRow, IntoIter: Clone>,
    parameters: impl IntoIterator<Item = &'a crate::surface::SurfaceParameterRecord> + Clone,
    namespace: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<CreoSurfaceParameterRecord<'a>> {
    let rows = rows.into_iter();
    let unique = cadmpeg_core::decode::unique_keys(
        parameters
            .clone()
            .into_iter()
            .map(|record| record.surface_id),
    );
    let prefix = format!("creo:{namespace}:surface_parameter#");
    let mut records = Vec::new();
    for record in parameters {
        let Some(row) = crate::surface::unique_surface_row(rows.clone(), record.surface_id) else {
            let (code, reason) = if rows.clone().any(|row| row.id == record.surface_id) {
                (
                    crate::loss::CreoLossCode::SurfaceRowRepeated,
                    "matches more than one surface row",
                )
            } else {
                (
                    crate::loss::CreoLossCode::PhysicalGeometryOwnerUnresolved,
                    "has no matching surface row",
                )
            };
            losses.push(code.note(format!(
                "surface parameter record for surface {} in {namespace} at offset {} {reason} and is omitted from the native parameter table",
                record.surface_id, record.offset
            )));
            continue;
        };
        let surface_family = surface_family(row.kind);
        let boundary = match record.boundary {
            crate::surface::SurfaceBodyBoundary::CompoundClose => "compound_close",
            crate::surface::SurfaceBodyBoundary::NextRow => "next_row",
            crate::surface::SurfaceBodyBoundary::NamedRecord => "named_record",
            crate::surface::SurfaceBodyBoundary::SectionEnd => "section_end",
        };
        let id = repeated_number_id(&prefix, record.surface_id, record.offset, &unique);
        records.push(CreoSurfaceParameterRecord {
            id,
            surface_id: record.surface_id,
            surface_type_byte: row.kind.canonical_type_byte(),
            surface_family,
            boundary,
            body: (&record.body).into(),
            slots: &record.scalar_tokens,
            opaque_spans: &record.opaque_spans,
            scalar_frames: &record.scalar_frames,
            terminal_scalar_frame: record.terminal_scalar_frame(),
            tabulated_cylinder_frame: record.tabulated_cylinder_frame().map(|frame| {
                CreoTabulatedCylinderFrame {
                    values: frame.values().get(),
                    prefixes: frame.prefixes().into(),
                }
            }),
            positional_cylinder_frame: record.positional_cylinder_frame().map(|frame| {
                CreoPositionalCylinderFrame {
                    origin: frame.frame().origin(),
                    axis: frame.frame().axis(),
                    ref_direction: frame.frame().ref_direction(),
                    radius: frame.radius().get(),
                    length: frame.length().map(cadmpeg_ir::scalar::PositiveLength::get),
                }
            }),
            split_cylinder_outline_bounds: record.split_cylinder_outline_bounds(),
            positional_cone_frame: record.positional_cone_frame().map(|frame| {
                CreoPositionalConeFrame {
                    apex: frame.frame().origin(),
                    axis: frame.frame().axis(),
                    ref_direction: frame.frame().ref_direction(),
                    half_angle: frame.half_angle().get().get(),
                }
            }),
            positional_torus_frame: record.positional_torus_frame().map(|frame| {
                CreoPositionalTorusFrame {
                    center: frame.frame().origin(),
                    axis: frame.frame().axis(),
                    ref_direction: frame.frame().ref_direction(),
                    major_radius: frame.major_radius().get(),
                    minor_radius: frame.minor_radius().get(),
                }
            }),
            torus_outline_frame: record
                .torus_outline_frame()
                .map(|frame| CreoTorusOutlineFrame {
                    values: frame.values,
                    selector: frame.selector,
                    offset: frame.offset,
                }),
            type26_five_coordinate_envelope: record.type26_five_coordinate_envelope().map(
                |envelope| CreoType26FiveCoordinateEnvelope {
                    values: envelope.values,
                    offset: envelope.offset,
                },
            ),
            type26_split_coordinate_envelope: record.type26_split_coordinate_envelope().map(
                |envelope| CreoType26SplitCoordinateEnvelope {
                    values: envelope.values,
                    offset: envelope.offset,
                },
            ),
            torus_radius_overrides: record.torus_radius_overrides().map(|overrides| {
                CreoTorusRadiusOverrides {
                    radius1: overrides.radius1,
                    radius2: overrides.radius2,
                    radius2_encoding: match overrides.radius2_encoding {
                        crate::surface::TorusRadius2Encoding::Direct => "direct",
                        crate::surface::TorusRadius2Encoding::OuterRingDifference => {
                            "outer_ring_difference"
                        }
                    },
                    offset: overrides.offset,
                }
            }),
            replayed_torus_minor_radius: replayed_torus_minor_radius(scan, row, record),
            cone_half_angle_override: record.cone_half_angle_override().map(|half_angle| {
                CreoConeHalfAngleOverride {
                    radians: half_angle.radians.get().get(),
                    offset: half_angle.offset,
                }
            }),
            extrusion_direction: record.extrusion_direction(),
            row_offset: record.offset,
            body_offset: record.body_offset,
            source_section: source_section_ref(scan, record.body_offset),
        });
    }
    records
}

pub(super) fn feature_operation_state_records<'a>(
    scan: &'a ContainerScan<'_>,
) -> Result<Vec<CreoFeatureOperationState<'a>>, CodecError> {
    let mut current_offsets = BTreeMap::new();
    for state in &scan.features.operations {
        current_offsets.insert(state.feature_id, state.offset);
    }
    let mut ordinals = BTreeMap::<u32, usize>::new();
    let mut records = Vec::new();
    for state in &scan.features.operation_states {
        let state_ordinal = ordinals.get(&state.feature_id).copied().unwrap_or_default();
        let next_ordinal = state_ordinal.checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("Creo native feature state ordinal overflows")
        })?;
        ordinals.insert(state.feature_id, next_ordinal);
        let name = CreoOperationNameRecord {
            display_name_stored: state.name.display_name_stored(),
            stored_name: state
                .name
                .stored_name_bytes()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
            stored_name_bytes: state.name.stored_name_bytes().map(NativeBytes::from),
            identifier_keyword: state.name.identifier_keyword(),
        };
        let id = format!(
            "creo:mdlstatus:feature_state#{}:{state_ordinal}",
            state.feature_id
        );
        records.push(CreoFeatureOperationState {
            id,
            feature_id: state.feature_id,
            state_ordinal,
            current: current_offsets.get(&state.feature_id) == Some(&state.offset),
            family: state.kind.as_str(),
            name,
            recipe: state
                .recipe
                .candidate()
                .map(crate::feature::operations::FeatureRecipe::name),
            recipe_conflict: state.recipe.is_conflicting().then_some(true),
            display_state_conflict: state.display_state_conflict.then_some(true),
            root_schema_class: state.root_schema_class().map(SchemaClass::code),
            parent_feature_id: state.parent_feature_id(),
            offset: state.offset,
        });
    }
    for record in &mut records {
        record.current &= ordinals.get(&record.feature_id) == Some(&1);
    }
    Ok(records)
}

pub(super) fn feature_reference_name_records(
    scan: &ContainerScan,
) -> Vec<CreoFeatureReferenceNameRecord> {
    let mut records = Vec::new();
    for record in &scan.features.reference_names {
        let id = offset_record_id("creo:mdlrefinfo:feature_name", record.offset);
        let name = String::from_utf8_lossy(&record.name_bytes).into_owned();
        let name_bytes = record.name_bytes.clone();
        records.push(CreoFeatureReferenceNameRecord {
            id,
            owner_feature_id: record.feature_id,
            name,
            name_bytes: (name_bytes).into(),
            own_reference_id: record.own_reference_id,
            reference_type: record.reference_type,
            offset: record.offset,
        });
    }
    records
}

#[derive(Serialize)]
pub(super) struct CreoPcurveEndpointRecord {
    pub(super) id: String,
    curve_id: u32,
    faces: [u32; 2],
    face_0_endpoints: [[f64; 2]; 2],
    face_1_endpoints: [[f64; 2]; 2],
    source_form: &'static str,
}

pub(super) fn pcurve_endpoint_records(
    scan: &ContainerScan,
) -> Vec<(CreoPcurveEndpointRecord, usize)> {
    let mut records = Vec::new();
    let positional =
        cadmpeg_core::decode::unique_keys(scan.curves.pcurves.iter().map(|pcurve| pcurve.curve_id));
    for pcurve in &scan.curves.pcurves {
        let id = repeated_number_id(
            "creo:visibgeom:pcurve_endpoints#",
            pcurve.curve_id,
            pcurve.offset,
            &positional,
        );
        records.push((
            CreoPcurveEndpointRecord {
                id,
                curve_id: pcurve.curve_id,
                faces: pcurve.stored_face_ids(),
                face_0_endpoints: pcurve.face_0_endpoints,
                face_1_endpoints: pcurve.face_1_endpoints,
                source_form: "positional",
            },
            pcurve.offset,
        ));
    }
    let prototypes = cadmpeg_core::decode::unique_keys(
        scan.curves
            .bound_prototype_pcurves
            .iter()
            .map(|pcurve| pcurve.curve_id),
    );
    for pcurve in &scan.curves.bound_prototype_pcurves {
        let id = repeated_number_id(
            "creo:visibgeom:prototype_pcurve_endpoints#",
            pcurve.curve_id,
            pcurve.offset,
            &prototypes,
        );
        records.push((
            CreoPcurveEndpointRecord {
                id,
                curve_id: pcurve.curve_id,
                faces: pcurve.stored_face_ids(),
                face_0_endpoints: pcurve.face_0_endpoints,
                face_1_endpoints: pcurve.face_1_endpoints,
                source_form: "prototype",
            },
            pcurve.offset,
        ));
    }
    records.as_mut_slice().sort_by_key(|(_, left)| *left);
    records
}

fn curve_expression_assignment_projection(
    assignment: &crate::curve::CurveExpressionAssignment,
) -> CreoCurveExpressionAssignment<'_> {
    CreoCurveExpressionAssignment {
        target: &assignment.target,
        expression: &assignment.expression,
        dependencies: &assignment.dependencies,
        value: assignment.value.as_ref(),
        activation: assignment.activation.token(),
        offset: assignment.offset,
    }
}

pub(super) fn curve_expression_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoCurveExpressionRecord<'a>> {
    let mut records = Vec::new();
    for record in &scan.curves.expressions {
        let id = curve_expression_record_id(record);
        let mut lines = Vec::new();
        for line in &record.lines {
            lines.push(CreoCurveExpressionLine {
                text: &line.text,
                offset: line.offset,
            });
        }
        let mut assignments = Vec::new();
        for assignment in &record.assignments {
            assignments.push(curve_expression_assignment_projection(assignment));
        }
        let mut solve_blocks = Vec::new();
        for block in &record.solve_blocks {
            let mut equations = Vec::new();
            for equation in &block.equations {
                equations.push(CreoCurveExpressionEquation {
                    left: &equation.left,
                    right: &equation.right,
                    dependencies: &equation.dependencies,
                    offset: equation.offset,
                });
            }
            let mut block_assignments = Vec::new();
            for assignment in &block.assignments {
                block_assignments.push(curve_expression_assignment_projection(assignment));
            }
            solve_blocks.push(CreoCurveExpressionSolveBlock {
                equations,
                assignments: block_assignments,
                variables: ProjectSeq(&block.unknowns, |unknown| &unknown.name),
                solutions: ProjectSeq(&block.unknowns, |unknown| &unknown.solution),
                offset: block.offset,
                for_offset: block.for_offset,
            });
        }
        records.push(CreoCurveExpressionRecord {
            id,
            entity_type: "crv_fr_eqn",
            entity_id: record.entity_id,
            backup: record.backup,
            local_system: record.local_system.as_ref().map(|frame| {
                CreoCurveExpressionLocalSystem {
                    dimensions: frame.dimensions,
                    count: frame.count,
                    body: (&frame.body).into(),
                    explicit_slots: frame
                        .explicit_slots
                        .map(cadmpeg_ir::scalar::FiniteVector::get),
                    offset: frame.offset,
                }
            }),
            lines,
            assignments,
            solve_blocks,
            unresolved_solve_control: record.unresolved_solve_control,
            prohibited_constructs: &record.prohibited_constructs,
        });
    }
    records
}

pub(super) fn sketch_records<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &'a ContainerScan,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Vec<CreoSketchRecord<'a>>, cadmpeg_core::CodecError> {
    let counts = definition_id_counts(scan);
    let mut records = Vec::new();
    for definition in &scan.features.definitions {
        if !feature_definition_has_sketch_design(definition) {
            continue;
        }
        let id = definition_scoped_id(&counts, definition, "creo:featdefs:sketch");
        let source_section = source_section_ref(scan, definition.offset).to_owned();
        let owned_coordinates;
        let owned_points;
        let (resolved_coordinates, resolved_points) = match source_carriers
            .resolved_section(definition.offset, definition.identity.id())
        {
            Some(section) => (&section.coordinates, &section.points),
            None => {
                owned_coordinates = resolved_section_coordinates(ctx, definition)?;
                owned_points = super::sketch::coordinates::resolved_section_points_from_coordinates(
                    &owned_coordinates,
                );
                (&owned_coordinates, &owned_points)
            }
        };
        let owned_radii;
        let resolved_radii = match source_carriers
            .resolved_section_radii(definition.offset, definition.identity.id())
        {
            Some(radii) => radii,
            None => {
                owned_radii = section_radii_with_coordinates(definition, resolved_coordinates);
                &owned_radii
            }
        };
        let resolved_scalars =
            section_scalar_values_with_coordinates(definition, resolved_coordinates);
        let owned_trim_vertices;
        let trim_vertex_coordinates = match source_carriers
            .resolved_trim_vertex_coordinates(definition.offset, definition.identity.id())
        {
            Some(coordinates) => coordinates,
            None => {
                owned_trim_vertices = super::sketch::intersect::resolved_trim_vertex_coordinates(
                    definition,
                    resolved_points,
                    resolved_radii,
                );
                &owned_trim_vertices
            }
        };
        let record = CreoSketchRecord {
            id,
            definition_id: definition.identity.id(),
            owner_feature_id: definition.identity.owner_feature_id(),
            source_section,
            offset: definition.offset,
            section_3d: definition
                .section_3d
                .as_ref()
                .map(|section| CreoSketchSection3d {
                    sketch_plane_entity_id: section.sketch_plane_entity_id,
                    sketch_plane_flip: section.sketch_plane_flip.map(binary_flag_value),
                    reference_planes: &section.reference_planes,
                    reference_plane_datum_geometry_id: section.reference_plane_datum_geometry_id,
                    orientation: CreoSketchSectionOrientation {
                        section_flip: section.orientation.section_flip.map(binary_flag_value),
                        reference_type: section.orientation.reference_type,
                        segment_id: section.orientation.segment_id,
                        reference_flip: section.orientation.reference_flip.map(binary_flag_value),
                    },
                    dimension_ids: &section.dimension_ids,
                    offset: section.offset,
                }),
            table_headers: sketch_table_headers(definition)?,
            section_points: sketch_section_point_records(definition),
            solved_external_ids: definition
                .trim_entities
                .iter()
                .flat_map(|table| table.solved_external_ids.iter().copied())
                .collect::<Vec<_>>(),
            variables: (definition.variables.iter().flat_map(|table| &table.rows))
                .map(|row| {
                    Ok::<_, CodecError>(CreoSketchVariable {
                        variable_type: row.variable_type.code(),
                        key: row.key,
                        value: row.value.value(),
                        value_body: row.value_body.clone().into(),
                        guess: row.guess.value(),
                        guess_body: row.guess_body.clone().into(),
                        known: row.known,
                        homogeneity: row.homogeneity,
                        uvar_id: row.uvar_id,
                        resolved_value: if row.value == ScalarLane::OpaqueFullWidth {
                            None
                        } else {
                            match row.variable_type {
                                VariableType::U => resolved_coordinates
                                    .get(&row.key)
                                    .and_then(|point| point[0]),
                                VariableType::V => resolved_coordinates
                                    .get(&row.key)
                                    .and_then(|point| point[1]),
                                VariableType::Radius => resolved_radii.get(&row.key).copied(),
                                _ => resolved_scalars.get(&(row.variable_type, row.key)).copied(),
                            }
                        },
                        offset: row.offset,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
            equations: (crate::feature::definitions::equation_table(
                &definition.body,
                0,
                definition.body.len(),
            )
            .into_iter()
            .flat_map(|table| table.rows))
            .map(|equation| {
                Ok::<_, CodecError>(CreoSketchEquation {
                    equation_id: equation.equation_id,
                    function_id: equation.function_id,
                    explicit_argument_count: equation.explicit_argument_count,
                    arguments: equation.arguments,
                    arguments_body: equation.arguments_body.into(),
                    auxiliary_body: equation.auxiliary_body.into(),
                    body: equation.body.into(),
                    offset: definition.body_position(equation.offset)?.source()?.get(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
            segments: (definition
                .segments
                .iter()
                .flat_map(|table| table.rows.ordinary()))
            .map(|segment| {
                Ok::<_, CodecError>(CreoSketchSegment {
                    external_id: segment.external_id,
                    kind: match segment.kind {
                        crate::feature::definitions::FeatureSegmentKind::Line(_) => "line",
                        crate::feature::definitions::FeatureSegmentKind::Arc(_) => "arc",
                        crate::feature::definitions::FeatureSegmentKind::Point(_) => "point",
                    },
                    point_ids: segment.point_ids(),
                    center_id: segment.center_id,
                    directions: segment.directions,
                    arc_orientation: segment.arc_orientation,
                    vertical_horizontal_constraint: segment.vertical_horizontal,
                    radius_dimension_id: segment.radius_ref,
                    secondary_radius_dimension_id: segment.radius2_ref,
                    body: segment.body.clone().into(),
                    offset: segment.offset,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
            circle_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.circles())
                .map(|segment| CreoSketchCircleSegment {
                    external_id: segment.external_id,
                    center_id: segment.center_id,
                    radius_dimension_id: segment.radius_ref,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            point_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.points())
                .map(|segment| CreoSketchPointSegment {
                    external_id: segment.external_id,
                    point_id: segment.point_id,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            centered_line_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.centered_lines())
                .map(|segment| CreoSketchCenteredLineSegment {
                    external_id: segment.external_id,
                    center_id: segment.center_id,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            reference_line_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.reference_lines())
                .map(|segment| CreoSketchReferenceLineSegment {
                    external_id: segment.external_id,
                    point_ids: segment.point_ids,
                    directions: segment.directions,
                    vertical_horizontal_constraint: segment.vertical_horizontal,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            bounded_curve_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.bounded_curves())
                .map(|segment| CreoSketchBoundedCurveSegment {
                    external_id: segment.external_id,
                    point_ids: segment.point_ids,
                    center_id: segment.center_id,
                    directions: segment.directions,
                    arc_orientation: segment.arc_orientation,
                    vertical_horizontal_constraint: segment.vertical_horizontal,
                    radius_dimension_id: segment.radius_ref,
                    secondary_radius_dimension_id: segment.radius2_ref,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            conic_segments: definition
                .segments
                .iter()
                .flat_map(|table| table.rows.conics())
                .map(|segment| CreoSketchConicSegment {
                    external_id: segment.external_id,
                    center_id: segment.center_id,
                    first_coefficient_ref: segment.first_coefficient_ref,
                    second_coefficient_ref: segment.second_coefficient_ref,
                    offset: segment.offset,
                })
                .collect::<Vec<_>>(),
            opaque_segments: (definition
                .segments
                .iter()
                .flat_map(|table| table.rows.opaque()))
            .map(|segment| {
                Ok::<_, CodecError>(CreoSketchOpaqueSegment {
                    external_id: segment.external_id,
                    kind: segment.kind,
                    point_ids: segment.point_ids,
                    center_id: segment.center_id,
                    directions: segment.directions,
                    arc_orientation: segment.arc_orientation,
                    vertical_horizontal_constraint: segment.vertical_horizontal,
                    radius_dimension_id: segment.radius_ref,
                    secondary_radius_dimension_id: segment.radius2_ref,
                    body: segment.body.clone().into(),
                    offset: segment.offset,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
            trim_entities: definition
                .trim_entities
                .iter()
                .flat_map(|table| &table.rows)
                .map(|entity| CreoSketchTrimEntity {
                    external_id: entity.external_id,
                    mode: entity.mode,
                    vertices: entity.vertices,
                    center_vertex: entity.center_vertex(),
                    kind: match entity.kind {
                        crate::feature::definitions::TrimEntityKind::Line => "line",
                        crate::feature::definitions::TrimEntityKind::Arc { .. } => "arc",
                    },
                    offset: entity.offset,
                })
                .collect::<Vec<_>>(),
            trim_vertices: (definition.trim_vertices.iter().flat_map(|table| {
                let complete = table.has_complete_bucket_frame();
                table.rows.iter().map(move |vertex| (complete, vertex))
            }))
            .map(|(complete, vertex)| {
                let section_coordinates = if complete {
                    resolved_trim_vertices.get(&vertex.vertex_id).copied()
                } else {
                    vertex.section_coordinates.map(|point| {
                        let point = point.get();
                        [point.u, point.v]
                    })
                };
                Ok::<_, CodecError>(CreoSketchTrimVertex {
                    vertex_id: vertex.vertex_id,
                    entities: vertex.entities.clone(),
                    section_coordinates: trim_vertex_coordinates.get(&vertex.vertex_id).copied(),
                    offset: vertex.offset,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
            order_rows: definition
                .order_table
                .iter()
                .flat_map(|table| &table.rows)
                .map(|row| CreoSketchOrderRow {
                    external_id: row.external_id,
                    internal_id: row.internal_id,
                    bitmask: row.bitmask,
                    offset: row.offset,
                })
                .collect::<Vec<_>>(),
            saved_entities: definition
                .saved_section
                .iter()
                .flat_map(|section| &section.entities)
                .map(|entity| match entity {
                    crate::feature::definitions::FeatureSavedEntity::Line(line) => {
                        CreoSketchSavedEntity::Line {
                            entity_id: line.entity_id,
                            references: &line.references,
                            attributes: &line.attributes,
                            endpoints: line.endpoints,
                            body: (&line.body).into(),
                            offset: line.offset,
                        }
                    }
                    crate::feature::definitions::FeatureSavedEntity::Arc(arc) => {
                        CreoSketchSavedEntity::Arc {
                            entity_id: arc.entity_id,
                            center: arc.center,
                            radius: arc.radius,
                            endpoints: arc.endpoints,
                            parameters: arc.parameters,
                            body: (&arc.body).into(),
                            offset: arc.offset,
                        }
                    }
                    crate::feature::definitions::FeatureSavedEntity::Circle(circle) => {
                        CreoSketchSavedEntity::Circle {
                            entity_id: circle.entity_id,
                            center: circle.center,
                            radius: circle.radius,
                            body: (&circle.body).into(),
                            offset: circle.offset,
                        }
                    }
                    crate::feature::definitions::FeatureSavedEntity::Conic(conic) => {
                        CreoSketchSavedEntity::Conic {
                            entity_id: conic.entity_id,
                            endpoints: conic.endpoints,
                            parameters: conic.parameters,
                            coefficients: conic.coefficients,
                            local_system: conic
                                .local_system
                                .map(cadmpeg_ir::scalar::FiniteVector::get),
                            body: (&conic.body).into(),
                            offset: conic.offset,
                        }
                    }
                    crate::feature::definitions::FeatureSavedEntity::Spline(spline) => {
                        CreoSketchSavedEntity::Spline {
                            entity_id: spline.entity_id,
                            declared_point_count: spline.declared_point_count,
                            interpolation_points: &spline.interpolation_points,
                            interpolation_points_body: (&spline.interpolation_points_body).into(),
                            endpoint_tangents: crate::decode::native_records::SplineTangents(
                                spline.endpoint_tangents.as_ref(),
                            ),
                            parameters: crate::decode::native_records::SplineParameters(
                                spline.parameters.as_ref(),
                            ),
                            offset: spline.offset,
                        }
                    }
                    crate::feature::definitions::FeatureSavedEntity::Dummy(dummy) => {
                        CreoSketchSavedEntity::Dummy {
                            entity_id: dummy.entity_id,
                            body: (&dummy.body).into(),
                            offset: dummy.offset,
                        }
                    }
                })
                .collect::<Vec<_>>(),
            dimensions: (definition.dimensions.iter().flat_map(|table| &table.rows))
                .map(|dimension| {
                    Ok::<_, CodecError>(CreoSketchDimension {
                        external_id: dimension.external_id,
                        dimension_type: dimension.dimension_type,
                        value: match &dimension.value {
                            crate::feature::definitions::DimensionValue::Resolved(value) => {
                                crate::feature::definitions::DimensionValue::Resolved(*value)
                            }
                            crate::feature::definitions::DimensionValue::UnresolvedToken(token) => {
                                crate::feature::definitions::DimensionValue::UnresolvedToken(
                                    token.clone(),
                                )
                            }
                            crate::feature::definitions::DimensionValue::Undefined => {
                                crate::feature::definitions::DimensionValue::Undefined
                            }
                        },
                        value_body: dimension.value_body.clone().into(),
                        unit: match dimension.unit() {
                            crate::feature::definitions::DimensionUnit::Radians => "radians",
                            crate::feature::definitions::DimensionUnit::Millimeters => {
                                "millimeters"
                            }
                            crate::feature::definitions::DimensionUnit::SchemaDefined => {
                                "schema_defined"
                            }
                        },
                        direction_byte: dimension.direction_byte,
                        auxiliary_value: dimension.auxiliary_value,
                        auxiliary_body: dimension.auxiliary_body.clone().into(),
                        references: dimension
                            .references
                            .as_ref()
                            .map(
                                |table| -> Result<CreoSketchDimensionReferenceTable, CodecError> {
                                    Ok::<_, CodecError>(CreoSketchDimensionReferenceTable {
                                        declared_count: table.declared_count,
                                        entity_ref: table.entity_ref,
                                        rows: table
                                            .rows
                                            .iter()
                                            .map(|reference| CreoSketchDimensionReference {
                                                item_id: reference.item_id,
                                                sense: reference.sense,
                                                point: reference.point,
                                                offset: reference.offset,
                                            })
                                            .collect::<Vec<_>>(),
                                        offset: table.offset,
                                    })
                                },
                            )
                            .transpose()?,
                        offset: dimension.offset,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
            relations: (definition.relations.iter().flat_map(|table| &table.rows))
                .map(|relation| {
                    Ok::<_, CodecError>(CreoSketchRelation {
                        relation_id: relation.relation_id,
                        used: relation.used,
                        operands: relation.operands.clone().into(),
                        operand_vectors: relation.operand_vectors,
                        sign: relation.sign,
                        dimension_id: relation.dimension_id,
                        relation_type: relation.relation_type,
                        body: relation.body.clone().into(),
                        offset: relation.offset,
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
            skamps: (definition
                .relations
                .iter()
                .flat_map(FeatureRelationTable::skamps))
            .map(|skamp| {
                Ok::<_, CodecError>(CreoSketchSkamp {
                    id: skamp.id,
                    kind: skamp.kind,
                    flags: skamp.flags,
                    status: skamp.status,
                    items: skamp
                        .items
                        .iter()
                        .map(|item| CreoSketchSkampItem {
                            entity_id: item.entity_id,
                            sense: item.sense,
                        })
                        .collect::<Vec<_>>(),
                    offset: skamp.offset,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
            relation_triples: definition
                .relations
                .iter()
                .flat_map(FeatureRelationTable::triples)
                .map(|triple| CreoSketchRelationTriple {
                    relation: triple.relation_id,
                    equation: triple.equation_id,
                    skamp: triple.skamp_id,
                    offset: triple.offset,
                })
                .collect::<Vec<_>>(),
        };
        records.push(record);
    }
    Ok(records)
}

pub(super) fn sketch_section_point_records(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> Vec<CreoSketchSectionPoint> {
    let Some(variables) = &definition.variables else {
        return Vec::new();
    };
    let crate::feature::definitions::ReconciledPoints { points, ambiguous } =
        variables.reconciled_points();
    let mut point_ids = BTreeSet::new();
    for point_id in points.keys().copied().chain(ambiguous.iter().copied()) {
        point_ids.insert(point_id);
    }
    point_ids
        .into_iter()
        .map(|point_id| {
            let [u, v] = points.get(&point_id).copied().unwrap_or([None; 2]);
            let state = if ambiguous.contains(&point_id) {
                CreoSketchPointState::Conflicting
            } else {
                match (u, v) {
                    (Some(u), Some(v)) => CreoSketchPointState::Resolved([u, v]),
                    (Some(u), None) => CreoSketchPointState::PartialU(u),
                    (None, Some(v)) => CreoSketchPointState::PartialV(v),
                    (None, None) => CreoSketchPointState::Unresolved,
                }
            };
            CreoSketchSectionPoint { point_id, state }
        })
        .collect::<Vec<_>>()
}

pub(super) fn feature_definition_records<'a>(
    scan: &'a ContainerScan,
) -> Vec<CreoFeatureDefinitionRecord<'a>> {
    let counts = definition_id_counts(scan);
    let mut records = Vec::new();
    for definition in &scan.features.definitions {
        let id = definition_scoped_id(&counts, definition, "creo:featdefs:feature_definition");
        let sketch = model_sketch_id_with_counts(&counts, definition);
        let mut parameter_frames = Vec::new();
        for frame in &definition.parameter_frames {
            parameter_frames.push(CreoFeatureParameterFrame {
                kind: match frame.kind {
                    crate::feature::definitions::FeatureParameterFrameKind::LocalSystem => {
                        "local_system"
                    }
                    crate::feature::definitions::FeatureParameterFrameKind::Transform => {
                        "transform"
                    }
                },
                body: (&frame.body).into(),
                decoded_values: frame
                    .decoded_values
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
                offset: frame.offset,
            });
        }
        let mut outlines = Vec::new();
        for outline in &definition.outlines {
            outlines.push(CreoFeatureOutline {
                phase: match outline.phase {
                    crate::feature::definitions::OutlinePhase::PreRollback => "pre_rollback",
                    crate::feature::definitions::OutlinePhase::PostRollback => "post_rollback",
                    crate::feature::definitions::OutlinePhase::PostRegen => "post_regen",
                },
                local_values: ProjectSeq(&outline.local_scalars, |field| field.value),
                local_value_bodies: ProjectSeq(&outline.local_scalars, |field| {
                    NativeBytes::from(field.body.as_slice())
                }),
                offset: outline.offset,
            });
        }
        records.push(CreoFeatureDefinitionRecord {
            id,
            definition_id: definition.identity.id(),
            owner_feature_id: definition.identity.owner_feature_id(),
            sketch_segment_count: definition
                .segments
                .as_ref()
                .map_or(0, |segments| segments.rows.ordinary().count()),
            dimension_count: definition
                .dimensions
                .as_ref()
                .map_or(0, |dimensions| dimensions.rows.len()),
            section_profiles: scan
                .features
                .section_transforms
                .iter()
                .filter(|transform| transform.definition_id == definition.identity.id())
                .filter(|transform| {
                    super::uniqueness::unique_feature_definition_for_transform(
                        &scan.features.definitions,
                        transform,
                    )
                    .is_some_and(|matched| std::ptr::eq(matched, definition))
                })
                .filter_map(|transform| {
                    Some(CreoDefinitionProfile {
                        owner_feature_id: transform.feature_id,
                        sketch: sketch.as_ref()?.as_str().to_owned(),
                        normal: transform.normal(),
                    })
                })
                .collect(),
            source_section: source_section_ref(scan, definition.offset),
            body: (&definition.body).into(),
            parameter_frames,
            outlines,
            offset: definition.offset,
        });
    }
    records
}

pub(super) fn family_table_record(scan: &ContainerScan) -> Option<CreoFamilyTableRecord> {
    let record = scan.framing.family_table?;
    Some(CreoFamilyTableRecord {
        pointer: record.pointer,
        offset: record.offset,
    })
}

#[cfg(test)]
mod tests {
    use super::{feature_operation_state_records, feature_row_records};
    use cadmpeg_core::serde_erase::json;
    use std::collections::BTreeSet;

    fn operation_state_scan() -> crate::container::ContainerScan<'static> {
        use crate::feature::operations::{
            FeatureOperation, IdKeyword, OperationKind, OperationName, RecipeResolution,
            RecipeState,
        };
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.operations.push(FeatureOperation {
            feature_id: 40,
            kind: OperationKind::Native,
            name: OperationName::Derived,
            recipe: RecipeResolution::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
        scan.features.operation_states.push(FeatureOperation {
            feature_id: 40,
            kind: OperationKind::Native,
            name: OperationName::Stored {
                bytes: b"A\xff".to_vec(),
                keyword: IdKeyword::Id,
            },
            recipe: RecipeState::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
        scan
    }

    fn operation_state_records() -> Result<Vec<serde_json::Value>, cadmpeg_core::CodecError> {
        let scan = operation_state_scan();
        let records = feature_operation_state_records(&scan)?;
        Ok(records
            .iter()
            .map(|record| json::to_value(record).expect("record JSON"))
            .collect())
    }

    #[test]
    fn native_feature_state_row_preserves_stored_name() {
        let records = operation_state_records().expect("the service-profile state is admitted");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["id"], "creo:mdlstatus:feature_state#40:0");
        assert_eq!(records[0]["stored_name"], "A\u{fffd}");
        assert_eq!(
            crate::test_support::native_bytes(&records[0]["stored_name_bytes"]),
            [65, 255]
        );
        assert_eq!(records[0]["identifier_keyword"], "id");
        assert_eq!(records[0]["family"], "Native Feature");
        assert_eq!(records[0]["current"], true);
    }

    #[test]
    fn repeated_native_states_are_not_current() {
        let mut scan = operation_state_scan();
        scan.features
            .operation_states
            .push(scan.features.operation_states[0].clone());
        let records = feature_operation_state_records(&scan).expect("state records");
        assert!(records.iter().all(|record| !record.current));
    }

    #[test]
    fn overlapping_feature_candidates_do_not_expose_short_headers() {
        let payload = [1, 0xe3, 2, 0, 0, 0xe3, 0xf6, 0x83, 0x8f, 0xe1];
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.rows = crate::feature::rows::rows(&payload, &BTreeSet::from([1, 2]), 0);
        let records = feature_row_records(&scan);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].owner_feature_id, 2);
        assert_eq!(records[0].header, [0, 0]);
        assert_eq!(records[0].body, (&payload[3..]));
    }

    #[test]
    fn surface_parameter_record_with_repeated_surface_row_is_not_silently_dropped() {
        let scan = crate::test_support::empty_container_scan();
        let rows = [
            crate::test_support::surface_row(7, crate::surface::SurfaceKind::Plane, 1, 0),
            crate::test_support::surface_row(7, crate::surface::SurfaceKind::Plane, 1, 10),
        ];
        let parameters = [crate::surface::SurfaceParameterRecord {
            surface_id: 7,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Plane,
            ),
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            offset: 20,
            body_offset: 20,
        }];
        let mut losses = Vec::new();
        let records = super::surface_parameter_records(
            &scan,
            &rows,
            parameters.iter(),
            "visibgeom",
            &mut losses,
        );
        assert_eq!(records.len(), 0);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::SurfaceRowRepeated.kind()
        );
    }

    fn surface_parameter(surface_id: u32, offset: usize) -> crate::surface::SurfaceParameterRecord {
        crate::surface::SurfaceParameterRecord {
            surface_id,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Plane,
            ),
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            offset,
            body_offset: offset,
        }
    }

    #[test]
    fn repeated_surface_parameter_numbers_keep_distinct_record_ids() {
        let scan = crate::test_support::empty_container_scan();
        let rows = [crate::test_support::surface_row(
            7,
            crate::surface::SurfaceKind::Plane,
            1,
            0,
        )];
        let parameters = [surface_parameter(7, 20), surface_parameter(7, 48)];
        let mut losses = Vec::new();
        let records = super::surface_parameter_records(
            &scan,
            &rows,
            parameters.iter(),
            "visibgeom",
            &mut losses,
        );
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(records.len(), 2);
        assert_ne!(records[0].id, records[1].id);
    }

    #[test]
    fn repeated_pcurve_endpoint_numbers_keep_distinct_record_ids() {
        let mut scan = crate::test_support::empty_container_scan();
        let pcurve = |offset| crate::curve::PcurveEndpoints {
            curve_id: 3,
            faces: [None, None],
            face_0_endpoints: [[0.0, 0.0], [1.0, 0.0]],
            face_1_endpoints: [[0.0, 0.0], [1.0, 0.0]],
            offset,
        };
        scan.curves.pcurves = vec![pcurve(10), pcurve(30)];
        let records = super::pcurve_endpoint_records(&scan);
        assert_eq!(records.len(), 2);
        assert_ne!(records[0].0.id, records[1].0.id);
    }

    #[test]
    fn repeated_tabulated_cylinder_replay_numbers_keep_distinct_record_ids() {
        let mut scan = crate::test_support::empty_container_scan();
        let replay = |offset| crate::surface::TabulatedCylinderCurveReplay {
            body: Vec::new(),
            surface_id: 815,
            curve_id: 1,
            curve_type: 0x13,
            flip: 1,
            tangent_condition: 0,
            degree: 3,
            parameter_body: Vec::new(),
            control_point_ids: [1, 2, 3, 4],
            successor_reference: 0,
            control_point_bodies: std::array::from_fn(|_| Vec::new().into()),
            control_points: [None; 4],
            terminal_reference: 0,
            offset,
            surface_row_offset: 0,
        };
        scan.curves.tabulated_cylinder_replays = vec![replay(10), replay(30)];
        let records = super::tabulated_cylinder_curve_replay_records(&scan);
        assert_eq!(records.len(), 2);
        assert_ne!(records[0].id, records[1].id);
    }

    #[test]
    fn feature_placement_instruction_records_disambiguate_repeated_definition_ids() {
        let mut scan = crate::test_support::empty_container_scan();
        let mut body = b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2".to_vec();
        body.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x18, 0xf6, 0xf6, 0x05, 0xf6, 0x00,
            0x00,
        ]);
        let make_def = |offset| {
            let mut def = crate::test_support::blank_definition(7, None);
            def.offset = offset;
            def.body = body.clone();
            def
        };
        scan.features.definitions = vec![make_def(10), make_def(40)];
        let records = super::feature_placement_instruction_records(&scan);
        assert_eq!(records.len(), 2);
        assert!(
            records[0]
                .id
                .starts_with("creo:featdefs:placement_instruction#offset:10:"),
            "{}",
            records[0].id
        );
        assert!(
            records[1]
                .id
                .starts_with("creo:featdefs:placement_instruction#offset:40:"),
            "{}",
            records[1].id
        );
        assert_ne!(records[0].id, records[1].id);
    }

    mod projection_admission;
}
