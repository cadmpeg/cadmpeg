// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic PSB byte-fixture builders for `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images. They construct raw bytes only;
//! decode and owner tests own the assertions.

pub(crate) mod general_tolerance;
pub(crate) mod legacy_assembly;
pub(crate) mod test_design;

use crate::container::ContainerScan;
use crate::curve::CurveTopologyRow;
use crate::feature::definitions::{
    DefinitionIdentity, DimensionValue, FeatureDefinition, FeatureDimension, FeatureDimensionTable,
    FeatureOrderRow, FeatureOrderTable, FeatureRelation, FeatureRelationTable, FeatureSection3d,
    FeatureSectionOrientation, FeatureSegment, FeatureSegmentKind, FeatureSegmentTable,
    FeatureTrimEntity, FeatureTrimEntityTable, FeatureVariableRow, ReferencePlanes, ScalarLane,
    TrimEntityKind, VariableType,
};
use crate::feature::dimensions::RoundDimensionRadius;
use crate::feature::entity::{
    dummy_table_entry, entry_payload, FeatureEntityTable, FeatureEntityTableEntry,
};
use crate::feature::rows::{AffectedIdKind, FeatureAffectedIds};
use crate::feature::rows::{FeatureRow, FeatureRowBody};
use crate::feature::schema::SchemaClass;
use crate::feature::segment_rows::SegmentRow;
use crate::legacy::{
    IntegerPayload, IntegerRecord, LegacyCode, Persistence, Real, RealPayload, RealRecord,
    ValueRecord,
};
use crate::legacy_feature::LegacyRoundFeature;
use crate::surface::PositionalCylinderFrame;
use crate::surface::{
    BoundaryType, InlineSurfaceCarrier, InlineType26MinorRadius, OutlinePlane, PlaneEnvelope,
    PlaneEnvelopeRecord, SurfaceBodyBoundary, SurfaceKind, SurfaceParameterCarrier,
    SurfaceParameterRecord, SurfaceRow,
};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::analytic::SphereSurface;
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::Exactness;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

/// The unranged solved circle `creo:visibgeom:curve#id` about the axis +z.
pub(crate) fn circle_curve(id: u32, center: [f64; 3], radius: f64, reference: [f64; 3]) -> Curve {
    Curve {
        id: CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar"),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(center[0], center[1], center[2]),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(reference[0], reference[1], reference[2]),
                radius,
            )
            .expect("valid CircleCurve fixture"),
        )),
    }
}

/// Assemble a minimal PSB file: the `#UGC:2` header, a TOC, then the given
/// `(header_name, payload)` sections joined by the `#\n` terminator rule.
pub(crate) fn build_prt(version: &str, sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let sections = sections
        .iter()
        .map(|(name, payload)| {
            let payload =
                if *name == "DEPDB_DATA" && !payload.starts_with(b"\xe0\x00p_dep_db\0\xe3") {
                    let mut prefixed = b"\xe0\x00p_dep_db\0\xe3".to_vec();
                    prefixed.extend_from_slice(payload);
                    prefixed
                } else {
                    payload.clone()
                };
            (*name, payload)
        })
        .collect::<Vec<_>>();
    build_prt_raw(version, &sections)
}

pub(crate) fn build_prt_raw(version: &str, sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("#UGC:2 P {version}\n").as_bytes());
    out.extend_from_slice(b"#-END_OF_UGC_HEADER\n");
    out.extend_from_slice(b"#UGC_TOC\n");
    out.extend_from_slice(b"toc entry line\n");
    out.extend_from_slice(b"#END_OF_TOC_HEADER\n");
    for (name, payload) in sections {
        // The previous payload's terminator `#` plus `\n` precede each header;
        // for the first section the TOC's trailing newline serves as the `\n`.
        out.push(b'#');
        out.push(b'\n');
        out.push(b'#');
        out.extend_from_slice(name.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(payload);
    }
    out
}

/// One slot of a synthetic `dim_array`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum DimSlot<'a> {
    /// The null slot `e1`.
    Null,
    /// The labeled first element, from its `e3` opener through `bck_value`.
    Prototype(&'a [u8]),
    /// A later element, from its `e3` opener through its last field before
    /// `symbol`.
    Later(&'a [u8]),
}

/// A `dim_array` field with one slot for each of `slots`: `e0 00 dim_array\0`,
/// `token`, `f8 <count> f7 02 fb`, then each slot. Each element ends with the
/// `symbol` field that states its slot index. Returns the bytes and the offset
/// of each slot.
pub(crate) fn dim_array(token: &[u8], slots: &[DimSlot<'_>]) -> (Vec<u8>, Vec<usize>) {
    assert!(slots.len() < 0x80, "one-byte compact slot count");
    let mut bytes = b"\xe0\x00dim_array\0".to_vec();
    bytes.extend_from_slice(token);
    bytes.push(0xf8);
    bytes.push(u8::try_from(slots.len()).unwrap());
    bytes.extend_from_slice(b"\xf7\x02\xfb");
    let mut starts = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        starts.push(bytes.len());
        let index = u8::try_from(index).unwrap();
        match slot {
            DimSlot::Null => bytes.push(0xe1),
            DimSlot::Prototype(fields) => {
                bytes.extend_from_slice(fields);
                bytes.extend_from_slice(
                    b"\xe0\x00symbol\0\xe2\xe0\x01type\0\x01\xe0\x01text(i_val)\0",
                );
                bytes.push(index);
                bytes.push(0xf2);
            }
            DimSlot::Later(fields) => {
                bytes.extend_from_slice(fields);
                bytes.extend_from_slice(&[0xe2, 0x01, index]);
            }
        }
    }
    (bytes, starts)
}

/// A `VisibGeom` payload with byte-backed `srf_array`/`crv_array` count headers.
pub(crate) fn visibgeom_payload(srf: u8, crv: u8) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"srf_array\0");
    p.extend_from_slice(&[0xf8, srf]); // f8 <count>
    p.extend_from_slice(&[0xe0, 0x22, b'p', 0]); // some noise resembling a row
    p.extend_from_slice(b"crv_array\0");
    p.extend_from_slice(&[0xf3, 0xf8, crv]); // [f3] f8 <count>
    p
}

/// A decoder transfer pass with its source-carrier sidecar `C`.
type Transfer<C, T> = fn(
    &DecodeContext<'_>,
    &ContainerScan<'_>,
    &mut CadIr,
    &mut AnnotationBuilder,
    &mut C,
) -> Result<T, CodecError>;

/// A table entry that carries the stored prefix.
pub(crate) fn prefixed_table_entry(
    entity_id: u32,
    class_id: u32,
    source_entity_id: Option<u32>,
) -> FeatureEntityTableEntry {
    FeatureEntityTableEntry {
        prefixed: true,
        ..table_entry(entity_id, class_id, source_entity_id)
    }
}

/// An entity table at offset 0 whose entity identities are not restricted.
pub(crate) fn feature_entity_table(
    feature_id: u32,
    table_class_id: u32,
    entries: Vec<FeatureEntityTableEntry>,
) -> FeatureEntityTable {
    FeatureEntityTable::new(
        feature_id,
        table_class_id,
        entries,
        &std::collections::BTreeSet::new(),
        0,
    )
}

/// A section placement that names no plane, orientation or dimension.
pub(crate) fn blank_section() -> FeatureSection3d {
    FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Named(Vec::new()),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 0,
    }
}

/// The persistence of `data` read as one whole segment.
#[track_caller]
pub(crate) fn legacy_persistence(data: &[u8]) -> Persistence {
    crate::legacy::scan(data, std::iter::once(0..data.len()))
        .expect("the fixture states every scope inside its own bytes")
}

/// A complete segment table of ordinary rows.
pub(crate) fn segment_table(segments: Vec<FeatureSegment>) -> FeatureSegmentTable {
    FeatureSegmentTable {
        declared_count: u32::try_from(segments.len()).expect("segment count"),
        has_elided_prototype: false,
        entity_ref: None,
        rows: segments.into_iter().map(SegmentRow::Ordinary).collect(),
        offset: 0,
    }
}

/// A complete order table.
pub(crate) fn order_table(rows: Vec<FeatureOrderRow>) -> FeatureOrderTable {
    FeatureOrderTable {
        declared_count: u32::try_from(rows.len()).expect("order row count"),
        has_prototype: false,
        entity_ref: None,
        rows,
        offset: 0,
    }
}

/// A positional cylinder frame from the values a test states.
#[track_caller]
pub(crate) fn positional_cylinder_frame(
    origin: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
    length: Option<f64>,
) -> PositionalCylinderFrame {
    PositionalCylinderFrame::new(origin, axis, ref_direction, radius, length)
        .expect("valid positional cylinder frame")
}

/// A legacy value row under the object at `parent`, outside any attribute scope.
pub(crate) fn value_record<K: LegacyCode>(
    parent: usize,
    name: &str,
    payload: K::Payload,
    offset: usize,
) -> ValueRecord<K> {
    ValueRecord {
        name: name.to_string(),
        attribute_id: 0,
        scope_offset: 0,
        parent: Some(parent),
        depth: 0,
        payload,
        offset,
    }
}

pub(crate) fn integer_record(parent: &str, name: &str, value: i32, offset: usize) -> IntegerRecord {
    let payload = IntegerPayload::Scalar { value };
    value_record(fixture_offset(parent), name, payload, offset)
}

pub(crate) fn real_record(parent: &str, name: &str, value: f64, offset: usize) -> RealRecord {
    let value = Real::from_bits(value.to_bits());
    let payload = RealPayload::Scalar { value };
    value_record(fixture_offset(parent), name, payload, offset)
}

/// The geometry identities a feature row names as affected.
pub(crate) fn geometry_affected_ids(feature_id: u32, ids: Vec<u32>) -> FeatureAffectedIds {
    FeatureAffectedIds {
        feature_id,
        kind: AffectedIdKind::Geometry,
        ids,
        offset: 0,
    }
}

/// Decodes a synthesized part with the default options.
#[track_caller]
pub(crate) fn decode_prt(data: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    cadmpeg_ir::codec::Codec::decode(
        &crate::CreoCodec,
        &mut std::io::Cursor::new(data),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .expect("decode")
}

/// Decodes a part whose only section is `name`.
#[track_caller]
pub(crate) fn decode_section(name: &str, payload: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    decode_prt(&build_prt("c", &[(name, payload)]))
}

/// Runs one transfer pass under a service context with fresh sidecars.
pub(crate) fn run_transfer<C: Default, T>(
    transfer: Transfer<C, T>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
) -> Result<T, CodecError> {
    crate::decode::with_service_context(|ctx| {
        transfer(
            ctx,
            scan,
            ir,
            &mut AnnotationBuilder::new(),
            &mut C::default(),
        )
    })
}

/// A forward surface row that ends the chain, with the plain boundary code.
pub(crate) fn surface_row(
    id: u32,
    kind: SurfaceKind,
    feature_id: u32,
    offset: usize,
) -> SurfaceRow {
    SurfaceRow {
        id,
        kind,
        feature_id,
        reversed: false,
        boundary_type: BoundaryType::Code00,
        next_surface: 0,
        offset,
    }
}

/// A feature row with a zeroed body at stream offset 0.
pub(crate) fn feature_row(feature_id: u32, root_schema_class: Option<SchemaClass>) -> FeatureRow {
    FeatureRow {
        feature_id,
        root_schema_class,
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("row body"),
        body_offset: 0,
        offset: 0,
    }
}

/// A scan with one feature of `class` and its surface 7 of `kind`.
pub(crate) fn one_surface_feature_scan(
    feature_id: u32,
    class: SchemaClass,
    kind: SurfaceKind,
) -> ContainerScan<'static> {
    let mut scan = empty_container_scan();
    scan.features
        .rows
        .push(feature_row(feature_id, Some(class)));
    scan.surfaces.rows.push(surface_row(7, kind, feature_id, 7));
    scan
}

/// Round feature 913 with a constant legacy radius of 2 and its surface 7.
pub(crate) fn legacy_round_scan(kind: SurfaceKind) -> ContainerScan<'static> {
    let mut scan = one_surface_feature_scan(913, SchemaClass::Round, kind);
    scan.features.legacy_rounds.push(LegacyRoundFeature {
        feature_id: 913,
        radius: RoundDimensionRadius::Constant(PositiveReal::new(2.0).expect("positive radius")),
        edge_ids: None,
        offset: 0,
    });
    scan
}

/// A curve topology row of type 0 that continues onto itself on both sides.
pub(crate) fn curve_topology_row(id: u32, feature_id: u32, faces: [u32; 2]) -> CurveTopologyRow {
    CurveTopologyRow {
        id,
        type_byte: 0,
        feature_id,
        directions: [1, 1],
        faces: faces.map(NonZeroU32::new),
        next_edges: [id, id],
        offset: 0,
    }
}

/// An outline plane at `height` with its normal on Z and its U axis on X.
pub(crate) fn z_outline_plane(surface_id: u32, height: f64, offset: usize) -> OutlinePlane {
    OutlinePlane {
        surface_id,
        origin: [0.0, 0.0, height],
        normal: UnitVector3::Z_AXIS,
        u_axis: UnitVector3::X_AXIS,
        offset,
    }
}

/// A parsed feature definition that holds no tables.
pub(crate) fn blank_definition(schema_id: u32, owner_feature_id: Option<u32>) -> FeatureDefinition {
    FeatureDefinition {
        identity: DefinitionIdentity::Parsed {
            schema_id: NonZeroU32::new(schema_id),
            owner_feature_id,
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 0,
    }
}

/// Feature 7 of `class` whose row body names `family` before `form`, with one
/// decoded dimension for each `(owner, type, value)`.
pub(crate) fn dimensioned_feature_scan(
    family: u8,
    class: SchemaClass,
    form: &[u8],
    dimensions: &[(u8, u8, &[u8])],
) -> ContainerScan<'static> {
    let mut scan = empty_container_scan();
    let mut body = vec![0xeb, 0x04, 0xe3, 0xf6, 0x83, family, 0xe1];
    body.extend_from_slice(form);
    scan.features.rows.push(FeatureRow {
        feature_id: 7,
        root_schema_class: Some(class),
        stream_offset: 0,
        body: FeatureRowBody::try_from(body).expect("row header"),
        body_offset: 0,
        offset: 0,
    });
    for &(owner, kind, value) in dimensions {
        let mut row = b"\xe3\xe0\x00dtl_named_item\0\xe2\xe0\x00dtl_item\0\xe2\xe0\x0aname\0\xf1\xe1\xe0\x01type\0\xf1\x08\xe0\x01dim_type\0".to_vec();
        row.push(kind);
        row.extend_from_slice(b"\xe0\x01feat_id\0");
        row.push(owner);
        row.extend_from_slice(
            b"\xe0\x01attr_arr\0\xf8\x00\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0",
        );
        row.extend_from_slice(value);
        row.extend_from_slice(b"\xe0\x02bck_value\0");
        row.extend_from_slice(value);
        let (bytes, _) = dim_array(b"", &[DimSlot::Prototype(&row)]);
        let decoded = crate::feature::dimensions::dimensions(&bytes);
        assert_eq!(decoded.len(), 1);
        scan.features.dimensions.extend(decoded);
    }
    scan
}

/// An ordinary segment with no orientation, center or radius references.
pub(crate) fn feature_segment(
    kind: FeatureSegmentKind,
    external_id: u32,
    offset: usize,
) -> FeatureSegment {
    FeatureSegment {
        kind,
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset,
    }
}

/// Definition 40 whose section holds one line on the v axis, order entry 7.
pub(crate) fn axis_line_section_definition() -> FeatureDefinition {
    FeatureDefinition {
        variables: Some(crate::feature::definitions::test_support::with_points(
            crate::feature::definitions::FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 0,
            },
            vec![
                crate::feature::definitions::FeatureSectionPoint {
                    point_id: 1,
                    u: Some(0.0),
                    v: Some(-1.0),
                },
                crate::feature::definitions::FeatureSectionPoint {
                    point_id: 2,
                    u: Some(0.0),
                    v: Some(1.0),
                },
            ],
        )),
        segments: Some(segment_table(vec![feature_segment(
            FeatureSegmentKind::Line([1, 2]),
            99,
            0,
        )])),
        order_table: Some(crate::test_support::order_table(vec![
            crate::feature::definitions::FeatureOrderRow {
                external_id: 7,
                internal_id: 1,
                bitmask: 0,
                offset: 0,
            },
        ])),
        section_3d: Some(crate::feature::definitions::FeatureSection3d {
            sketch_plane_entity_id: None,
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(Vec::new()),
            reference_plane_datum_geometry_id: None,
            orientation: crate::feature::definitions::FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 0,
        }),
        ..blank_definition(40, Some(40))
    }
}

/// The volume that the face senses of the one body of `ir` enclose, where its
/// loops agree with them.
pub(crate) fn face_sense_volume(ir: &cadmpeg_ir::document::CadIr) -> f64 {
    let report = cadmpeg_measure::test_support::round_trip::measured("solid", ir)
        .expect("measure the solid");
    let [body] = report.bodies().as_slice() else {
        panic!("one body row");
    };
    let volume = body.volume().as_ref().expect("a solid has a volume");
    let measured = volume.measured();
    let measured = measured.unwrap_or_else(|| panic!("no agreed volume: {volume:?}"));
    measured.value().value.get()
}

/// The placement, revolve operation and extent of feature 40.
pub(crate) fn push_revolve_of_section_40(scan: &mut ContainerScan<'_>) {
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            40,
            Some(40),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section frame"),
    );
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 40,
            kind: crate::feature::operations::OperationKind::Revolve,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::Resolved(
                crate::feature::operations::FeatureRecipe::ProtrudeRevolve,
            ),
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
    scan.features
        .revolution_extents
        .push(crate::feature::rows::FeatureRevolutionExtent {
            feature_id: 40,
            offset: 0,
        });
}

/// `definition` with a second row, at offset 2, for `segment`.
pub(crate) fn with_duplicate_segment(
    mut definition: FeatureDefinition,
    segment: FeatureSegment,
) -> FeatureDefinition {
    definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(SegmentRow::Ordinary(FeatureSegment {
            offset: 2,
            ..segment
        }));
    definition
}

/// Definition `schema_id` whose segment table holds `segment` and whose one trim
/// line names it between `vertices`.
pub(crate) fn trimmed_line_definition(
    schema_id: u32,
    segment: &FeatureSegment,
    vertices: [u32; 2],
) -> FeatureDefinition {
    FeatureDefinition {
        segments: Some(FeatureSegmentTable {
            declared_count: 2,
            has_elided_prototype: false,
            entity_ref: None,
            rows: std::iter::once(SegmentRow::Ordinary(segment.clone())).collect(),
            offset: 0,
        }),
        trim_entities: Some(FeatureTrimEntityTable {
            declared_count: None,
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: vec![FeatureTrimEntity {
                external_id: segment.external_id,
                mode: None,
                vertices,
                kind: TrimEntityKind::Line,
                offset: 1,
            }],
            solved_external_ids: vec![segment.external_id],
            offset: 1,
        }),
        ..blank_definition(schema_id, None)
    }
}

pub(crate) fn variable_row(variable_type: u32, key: u32, value: Option<f64>) -> FeatureVariableRow {
    let lane = value.map_or(ScalarLane::Undefined, ScalarLane::Value);
    FeatureVariableRow {
        variable_type: VariableType::from(variable_type),
        key,
        value: lane,
        value_body: Vec::new(),
        guess: lane,
        guess_body: Vec::new(),
        known: Some(0),
        homogeneity: Some(1),
        uvar_id: None,
        offset: 0,
    }
}

/// An unprefixed entity-table entry of `class_id` at offset 0.
pub(crate) fn table_entry(
    entity_id: u32,
    class_id: u32,
    source_entity_id: Option<u32>,
) -> FeatureEntityTableEntry {
    FeatureEntityTableEntry {
        entity_id,
        payload: entry_payload(class_id, source_entity_id, None, None),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    }
}

/// Hole 7 with cap planes 11 and 12 at Z 0 and 2, their outlines and
/// envelopes, and cylinder rows 13 and 14. It holds no feature row.
pub(crate) fn two_cap_hole_scan() -> ContainerScan<'static> {
    let mut scan = empty_container_scan();
    scan.features.entity_tables.push(
        FeatureEntityTable::new(
            7,
            29,
            [11, 12, 13, 14]
                .into_iter()
                .map(dummy_table_entry)
                .collect(),
            &BTreeSet::new(),
            0,
        )
        .with_surface_ids([11, 12, 13, 14]),
    );
    for (id, z) in [(11, 0.0), (12, 2.0)] {
        let offset = usize::try_from(id).expect("fixture index fits usize");
        scan.surfaces
            .rows
            .push(surface_row(id, SurfaceKind::Plane, 7, offset));
        scan.planes.outlines.push(z_outline_plane(id, z, offset));
        scan.planes.envelopes.push(PlaneEnvelopeRecord {
            surface_id: id,
            body: Vec::new(),
            envelope: PlaneEnvelope::Standard {
                bounds_2d: [[None; 2]; 2],
                corners_3d: [
                    [Some(-1.0), Some(-1.0), Some(z)],
                    [Some(1.0), Some(1.0), Some(z)],
                ],
            },
            corner_coordinate_equal: [Some(false), Some(false), Some(true)],
            scalar_tokens: Vec::new(),
            row_offset: 0,
            offset: 0,
        });
    }
    for id in [13, 14] {
        let offset = usize::try_from(id).expect("fixture index fits usize");
        scan.surfaces
            .rows
            .push(surface_row(id, SurfaceKind::Cylinder, 7, offset));
    }
    scan
}

/// A resolved dimension with a zero auxiliary scalar and no stored bytes.
pub(crate) fn resolved_dimension(
    dimension_type: u32,
    value: f64,
    external_id: u32,
) -> FeatureDimension {
    FeatureDimension {
        dimension_type,
        value: DimensionValue::Resolved(value),
        value_body: Vec::new(),
        direction_byte: 0,
        auxiliary_value: Some(0.0),
        auxiliary_body: Vec::new(),
        external_id,
        references: None,
        offset: 0,
    }
}

/// A dimension table with prototype class 88 whose rows are
/// `(dimension type, value, external identifier)`.
pub(crate) fn dimension_table(rows: &[(u32, f64, u32)]) -> FeatureDimensionTable {
    FeatureDimensionTable {
        declared_count: u32::try_from(rows.len()).expect("fixture row count fits u32"),
        entity_ref: Some(88),
        rows: rows
            .iter()
            .map(|&(dimension_type, value, external_id)| {
                resolved_dimension(dimension_type, value, external_id)
            })
            .collect(),
        offset: 0,
    }
}

/// One diameter dimension with external identifier 1 whose value is the
/// smallest positive subnormal.
pub(crate) fn subnormal_diameter_dimensions() -> FeatureDimensionTable {
    FeatureDimensionTable {
        declared_count: 1,
        entity_ref: None,
        rows: vec![FeatureDimension {
            auxiliary_value: None,
            ..resolved_dimension(4, f64::from_bits(1), 1)
        }],
        offset: 0,
    }
}

/// A relation table of one positive relation on dimension 0.
pub(crate) fn diameter_relation_table(
    relation_type: u32,
    operand_vectors: [[Option<u32>; 4]; 3],
) -> FeatureRelationTable {
    FeatureRelationTable {
        rows_end: None,
        declared_count: 3,
        entity_ref: None,
        rows: vec![FeatureRelation {
            relation_id: 1,
            used: 0,
            operands: Vec::new(),
            operand_vectors: Some(operand_vectors),
            sign: 1,
            dimension_id: 0,
            relation_type,
            body: Vec::new(),
            offset: 0,
        }],
        skamps: None,
        triples: None,
        offset: 0,
    }
}

/// A surface parameter record that holds only a resolved carrier.
pub(crate) fn resolved_surface_parameters(
    surface_id: u32,
    offset: usize,
    carrier: InlineSurfaceCarrier,
) -> SurfaceParameterRecord {
    SurfaceParameterRecord {
        surface_id,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: SurfaceParameterCarrier::Resolved(carrier),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset,
        type26_minor_radius: InlineType26MinorRadius::Absent,
        body_offset: offset,
    }
}

/// A parameter record of `kind` with no body, whose carrier is not resolved.
pub(crate) fn unresolved_surface_parameters(
    surface_id: u32,
    kind: SurfaceKind,
) -> SurfaceParameterRecord {
    SurfaceParameterRecord {
        surface_id,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: SurfaceParameterCarrier::Unresolved(kind),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: InlineType26MinorRadius::Absent,
        body_offset: 0,
    }
}

/// A one-row `ActDatums` surface array for a datum plane of feature `feature_id`,
/// at the corners (2, 0, 3) and (-2, 0, -3).
pub(crate) fn datum_plane_array(feature_id: u8) -> Vec<u8> {
    let mut datum = b"srf_array\0\xf8\x01".to_vec();
    datum.extend([4, 0x22, feature_id, 1, 1, 0]);
    datum.extend([0x0f; 4]);
    for value in [2.0_f64, 0.0, 3.0, -2.0, 0.0, -3.0] {
        if value == 0.0 {
            datum.push(0x0f);
        } else {
            let mut bytes = value.to_be_bytes();
            bytes[0] = if value.is_sign_negative() { 0x2d } else { 0x46 };
            datum.extend(bytes);
        }
    }
    datum
}

/// The `VisibGeom` surface `id` of a neutral model.
pub(crate) fn model_surface(id: u32, geometry: SolvedSurfaceGeometry) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    }
}

/// The plane through the origin with its normal on +Z and its U axis on +X.
pub(crate) fn xy_plane_surface(id: u32) -> Surface {
    model_surface(
        id,
        plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    )
}

/// The plane through `origin` with the unit vectors `normal` and `u_axis`.
pub(crate) fn plane_geometry(
    origin: [f64; 3],
    normal: [f64; 3],
    u_axis: [f64; 3],
) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin.into(), normal.into(), u_axis.into())
            .expect("valid PlaneSurface fixture"),
    )
}

pub(crate) fn cylinder_geometry(
    origin: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin.into(), axis.into(), ref_direction.into(), radius)
            .expect("valid CylinderSurface fixture"),
    )
}

pub(crate) fn sphere_geometry(
    center: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(center.into(), axis.into(), ref_direction.into(), radius)
            .expect("valid SphereSurface fixture"),
    )
}

pub(crate) fn torus_geometry(
    center: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    major_radius: f64,
    minor_radius: f64,
) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            center.into(),
            axis.into(),
            ref_direction.into(),
            major_radius,
            minor_radius,
        )
        .expect("valid TorusSurface fixture"),
    )
}

pub(crate) fn circle_geometry(
    center: [f64; 3],
    axis: [f64; 3],
    ref_direction: [f64; 3],
    radius: f64,
) -> SolvedCurveGeometry {
    SolvedCurveGeometry::Circle(
        CircleCurve::try_new(center.into(), axis.into(), ref_direction.into(), radius)
            .expect("valid CircleCurve fixture"),
    )
}

/// Scans a part whose only section is `VisibGeom`.
pub(crate) fn scan_visibgeom(payload: Vec<u8>) -> crate::container::ContainerScan<'static> {
    crate::container::scan_bytes_ok(build_prt("c", &[("VisibGeom", payload)]))
}

/// Build one `AllFeatur` row with the settled fixed root-schema prefix.
pub(crate) fn allfeatur_row(
    feature_id: u8,
    header: [u8; 2],
    schema_class: u32,
    body: &[u8],
) -> Vec<u8> {
    let mut row = vec![
        feature_id, header[0], header[1], 0x00, 0x10, 0x01, 0x80, 0x80, 0x00, 0xe4, 0xe3, 0xf6,
    ];
    if schema_class < 0x80 {
        row.push(u8::try_from(schema_class).expect("fixture value fits u8"));
    } else {
        assert!(schema_class <= 0x3fff);
        row.extend_from_slice(&[
            0x80 | (u8::try_from(schema_class >> 8).expect("fixture value fits u8")),
            u8::try_from(schema_class & 0xff).expect("fixture value fits u8"),
        ]);
    }
    row.push(0xe1);
    row.extend_from_slice(body);
    row
}

pub(crate) fn push_generated_scalar(bytes: &mut Vec<u8>, value: f64) {
    match value {
        0.0 => bytes.push(0x0f),
        1.0 => bytes.push(0xe4),
        -1.0 => bytes.extend_from_slice(&[0x43, 0xf0, 0x00]),
        2.0 => bytes.extend_from_slice(&[0x2f, 0x00, 0x00]),
        4.0 => bytes.extend_from_slice(&[0x2f, 0x10, 0x00]),
        -2.0 => bytes.extend_from_slice(&[0x48, 0x00, 0x00]),
        0.5 => {
            bytes.push(0x71);
            bytes.extend_from_slice(&value.to_be_bytes()[1..]);
        }
        _ => panic!("generated fixture scalar is not encoded"),
    }
}

pub(crate) fn push_generated_plane_row(
    payload: &mut Vec<u8>,
    surface_id: u8,
    reversed: bool,
    u_axis: [f64; 3],
    v_axis: [f64; 3],
    origin: [f64; 3],
) {
    payload.extend_from_slice(&[
        surface_id,
        0x22,
        4,
        if reversed { 0xf6 } else { 0x01 },
        0,
        0,
    ]);
    let normal = [
        u_axis[1] * v_axis[2] - u_axis[2] * v_axis[1],
        u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2],
        u_axis[0] * v_axis[1] - u_axis[1] * v_axis[0],
    ];
    let held_axis = (0..3).find(|axis| {
        normal[*axis].abs() > 1.0e-9
            && (0..3).all(|other| other == *axis || normal[other].abs() <= 1.0e-9)
    });
    let corners = held_axis.map_or([[0.0; 3]; 2], |axis| {
        let mut corners = [[-1.0, -1.0, -1.0], [1.0, 2.0, 2.0]];
        corners[0][axis] = origin[axis];
        corners[1][axis] = origin[axis];
        corners
    });
    for value in [0.0; 4].into_iter().chain(corners.into_iter().flatten()) {
        push_generated_scalar(payload, value);
    }
    payload.push(0xe3);
    for value in u_axis
        .into_iter()
        .chain(v_axis)
        .chain([0.0; 3])
        .chain(origin)
    {
        push_generated_scalar(payload, value);
    }
    payload.push(0xe3);
}

pub(crate) fn push_generated_topology_row(
    payload: &mut Vec<u8>,
    curve_id: u8,
    faces: [u8; 2],
    next_edges: [u8; 2],
) {
    payload.extend_from_slice(&[curve_id, 0x08, 0x04, 0x01, 0xf6]);
    payload.extend_from_slice(&faces);
    payload.extend_from_slice(&next_edges);
    payload.extend_from_slice(&[0, 0, 0xe3, 0xe1, 0xf5, 0x05, 0xf6, 0xe3]);
}

/// The `VisibGeom` payload of four planes that six shared edges close into a solid.
pub(crate) fn closed_plane_visibgeom() -> Vec<u8> {
    let mut payload = b"srf_array\0\xf8\x04".to_vec();
    for (surface, reversed, u, v, origin) in [
        (1, true, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        (2, false, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        (3, false, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
        (
            4,
            false,
            [-2.0, -1.0, 2.0],
            [2.0, -2.0, 1.0],
            [1.0, 0.0, 0.0],
        ),
    ] {
        push_generated_plane_row(&mut payload, surface, reversed, u, v, origin);
    }
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\x06topol_ref_data\0");
    for (curve, faces, next) in [
        (10, [1, 2], [12, 13]),
        (11, [1, 3], [10, 15]),
        (12, [1, 4], [11, 14]),
        (13, [2, 3], [14, 11]),
        (14, [2, 4], [10, 15]),
        (15, [3, 4], [13, 12]),
    ] {
        push_generated_topology_row(&mut payload, curve, faces, next);
    }
    payload
}

pub(crate) fn push_named_analytic_prototype(
    payload: &mut Vec<u8>,
    family: &str,
    fields: &[(&str, f64)],
) {
    payload.extend_from_slice(format!("srf_prim_ptr({family})\0").as_bytes());
    payload.extend_from_slice(b"\xe0\x02local_sys\0\xf9\x04\x03");
    for value in [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        push_generated_scalar(payload, value);
    }
    payload.push(0x18);
    for (name, value) in fields {
        payload.extend_from_slice(b"\xe0\x01");
        payload.extend_from_slice(name.as_bytes());
        payload.push(0);
        if *name == "half_angle" {
            payload.extend_from_slice(&[0x74, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x23]);
        } else if matches!(*name, "radius" | "radius1" | "radius2") && *value == 0.0 {
            // A named radius field stores zero as bare `18` (§3.2); the
            // generic generated scalar's `0f` is the frame-slot unit literal
            // in this lane, not zero.
            payload.push(0x18);
        } else {
            push_generated_scalar(payload, *value);
        }
    }
}

pub(crate) fn jpeg_payload() -> Vec<u8> {
    vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10]
}

/// `values` packed least significant bit first in 9-bit codes.
pub(crate) fn nine_bit_codes(values: &[u16]) -> Vec<u8> {
    let mut packed = vec![0; values.len().saturating_mul(9).div_ceil(8)];
    for (index, value) in values.iter().copied().enumerate() {
        for bit in 0..9 {
            let offset = index * 9 + bit;
            packed[offset / 8] |=
                u8::try_from((value >> bit) & 1).expect("fixture value fits u8") << (offset % 8);
        }
    }
    packed
}

fn loop_array_prototype() -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, value) in [
        (b"lo_id".as_slice(), 1),
        (b"lo_type".as_slice(), 2),
        (b"lo_subtype".as_slice(), 3),
        (b"feat_id".as_slice(), 4),
        (b"attributes".as_slice(), 5),
        (b"direction".as_slice(), 6),
        (b"next_lo_ptr".as_slice(), 7),
        (b"object_data".as_slice(), 8),
    ] {
        bytes.extend_from_slice(&[0xe0, 0x01]);
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(&[0, value]);
    }
    bytes.extend_from_slice(&[0xf1, 0xf7, 0x2a, 0xe3]);
    bytes
}

/// A `lo_array` of `count` rows behind its prototype, closed by the next array.
pub(crate) fn loop_array_frame(count: u8, rows: &[u8]) -> Vec<u8> {
    let mut bytes = b"lo_array\0\xf3\xf8".to_vec();
    bytes.extend_from_slice(&[count, 0xf7, 0x2a, 0xfb, 0xe3]);
    bytes.extend(loop_array_prototype());
    bytes.extend_from_slice(rows);
    bytes.extend_from_slice(b"srf_array\0");
    bytes
}

pub(crate) fn unix_compress_literals(payload: &[u8]) -> Vec<u8> {
    let mut stream = vec![0x1f, 0x9d, 0x10];
    let values = payload.iter().copied().map(u16::from).collect::<Vec<_>>();
    stream.extend(nine_bit_codes(&values));
    stream
}

pub(crate) fn build_toc_section_prt(name: &str, payload: &[u8], expanded_length: usize) -> Vec<u8> {
    let mut data = b"#UGC:2 P test\n#-END_OF_UGC_HEADER\n".to_vec();
    let header_base = data.len();
    data.extend_from_slice(format!("{:<80}\n", "#UGC_TOC 2 1 81 17").as_bytes());
    let section_offset = 2 * 81;
    let section_header = format!("#{name}\n");
    let section_length = section_header.len() + payload.len();
    data.extend_from_slice(
        format!(
            "{:<80}\n",
            format!("{name} {section_offset:x} {section_length:x} {expanded_length:x}")
        )
        .as_bytes(),
    );
    assert_eq!(data.len(), header_base + section_offset);
    data.extend_from_slice(section_header.as_bytes());
    data.extend_from_slice(payload);
    data
}

pub(crate) fn assert_annotation(
    annotations: &cadmpeg_ir::Annotations,
    id: &str,
    stream: &str,
    offset: u64,
    tag: &str,
    exactness: Exactness,
) {
    let provenance = &annotations.provenance[id];
    assert_eq!(provenance.stream(), stream);
    assert_eq!(provenance.offset, Some(offset));
    assert_eq!(provenance.tag.as_deref(), Some(tag));
    if exactness == Exactness::ByteExact {
        assert!(annotations
            .exactness()
            .get(id)
            .is_none_or(|note| note.entity() == Exactness::ByteExact));
    } else {
        assert_eq!(annotations.exactness()[id].entity(), exactness);
        assert!(annotations.exactness()[id].fields().is_empty());
    }
}

/// The visible surface `id` of a decoded model.
#[track_caller]
pub(crate) fn visible_surface(surfaces: &[Surface], id: u32) -> &Surface {
    surfaces
        .iter()
        .find(|surface| surface.id.as_str() == format!("creo:visibgeom:surface#{id}"))
        .unwrap_or_else(|| panic!("no visible surface {id}"))
}

#[track_caller]
pub(crate) fn assert_unknown_visible_surface(surfaces: &[cadmpeg_ir::geometry::Surface], id: u32) {
    assert!(matches!(
        visible_surface(surfaces, id).geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(_)
        })
    ));
}

/// A complete legacy layout for tests of layout-dependent projection.
pub(crate) fn legacy_layout() -> crate::container::Layout {
    crate::container::scan_bytes_ok(
        b"#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 12\n#END_OF_P_OBJECT\n#Pro/ENGINEER\n"
            .as_slice(),
    )
    .framing
    .layout
}

/// Stable synthetic byte offset for a legacy object identifier.
pub(crate) fn fixture_offset(id: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hash);
    let word = hash.finish();
    #[cfg(target_pointer_width = "32")]
    let word = word & u64::from(u32::MAX);
    usize::try_from(word).expect("fixture offset word fits pointer width")
}

/// Legacy object record placed at [`fixture_offset`] of `id`.
pub(crate) fn object(
    id: &str,
    name: &str,
    parent: Option<&str>,
    mut payload: crate::legacy::ObjectPayload,
) -> crate::legacy::ObjectRecord {
    if let crate::legacy::ObjectPayload::Array { elements, .. } = &mut payload {
        for element in elements {
            *element = crate::legacy::object_node_id(fixture_offset(element));
        }
    }
    crate::legacy::ObjectRecord {
        name: name.to_string(),
        attribute_id: 0,
        scope_offset: 0,
        parent: parent.map(fixture_offset),
        depth: 0,
        payload,
        offset: fixture_offset(id),
    }
}

/// Append an `FC05` world-token scalar to a generated payload.
pub(crate) fn world(payload: &mut Vec<u8>, value: f64) {
    let raw = value.to_be_bytes();
    payload.push(match raw[0] {
        0x40 => 0x46,
        0xc0 => 0x2d,
        _ => panic!("generated FC05 value must use a world-token exponent"),
    });
    payload.extend_from_slice(&raw[1..]);
}

/// Build a closed graph for the ring used by a synthetic geometry fixture.
pub(crate) fn closed_loop(
    face_id: Option<std::num::NonZeroU32>,
    half_edges: Vec<crate::topology::HalfEdgeId>,
) -> crate::topology::Loop {
    let graph = half_edges
        .iter()
        .zip(half_edges.iter().cycle().skip(1))
        .map(|(id, next)| crate::topology::HalfEdge {
            id: *id,
            face_id,
            next: Some(*next),
        })
        .collect::<Vec<_>>();
    { crate::topology::Loop::new(face_id, half_edges, &graph) }.expect("ring admission")
}

/// An admitted empty container for owner tests that supply their own rows.
pub(crate) fn empty_container_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::container::scan_bytes_ok(build_prt("test", &[]));
    scan.framing.data = Vec::new().into();
    scan
}

/// Decodes native payload strings for exact byte assertions.
pub(crate) fn native_bytes(value: &serde_json::Value) -> Vec<u8> {
    json::from_value::<cadmpeg_ir::native::bytes::NativeBytes>(value.clone())
        .expect("native hexadecimal byte string")
        .into_inner()
}

/// A component table: a sub-assembly at the identity,
/// part `BRACKET` with x along x, z along negative y, and origin
/// `(340, 408, 0)`, and part `BRACKET` turned a quarter turn about z with
/// origin `(-355, 2.5, 619)`.
pub(crate) fn members_table() -> Vec<u8> {
    let mut table = b"\xe0\x00members\0\xf1\xf8\x03\xf7\x44\xfb\xe3".to_vec();
    table.extend_from_slice(b"\xe0\x01id\0\x2a\xe0\x01type\0\x01");
    table.extend_from_slice(b"\xe0\x0aname\0SUBASM\0\xe0\x0afamily_name\0SUBASM\0");
    table.extend_from_slice(b"\xe0\x00tha_ref\0\xe1");
    table.extend_from_slice(b"\xe0\x02e1\0\xf8\x03\x0f\x18\xe4");
    table.extend_from_slice(b"\xe0\x02e2\0\xf8\x03\x18\x0f\x18");
    table.extend_from_slice(b"\xe0\x02e3\0\xf8\x03\x18\xe4\x0f");
    table.extend_from_slice(b"\xe0\x02origin\0\xf8\x03\x18\xe5");
    table.extend_from_slice(b"\xf1\xf7\x44\xe3");
    table.extend_from_slice(b"\x8a\x0f\x02BRACKET\0BRACKET\0\xe1");
    table.extend_from_slice(b"\x0f\x18\xe4\x18\xe4\x0f\x18\x10\x18");
    table.extend_from_slice(b"\x2d\x75\x40\x00\x00\x00\x00\x00\x2f\x79\x80\x18\xe3");
    table.extend_from_slice(b"\x8a\x10\x02BRACKET\0BRACKET\0\xe1");
    table.extend_from_slice(b"\x18\x0f\x18\x10\x18\xe4\x18\xe4\x0f");
    table.extend_from_slice(b"\x48\x76\x30\x8f\x00\x00\x00\x00\x00\x00\x2f\x83\x58\xf4");
    table
}

/// A `NeuAsmSld` payload holding `table`.
pub(crate) fn neu_asm_payload(table: Vec<u8>) -> Vec<u8> {
    let mut payload = b"\xe0\x00Sld_NeutAssem\0\xe3".to_vec();
    payload.extend(table);
    payload.push(0x04);
    payload
}

/// A minimal assembly file: an `ASSEMBLY` header, model name `TOP_ASSY`, and
/// the [`members_table`] component table.
pub(crate) fn build_asm() -> Vec<u8> {
    build_asm_with(members_table())
}

/// [`build_asm`] with `table` as its component table.
pub(crate) fn build_asm_with(table: Vec<u8>) -> Vec<u8> {
    build_asm_sections(&[("NeuAsmSld", neu_asm_payload(table))])
}

/// An `ASSEMBLY` file with model name `TOP_ASSY` and `sections` after it.
pub(crate) fn build_asm_sections(sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut all = vec![("BasBasData", b"\xe0\x0amodel_name\0TOP_ASSY\0".to_vec())];
    all.extend(sections.iter().cloned());
    let part = build_prt_raw("test", &all);
    let header_end = part
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("header line");
    let mut assembly = b"#UGC:2 ASSEMBLY 2562 2120".to_vec();
    assembly.extend_from_slice(&part[header_end..]);
    assembly
}
