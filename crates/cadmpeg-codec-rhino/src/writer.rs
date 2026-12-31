// SPDX-License-Identifier: Apache-2.0
//! Native Rhino 3DM archive writing.

use crate::mesh::{
    FaceIndexWidth, CHANNEL_COLOR, CHANNEL_CURVATURE, CHANNEL_SURFACE_PARAMETERS, CHANNEL_UV,
};
use cadmpeg_ir::index::records::TopologyRecords;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::convert::Infallible;
use std::io::{Seek, SeekFrom, Write};

mod convert;
mod exact;
mod materials;
mod model;
mod product;
mod subd;
pub(crate) mod target;
mod trims;
use model::{
    TrimEdge, WritableEdge, WritableEdgeCurve, WritableFaceSurface, WritableModel,
    WritableObjectCurve, WritablePcurve, WritableVertex,
};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{record_invalid, ListedExportLoss};
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::queries::carrier_display::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::queries::instances::without_nested_overrides;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::tessellation::MeshProperty;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::shell_components::{connected_faces, Join};
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::{Loop, PcurveUse};
use cadmpeg_lower::edge_ranges::{edges_with_directed_uses, unstated_edge_ranges, EdgeRangePlan};
use sha2::{Digest, Sha256};

use crate::chunks::{MAGIC, TCODE_ENDOFFILE, TCODE_SHORT};
use crate::loss::RhinoLossCode;
use crate::RhinoArchiveVersion;

const EPS_WRITE_DEGENERATE: f64 = 1.0e-10;

fn stated_write_tolerance(stated: Option<cadmpeg_ir::scalar::PositiveLength>, ir: &CadIr) -> f64 {
    stated
        .map_or_else(
            || ir.tolerances.linear.get(),
            cadmpeg_ir::scalar::PositiveLength::get,
        )
        .max(EPS_WRITE_DEGENERATE)
}

trait WriteSeek: Write + Seek {}
impl<T: Write + Seek> WriteSeek for T {}

const TCODE_PROPERTIES_TABLE: u32 = 0x1000_0014;
const TCODE_SETTINGS_TABLE: u32 = 0x1000_0015;
const TCODE_BITMAP_TABLE: u32 = 0x1000_0016;
const TCODE_TEXTURE_MAPPING_TABLE: u32 = 0x1000_0025;
const TCODE_MATERIAL_TABLE: u32 = 0x1000_0010;
const TCODE_LINETYPE_TABLE: u32 = 0x1000_0023;
const TCODE_LAYER_TABLE: u32 = 0x1000_0011;
const TCODE_GROUP_TABLE: u32 = 0x1000_0018;
const TCODE_FONT_TABLE: u32 = 0x1000_0019;
const TCODE_DIMSTYLE_TABLE: u32 = 0x1000_0020;
const TCODE_LIGHT_TABLE: u32 = 0x1000_0012;
const TCODE_HATCH_PATTERN_TABLE: u32 = 0x1000_0022;
const TCODE_INSTANCE_DEFINITION_TABLE: u32 = 0x1000_0021;
const TCODE_OBJECT_TABLE: u32 = 0x1000_0013;
const TCODE_HISTORY_RECORD_TABLE: u32 = 0x1000_0026;
const TCODE_ENDOFTABLE: u32 = 0xffff_ffff;
const TCODE_PROPERTIES_OPENNURBS_VERSION: u32 = 0xa000_0026;
const CLASS_USERDATA_VERSION: u8 = 0x22;

fn class_userdata_record(
    class_uuid: [u8; 16],
    archive_version: RhinoArchiveVersion,
    writer_version: RhinoArchiveVersion,
    payload_chunk: &[u8],
) -> Result<Vec<u8>, CodecError> {
    let mut header = class_uuid.to_vec();
    header.extend(class_uuid);
    header.extend(1_i32.to_le_bytes());
    for index in 0..16 {
        let value: f64 = if index % 5 == 0 { 1.0 } else { 0.0 };
        header.extend(value.to_le_bytes());
    }
    header.extend(crate::presentation::OPENNURBS6_APPLICATION.to_wire());
    header.push(0);
    header.extend(
        i32::try_from(archive_version.value())
            .map_err(|_| CodecError::Malformed("the archive version exceeds i32".into()))?
            .to_le_bytes(),
    );
    header.extend(
        u32::try_from(opennurbs_writer_version(writer_version))
            .map_err(|_| CodecError::Malformed("the writer version exceeds u32".into()))?
            .to_le_bytes(),
    );
    let mut body = vec![CLASS_USERDATA_VERSION];
    body.extend(crc_chunk(
        crate::class_wrapper::CLASS_USERDATA_HEADER,
        &header,
    )?);
    body.extend(payload_chunk);
    crc_chunk_with_direct(
        crate::class_wrapper::CLASS_USERDATA,
        &body,
        &[CLASS_USERDATA_VERSION],
    )
}

/// `OpenNURBS` writer version stamped into written archives and class-userdata
/// headers.
///
/// Archive 50 uses the legacy `YYYYMMDDn` form with `n = 5`; archives 60, 70,
/// and 80 use `ON_VersionNumberConstruct(major, minor, year, month, day, 0)`.
/// Each value is above every layout-selecting reader threshold for its band.
const fn opennurbs_writer_version(version: RhinoArchiveVersion) -> i64 {
    match version {
        RhinoArchiveVersion::V5 => 202_401_015,
        RhinoArchiveVersion::V6 => 2_348_836_140, // (6, 0, 2017-08-24, 0)
        RhinoArchiveVersion::V7 => 2_386_853_780, // (7, 17, 2022-04-01, 0)
        RhinoArchiveVersion::V8 => 2_415_954_340, // (8, 0, 2024-01-01, 0)
    }
}
const TCODE_UNITS_AND_TOLERANCES: u32 = 0x2000_8031;
const TCODE_LAYER_RECORD: u32 = 0x2000_8050;
const TCODE_OBJECT_RECORD: u32 = 0x2000_8070;
const TCODE_OBJECT_RECORD_TYPE: u32 = 0x0200_0071;
const TCODE_OBJECT_RECORD_ATTRIBUTES: u32 = 0x0200_8072;
const TCODE_OBJECT_RECORD_END: u32 = 0x0200_007f;
const TCODE_CLASS_WRAPPER: u32 = 0x0002_7ffa;
const TCODE_CLASS_UUID: u32 = 0x0002_fffb;
const TCODE_CLASS_DATA: u32 = 0x0002_fffc;
const TCODE_CLASS_END: u32 = 0x0002_7fff;

const POINT_CLASS: [u8; 16] = [
    0x1d, 0x1a, 0x10, 0xc3, 0x57, 0xf1, 0xd3, 0x11, 0xbf, 0xe7, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const POINT_CLOUD_CLASS: [u8; 16] = [
    0x47, 0xf3, 0x88, 0x24, 0xfa, 0xf8, 0xd3, 0x11, 0xbf, 0xec, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const LINE_CLASS: [u8; 16] = [
    0xdb, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const BREP_CLASS: [u8; 16] = [
    0xc5, 0xdb, 0xb5, 0x60, 0x60, 0xe6, 0xd3, 0x11, 0xbf, 0xe4, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const ARC_CLASS: [u8; 16] = [
    0x2a, 0xbe, 0x33, 0xcf, 0xb4, 0x09, 0xd4, 0x11, 0xbf, 0xfb, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const NURBS_CURVE_CLASS: [u8; 16] = [
    0xdd, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const NURBS_SURFACE_CLASS: [u8; 16] = [
    0xde, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const PLANE_SURFACE_CLASS: [u8; 16] = [
    0xdf, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const MESH_CLASS: [u8; 16] = [
    0xe4, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const LAYER_CLASS: [u8; 16] = [
    0x13, 0x98, 0x80, 0x95, 0x85, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
];
const DEFAULT_RELATIVE_TOLERANCE: f64 = 0.01;
const DEFAULT_ANGULAR_TOLERANCE: f64 = std::f64::consts::PI / 180.0;

fn withheld_display_meshes(ir: &CadIr) -> std::collections::BTreeSet<&str> {
    use cadmpeg_ir::tessellation::Meshed;
    ir.model
        .tessellations
        .iter()
        .filter(|mesh| {
            matches!(
                mesh.of,
                Meshed::Body { .. } | Meshed::Display { .. } | Meshed::Presentation { .. }
            )
        })
        .map(|mesh| mesh.id.as_str())
        .collect()
}

pub(super) struct Written {
    pub(super) wrote_object: bool,
    pub(super) losses: Vec<LossNote>,
}

fn write(
    ir: &CadIr,
    version: RhinoArchiveVersion,
    unjoined: &BTreeSet<&str>,
    ctx: &DecodeContext<'_>,
    output: &mut Vec<u8>,
) -> Result<Written, CodecError> {
    write_seekable(
        ir,
        version,
        unjoined,
        ctx,
        &mut std::io::Cursor::new(output),
    )
}

fn write_seekable(
    ir: &CadIr,
    version: RhinoArchiveVersion,
    unjoined: &BTreeSet<&str>,
    ctx: &DecodeContext<'_>,
    output: &mut dyn WriteSeek,
) -> Result<Written, CodecError> {
    let mut plan = prepare_write(ir, version, unjoined, ctx, Schedule::default())?;
    write_archive_prefix(
        ir.tolerances.linear.get(),
        plan.angular,
        plan.notes.as_deref(),
        &plan.materials,
        &plan.instance_definitions,
        version,
        output,
    )?;
    let table_start = output.stream_position()?;
    output.write_all(&TCODE_OBJECT_TABLE.to_le_bytes())?;
    output.write_all(&0_i64.to_le_bytes())?;
    let body_start = output.stream_position()?;
    plan.records.seek(SeekFrom::Start(0))?;
    std::io::copy(&mut plan.records, output)?;
    let wrote_object = output.stream_position()? != body_start;
    output.write_all(&short_chunk(TCODE_ENDOFTABLE, 0))?;
    let table_end = output.stream_position()?;
    let body_len = archive_body_len(table_end - body_start)?;
    output.seek(SeekFrom::Start(table_start + 4))?;
    output.write_all(&body_len.to_le_bytes())?;
    output.seek(SeekFrom::Start(table_end))?;
    output.write_all(&table(TCODE_HISTORY_RECORD_TABLE, &[])?)?;
    let final_size = archive_final_size(output.stream_position()?)?;
    output.write_all(&long_chunk(TCODE_ENDOFFILE, &final_size.to_le_bytes())?)?;
    Ok(Written {
        wrote_object,
        losses: plan.losses,
    })
}

fn write_archive_prefix(
    linear: f64,
    angular: f64,
    notes: Option<&str>,
    materials: &[Vec<u8>],
    instance_definitions: &[Vec<u8>],
    version: RhinoArchiveVersion,
    output: &mut dyn WriteSeek,
) -> Result<(), CodecError> {
    output.write_all(&header(version))?;
    output.write_all(&long_chunk(1, b"cadmpeg")?)?;
    let mut properties = vec![short_chunk(
        TCODE_PROPERTIES_OPENNURBS_VERSION,
        opennurbs_writer_version(version),
    )];
    if let Some(notes) = notes {
        properties.push(notes_record(notes)?);
    }
    output.write_all(&table(TCODE_PROPERTIES_TABLE, &properties)?)?;
    output.write_all(&table(
        TCODE_SETTINGS_TABLE,
        &[units_record(linear, angular)?],
    )?)?;
    for (typecode, rows) in [
        (TCODE_BITMAP_TABLE, &[][..]),
        (TCODE_TEXTURE_MAPPING_TABLE, &[][..]),
        (TCODE_MATERIAL_TABLE, materials),
        (TCODE_LINETYPE_TABLE, &[][..]),
        (TCODE_GROUP_TABLE, &[][..]),
        (TCODE_FONT_TABLE, &[][..]),
        (TCODE_DIMSTYLE_TABLE, &[][..]),
        (TCODE_LIGHT_TABLE, &[][..]),
        (TCODE_HATCH_PATTERN_TABLE, &[][..]),
        (TCODE_INSTANCE_DEFINITION_TABLE, instance_definitions),
    ] {
        output.write_all(&table(typecode, rows)?)?;
        if typecode == TCODE_LINETYPE_TABLE {
            output.write_all(&table(
                TCODE_LAYER_TABLE,
                &[zero_crc_chunk(
                    TCODE_LAYER_RECORD,
                    &class_wrapper(LAYER_CLASS, &default_layer_payload()?)?,
                )?],
            )?)?;
        }
    }
    Ok(())
}

struct BrepScope {
    identity: String,
    ir: CadIr,
    held: BTreeSet<String>,
    points: BTreeSet<String>,
    surfaces: BTreeSet<String>,
    curves: BTreeSet<String>,
    pcurves: BTreeSet<String>,
}

struct NestedPayload {
    body: Vec<u8>,
    direct: Vec<u8>,
}

struct WritePlan {
    materials: Vec<Vec<u8>>,
    instance_definitions: Vec<Vec<u8>>,
    records: std::io::Cursor<Vec<u8>>,
    angular: f64,
    notes: Option<String>,
    losses: Vec<LossNote>,
}

struct Records {
    file: std::io::Cursor<Vec<u8>>,
    omitted: Vec<(String, String)>,
}

impl Records {
    fn write_admitted<T>(
        &mut self,
        id: &str,
        built: Result<(Vec<u8>, T), CodecError>,
    ) -> Result<Option<T>, CodecError> {
        match crate::loss::admit_non_resource(built)? {
            Ok((record, extra)) => {
                self.file.write_all(&record)?;
                Ok(Some(extra))
            }
            Err(error) => {
                self.omitted.push((id.to_owned(), error.to_string()));
                Ok(None)
            }
        }
    }

    fn write_record(
        &mut self,
        id: &str,
        built: Result<Vec<u8>, CodecError>,
    ) -> Result<bool, CodecError> {
        Ok(self
            .write_admitted(id, built.map(|record| (record, ())))?
            .is_some())
    }
}

fn brep_scopes(
    ir: &CadIr,
    unjoined: &BTreeSet<&str>,
    schedule: Schedule,
) -> (Vec<BrepScope>, Vec<(String, Vec<String>)>) {
    use cadmpeg_ir::topology::BodyKind;

    let geometry = &ir.geometry;
    let index = BodyIndex::new(geometry);
    let lists = index.records().children();
    let mut planned = Vec::new();
    let mut splits = Vec::new();
    for body in geometry
        .bodies
        .iter()
        .filter(|body| matches!(body.kind, BodyKind::Sheet | BodyKind::Solid))
    {
        let mut pieces = Vec::new();
        for region in lists.stated_body_regions(&body.id) {
            for shell in region.stated_shells() {
                let faces = lists.stated_shell_faces(shell);
                if faces.is_empty() {
                    continue;
                }
                if unjoined.contains(region.id.as_str()) {
                    pieces.extend(
                        faces
                            .iter()
                            .map(|&face| (face.id.as_str().to_owned(), region, shell, vec![face])),
                    );
                } else {
                    pieces.push((shell.as_str().to_owned(), region, shell, faces.to_vec()));
                }
            }
        }
        if let [piece] = pieces.as_mut_slice() {
            body.id.as_str().clone_into(&mut piece.0);
        } else if !pieces.is_empty() {
            splits.push((
                body.id.as_str().to_owned(),
                pieces.iter().map(|piece| piece.0.clone()).collect(),
            ));
        }
        planned.extend(
            pieces
                .into_iter()
                .map(|(identity, region, shell, faces)| (identity, body, region, shell, faces)),
        );
    }
    let scopes = schedule.map(planned.len(), |at| {
        let (identity, body, region, shell, faces) = &planned[at];
        brep_scope(ir, &index, identity.clone(), body, region, shell, faces)
    });
    (scopes, splits)
}

/// Keeps the carriers and vertices that a 3DM brep stores, so that the others
/// are named as left out: the vertex and pcurves of a loop without edges, the
/// curve of a coedge use, the segments of a composite curve and the support of
/// a pcurve.
fn retain_stored(geometry: &mut cadmpeg_ir::brep::Topology) {
    let stored = (geometry.faces.iter().map(|face| face.surface.as_str()))
        .chain(
            (geometry.coedges.iter())
                .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.as_str())),
        )
        .chain((geometry.loops.iter()).flat_map(|loop_| {
            loop_
                .vertex_pcurves()
                .map(|use_| use_.pcurve.as_str())
                .chain(loop_.vertices().map(cadmpeg_ir::ids::VertexId::as_str))
        }))
        .chain((geometry.edges.iter()).flat_map(|edge| {
            let ends = edge.vertices().map(cadmpeg_ir::ids::VertexId::as_str);
            ends.chain(edge.curve().map(cadmpeg_ir::ids::CurveId::as_str))
        }))
        .collect::<BTreeSet<_>>();
    let is_stored = |id: &str| stored.contains(id);
    geometry
        .surfaces
        .retain(|record| is_stored(record.id.as_str()));
    geometry
        .pcurves
        .retain(|record| is_stored(record.id.as_str()));
    geometry
        .curves
        .retain(|record| is_stored(record.id.as_str()));
    geometry
        .vertices
        .retain(|record| is_stored(record.id.as_str()));
    let points = (geometry.vertices.iter())
        .map(|vertex| vertex.point.as_str())
        .collect::<BTreeSet<_>>();
    geometry
        .points
        .retain(|record| points.contains(record.id.as_str()));
}

fn topology_and_pcurve_ids(geometry: &cadmpeg_ir::brep::Topology) -> impl Iterator<Item = &str> {
    geometry
        .bodies
        .iter()
        .map(|record| record.id.as_str())
        .chain(geometry.topology_and_pcurve_ids())
}

fn brep_scope<'a>(
    ir: &CadIr,
    index: &BodyIndex<'a>,
    identity: String,
    body: &cadmpeg_ir::topology::Body,
    region: &cadmpeg_ir::topology::Region,
    shell: &cadmpeg_ir::ids::ShellId,
    faces: &[&'a cadmpeg_ir::topology::Face],
) -> BrepScope {
    fn ids<T: EntitySchema>(records: &[T]) -> impl Iterator<Item = String> + '_ {
        records.iter().map(|record| record.identity().to_owned())
    }

    let mut scoped = CadIr::empty();
    scoped.tolerances = ir.tolerances;
    scoped.geometry = index.part(faces.iter().map(|face| UsedRecord::Face(&face.id)));
    retain_stored(&mut scoped.geometry);
    scoped.geometry.bodies.push(body.clone());
    let mut region = region.clone();
    if !region.stated_shells().eq(std::iter::once(shell)) {
        region.set_shells(vec![shell.clone()]);
    }
    scoped.geometry.regions.push(region);
    if let Some(shell) = index.records().shells(shell.as_str()) {
        let mut shell = shell.clone();
        shell.members.clear();
        scoped.geometry.shells.push(shell);
    }
    let geometry = &scoped.geometry;
    let held = topology_and_pcurve_ids(geometry)
        .map(str::to_owned)
        .collect();
    BrepScope {
        identity,
        held,
        points: ids(&geometry.points).collect(),
        surfaces: ids(&geometry.surfaces).collect(),
        curves: ids(&geometry.curves).collect(),
        pcurves: ids(&geometry.pcurves).collect(),
        ir: scoped,
    }
}

/// `source` with each edge that states no parameter range, other than those
/// of `held`, ranged over the range its vertices fix on its curve in `model`,
/// the document that `source` is a scope of, and the plan that states the
/// ranges ([`unstated_edge_ranges`]): a 3DM edge stores the domain of its curve
/// that it runs over (§15.2). A trim or a use curve of the edge fixes its
/// direction.
fn range_edges<'ir>(
    ctx: &DecodeContext<'_>,
    model: &ModelIndex<'_>,
    source: &'ir CadIr,
    held: &BTreeSet<String>,
) -> Result<(Cow<'ir, CadIr>, EdgeRangePlan), CodecError> {
    let planned;
    let ir = if held.is_empty() {
        source
    } else {
        let mut without = source.clone();
        for edge in &mut without.geometry.edges {
            if held.contains(edge.id.as_str()) {
                edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(None, None)
                    .map_err(|error| CodecError::malformed(format_args!("{error}")))?;
            }
        }
        planned = without;
        &planned
    };

    let directed = edges_with_directed_uses(&ir.geometry);
    let Some(mut plan) = unstated_edge_ranges(
        ctx,
        model,
        &ir.geometry,
        |_| true,
        |edge| directed.contains(&edge.id),
    )?
    else {
        return Ok((Cow::Borrowed(source), EdgeRangePlan::default()));
    };
    let mut ranged = source.clone();
    plan.apply(&mut ranged);
    widen_to_edge_ends(ctx, source, &mut ranged, &mut plan)?;
    Ok((Cow::Owned(ranged), plan))
}

fn widen_to_edge_ends(
    ctx: &DecodeContext<'_>,
    source: &CadIr,
    ranged: &mut CadIr,
    plan: &mut EdgeRangePlan,
) -> Result<(), CodecError> {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::EvaluationFailure;
    use cadmpeg_ir::scalar::PositiveLength;
    use std::collections::{BTreeMap, HashMap};

    let unranged = source
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_none())
        .map(|edge| edge.id.as_str())
        .collect::<BTreeSet<_>>();
    let off_curve = plan
        .off_curve
        .iter()
        .map(|(edge, _)| edge.as_str())
        .collect::<BTreeSet<_>>();
    let positions = cadmpeg_lower::edge_ranges::vertex_positions(&ranged.geometry);
    let index = ModelIndex::new_model_only(ranged);
    let mut raised = BTreeMap::<String, f64>::new();
    for edge in &ranged.geometry.edges {
        if !unranged.contains(edge.id.as_str()) || off_curve.contains(edge.id.as_str()) {
            continue;
        }
        let (Some(curve), Some(range), Some(ends)) =
            (edge.curve(), edge.param_range(), edge.ends.as_ref())
        else {
            continue;
        };
        let reach = stated_write_tolerance(edge.tolerance, ranged);
        for (vertex, parameter) in [(&ends.start, range.get()[0]), (&ends.end, range.get()[1])] {
            let Some(&(position, own)) = positions.get(vertex.as_str()) else {
                continue;
            };
            let end = match cadmpeg_ir::eval::model_curve_point_by_id(
                EvaluationAdmission::Write(ctx),
                &index,
                curve,
                parameter,
            ) {
                Ok(end) => end.get(),
                Err(EvaluationFailure::ResourceLimit(limit)) => {
                    return Err(CodecError::ResourceLimit(limit));
                }
                Err(_) => continue,
            };
            let distance = end.distance(position);
            if distance > own.map_or(reach, |own| own.max(reach)) {
                let entry = raised.entry(vertex.as_str().to_owned()).or_insert(distance);
                *entry = entry.max(distance);
            }
        }
    }
    drop(index);
    let raised = raised
        .into_iter()
        .filter_map(|(vertex, distance)| Some((vertex, PositiveLength::new(distance)?)))
        .collect::<HashMap<_, _>>();
    for vertex in &mut ranged.geometry.vertices {
        let Some(&tolerance) = raised.get(vertex.id.as_str()) else {
            continue;
        };
        vertex.tolerance = Some(tolerance);
        plan.widened
            .entry(vertex.id.clone())
            .and_modify(|widened| {
                if tolerance.get() > widened.get() {
                    *widened = tolerance;
                }
            })
            .or_insert(tolerance);
    }
    Ok(())
}

fn brep_pieces(scope: &BrepScope, converted: &mut convert::ConvertedScope) -> Vec<BrepScope> {
    use cadmpeg_ir::topology::BodyKind;

    let convert::ConvertedScope { ir, findings } = converted;
    if !findings.dropped.is_empty() || !findings.unjoined.is_empty() {
        for body in &mut ir.geometry.bodies {
            if body.kind == BodyKind::Solid {
                body.kind = BodyKind::Sheet;
            }
        }
    }
    let ir = &*ir;
    let geometry = &ir.geometry;
    let (Some(body), Some(region), Some(shell)) = (
        geometry.bodies.first(),
        geometry.regions.first(),
        geometry.shells.first(),
    ) else {
        let piece = BrepScope {
            identity: scope.identity.clone(),
            ir: ir.clone(),
            held: BTreeSet::new(),
            points: BTreeSet::new(),
            surfaces: BTreeSet::new(),
            curves: BTreeSet::new(),
            pcurves: BTreeSet::new(),
        };
        return vec![piece];
    };
    let index = BodyIndex::new(&ir.geometry);
    let components = disjoint_set::groups(&connected_faces(
        &geometry.faces,
        &geometry.loops,
        &geometry.coedges,
        &geometry.edges,
        Join::Edge,
    ));
    let single = components.len() == 1;
    components
        .into_iter()
        .map(|component| {
            let faces: Vec<_> = component
                .iter()
                .map(|&face| &geometry.faces[face])
                .collect();
            let identity = if single {
                scope.identity.clone()
            } else {
                faces[0].id.as_str().to_owned()
            };
            brep_scope(ir, &index, identity, body, region, &shell.id, &faces)
        })
        .collect()
}

fn faces_on_ranged_edges(source: &CadIr, ranged: &CadIr) -> BTreeSet<String> {
    let stated = ranged
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_some())
        .map(|edge| edge.id.as_str())
        .collect::<BTreeSet<_>>();
    let edges = source
        .geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_none() && stated.contains(edge.id.as_str()))
        .map(|edge| edge.id.as_str())
        .collect::<BTreeSet<_>>();
    let records = TopologyRecords::new(&source.geometry);
    source
        .geometry
        .coedges
        .iter()
        .filter(|coedge| edges.contains(coedge.edge.as_str()))
        .filter_map(|coedge| {
            records
                .loops(coedge.owner_loop.as_str())
                .map(|loop_| loop_.face.as_str())
        })
        .map(|face| (*face).to_owned())
        .collect()
}

fn range_losses(
    ranges: &EdgeRangePlan,
    scope: &BrepScope,
    pieces: &[BrepScope],
    split: &[convert::EdgeSplit],
    unjoined_origins: &BTreeMap<String, String>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    if ranges.widened.is_empty() && ranges.assumed_arcs.is_empty() && ranges.off_curve.is_empty() {
        return losses;
    }
    let written_vertices = pieces
        .iter()
        .flat_map(|piece| &piece.ir.geometry.vertices)
        .map(|vertex| vertex.id.as_str())
        .collect::<BTreeSet<_>>();
    let written_edges = pieces
        .iter()
        .flat_map(|piece| &piece.ir.geometry.edges)
        .map(|edge| edge.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut sources = std::collections::HashSet::new();
    for id in written_edges.iter().copied().chain(
        split
            .iter()
            .filter(|s| s.pieces.iter().any(|p| written_edges.contains(p.as_str())))
            .map(|s| s.edge.as_str()),
    ) {
        sources.insert(id);
        if let Some(origin) = unjoined_origins.get(id) {
            sources.insert(origin.as_str());
        }
    }
    let edge_written = |edge: &str| sources.contains(edge);
    for (vertex, text) in ranges.widened_texts(" mm") {
        if written_vertices.contains(vertex.as_str()) {
            losses.push(
                RhinoLossCode::VertexToleranceWidened
                    .note(format!("vertex {vertex} of {}: {text}", scope.identity)),
            );
        }
    }
    for (edge, text) in ranges.assumed_arc_texts() {
        if edge_written(edge.as_str()) {
            losses.push(
                RhinoLossCode::WriterEdgeRangeAssumed
                    .note(format!("edge {edge} of {}: {text}", scope.identity)),
            );
        }
    }
    let off_curve = ranges
        .off_curve_texts(" mm")
        .filter(|(edge, _)| edge_written(edge.as_str()))
        .map(|(edge, text)| format!("edge {edge} ({text})"))
        .collect::<Vec<_>>();
    if !off_curve.is_empty() {
        losses.push(record_invalid(
            cadmpeg_ir::schema::EntityKind::Edge,
            format!(
                "{} edge(s) of {} are written with a vertex off their curve, ranged \
                 between the vertices' feet: {}",
                off_curve.len(),
                scope.identity,
                off_curve.join("; ")
            ),
        ));
    }
    losses
}

type BrepRecord = (Vec<u8>, Vec<LossNote>, Vec<model::TrimMiss>, product::BBox);

struct ScopeWrite {
    pieces: Vec<(BrepScope, Result<BrepRecord, CodecError>)>,
    findings: convert::ScopeFindings,
    ranges: EdgeRangePlan,
}

struct BrepStyle<'a> {
    style: materials::ObjectStyle,
    face_styles: HashMap<String, materials::FaceStyle>,
    fallback_name: Option<&'a str>,
}

fn scope_write(
    ctx: &DecodeContext<'_>,
    model: &ModelIndex<'_>,
    compounds: &convert::CompoundIndex<'_>,
    scope: &BrepScope,
    archive_version: RhinoArchiveVersion,
    brep_style: &BrepStyle<'_>,
) -> Result<ScopeWrite, CodecError> {
    let (first, first_ranges) = range_edges(ctx, model, &scope.ir, &BTreeSet::new())?;
    let mut trims = model::TrimChecks::new(faces_on_ranged_edges(&scope.ir, &first));
    let first_ranged = ranged_edges(&first);
    let mut refused = BTreeMap::<String, String>::new();
    let mut converted = convert::convert_scope(ctx, compounds, &first, &refused)?;
    let mut source: Cow<'_, CadIr> = Cow::Borrowed(&*first);
    let mut ranges = first_ranges.clone();
    loop {
        let pieces = brep_pieces(scope, &mut converted)
            .into_iter()
            .map(|piece| {
                crate::loss::admit_non_resource(brep_record(
                    ctx,
                    &piece,
                    archive_version,
                    &trims,
                    brep_style,
                ))
                .map(|record| (piece, record))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut missed = BTreeMap::<String, String>::new();
        for (_, record) in &pieces {
            let Ok((_, _, misses, _)) = record else {
                continue;
            };
            for miss in misses {
                if !refused.contains_key(&miss.face) {
                    missed
                        .entry(miss.face.clone())
                        .or_insert_with(|| miss.reason.clone());
                }
            }
        }
        if missed.is_empty() {
            return Ok(ScopeWrite {
                pieces,
                findings: converted.findings,
                ranges,
            });
        }
        refused.extend(missed.clone());
        let held = edges_only_of(&scope.ir, &refused.keys().cloned().collect());
        let (replanned, plan) = range_edges(ctx, model, &scope.ir, &held)?;
        let kept = ranged_edges(&replanned);
        let (next, plan) = if first_ranged
            .iter()
            .all(|edge| held.contains(edge) || kept.contains(edge))
        {
            (replanned, plan)
        } else {
            (Cow::Borrowed(&*first), first_ranges.clone())
        };
        ranges = plan;
        if same_but_edges(&source, &next, &held) {
            converted.refuse(&missed);
        } else {
            converted = convert::convert_scope(ctx, compounds, &next, &refused)?;
            trims.forget();
            source = next;
        }
    }
}

/// Whether two rangings of one scope differ at most in the edges `held`.
fn same_but_edges(left: &CadIr, right: &CadIr, held: &BTreeSet<String>) -> bool {
    let (left, right) = (&left.geometry, &right.geometry);
    left.vertices == right.vertices
        && left
            .edges
            .iter()
            .zip(&right.edges)
            .all(|(left, right)| left == right || held.contains(left.id.as_str()))
}

fn ranged_edges(ir: &CadIr) -> BTreeSet<String> {
    ir.geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_some())
        .map(|edge| edge.id.as_str().to_owned())
        .collect()
}

fn edges_only_of(ir: &CadIr, faces: &BTreeSet<String>) -> BTreeSet<String> {
    if faces.is_empty() {
        return BTreeSet::new();
    }
    let records = TopologyRecords::new(&ir.geometry);
    let mut only = BTreeMap::<&str, bool>::new();
    for coedge in &ir.geometry.coedges {
        let on_refused = records
            .loops(coedge.owner_loop.as_str())
            .map(|loop_| loop_.face.as_str())
            .is_some_and(|face| faces.contains(face));
        *only.entry(coedge.edge.as_str()).or_insert(true) &= on_refused;
    }
    only.into_iter()
        .filter(|(_, only)| *only)
        .map(|(edge, _)| edge.to_owned())
        .collect()
}

fn brep_record(
    ctx: &DecodeContext<'_>,
    scope: &BrepScope,
    archive_version: RhinoArchiveVersion,
    trims: &model::TrimChecks,
    brep_style: &BrepStyle<'_>,
) -> Result<BrepRecord, CodecError> {
    let placed;
    let mut dropped_tolerances = None;
    let ir = match scope.ir.geometry.bodies[0].transform {
        Some(transform) => {
            let (ir, dropped) = placed_brep(&scope.ir, transform)?;
            placed = ir;
            dropped_tolerances = dropped;
            &placed
        }
        None => &scope.ir,
    };
    let mut model = WritableModel::try_new(ctx, ir, trims, archive_version.uses_face_array_v2())?;
    if !model.trim_misses.is_empty() {
        return Ok((
            Vec::new(),
            model.losses,
            model.trim_misses,
            product::BBox::empty(),
        ));
    }
    model.losses.extend(dropped_tolerances);
    let bbox = brep_bbox(&model);
    let mut unset_face_colors = Vec::new();
    let payload = brep_payload(
        ctx,
        &model,
        bbox,
        archive_version,
        &brep_style.face_styles,
        &mut unset_face_colors,
    )?;
    model
        .losses
        .extend(RhinoLossCode::WriterValueOmitted.listed(
            "writes these faces with RGBA [255, 255, 255, 255], which matches the 3DM unset \
         face-color marker and reads back without a face color",
            unset_face_colors,
        ));
    let body = model.body;
    let record = attributed_object_record_styled(
        0x10,
        BREP_CLASS,
        ObjectPayload::Nested(&payload),
        &scope.identity,
        written_name(body_object_name(body, brep_style.fallback_name)),
        brep_style.style,
    )?;
    Ok((record, model.losses, model.trim_misses, bbox))
}

fn placed_brep(
    ir: &CadIr,
    transform: cadmpeg_ir::transform::Transform,
) -> Result<(CadIr, Option<LossNote>), CodecError> {
    use cadmpeg_ir::geometry::placement::{placed_curve, placed_plane, placed_surface};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::queries::body_placement::stretch_tolerances;

    let linear = cadmpeg_ir::geometry::placement::image::Linear::of(transform);
    if linear.singular() {
        return Err(CodecError::NotImplemented(
            "the body placement is singular, and a 3DM Brep holds no placement".into(),
        ));
    }
    let reflected = linear.reflects();
    let rigid = transform.is_proper_rigid();
    let unplaceable =
        || CodecError::NotImplemented("the placed body leaves the finite range".into());
    let point = |point: cadmpeg_ir::scalar::FinitePoint3| {
        transform.apply_point(point.get()).ok_or_else(unplaceable)
    };
    let mut placed = ir.clone();
    placed.geometry.bodies[0].transform = None;
    let geometry = &mut placed.geometry;
    for record in &mut geometry.points {
        record.set_position(point(record.position())?);
    }
    for curve in &mut geometry.curves {
        match &mut curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                nurbs.try_map_control_points(|_, pole| point(pole))?;
            }
            CurveGeometry::Solved(solved @ SolvedCurveGeometry::Line(_)) if rigid => {
                *solved = placed_curve(transform, solved).ok_or_else(unplaceable)?;
            }
            _ => {}
        }
    }
    let edges = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((edge.curve()?.as_str(), edge.param_range()?.get())))
        .collect::<std::collections::HashMap<_, _>>();
    for curve in &mut geometry.curves {
        if let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry {
            if rigid {
                continue;
            }
            let range = edges.get(curve.id.as_str()).copied().ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "line {} bounds no edge range to place",
                    curve.id.as_str()
                ))
            })?;
            let origin = line.origin().get();
            let along = *line.direction().as_raw();
            let at = |parameter: f64| {
                point(
                    cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                        origin.x + along.x * parameter,
                        origin.y + along.y * parameter,
                        origin.z + along.z * parameter,
                    ))
                    .ok_or_else(unplaceable)?,
                )
            };
            let nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![range[0], range[0], range[1], range[1]],
                vec![at(range[0])?.get(), at(range[1])?.get()],
                None,
                false,
            )
            .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
            curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
        }
        if !matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Nurbs(_))
        ) {
            return Err(CodecError::NotImplemented(format!(
                "curve {} has no placed 3DM form",
                curve.id.as_str()
            )));
        }
    }
    let mut reframed = BTreeSet::new();
    for surface in &mut geometry.surfaces {
        match &mut surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) if !rigid => {
                (*plane, _) = placed_plane(transform, plane).ok_or_else(unplaceable)?;
                reframed.insert(surface.id.as_str().to_owned());
            }
            SurfaceGeometry::Solved(solved @ SolvedSurfaceGeometry::Plane(_)) => {
                *solved = placed_surface(transform, solved).ok_or_else(unplaceable)?;
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs.try_map_control_points(|_, pole| point(pole))?;
            }
            _ => {
                return Err(CodecError::NotImplemented(format!(
                    "surface {} has no placed 3DM form",
                    surface.id.as_str()
                )));
            }
        }
    }
    if !reframed.is_empty() {
        let loops = geometry
            .faces
            .iter()
            .filter(|face| reframed.contains(face.surface.as_str()))
            .flat_map(|face| face.loops.stated().map(|id| id.as_str().to_owned()))
            .collect::<BTreeSet<_>>();
        for coedge in &mut geometry.coedges {
            if loops.contains(coedge.owner_loop.as_str()) {
                coedge.pcurves.clear();
            }
        }
        let used = geometry
            .coedges
            .iter()
            .flat_map(|coedge| {
                coedge
                    .pcurves
                    .iter()
                    .map(|use_| use_.pcurve.as_str().to_owned())
            })
            .collect::<BTreeSet<_>>();
        geometry
            .pcurves
            .retain(|pcurve| used.contains(pcurve.id.as_str()));
    }
    let unwritable = stretch_tolerances(geometry, |_| Some(transform));
    if reflected {
        for face in &mut geometry.faces {
            face.sense = face.sense.reversed();
        }
        reverse_loops(geometry);
    }
    let loss = ListedExportLoss::ValueUnwritable.note(
        "Rhino",
        "writes these records without their tolerance, which the body placement scales past \
         the finite range",
        unwritable,
    );
    Ok((placed, loss))
}

fn reverse_loops(geometry: &mut cadmpeg_ir::brep::Topology) {
    let pcurve_holder = cadmpeg_ir::brep::Topology {
        edges: std::mem::take(&mut geometry.edges),
        pcurves: std::mem::take(&mut geometry.pcurves),
        ..Default::default()
    };
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&pcurve_holder);
    let interval = |use_: &PcurveUse, edge_range: Option<[f64; 2]>| {
        let pcurve = records.pcurves(use_.pcurve.as_str())?;
        DirectedParameterRange::new(convert::use_interval(use_, pcurve, edge_range).ok()?).ok()
    };
    for coedge in &mut geometry.coedges {
        let edge_range = records
            .edges(coedge.edge.as_str())
            .and_then(cadmpeg_ir::topology::Edge::param_range)
            .map(cadmpeg_ir::scalar::FiniteVector::get);
        coedge.sense = coedge.sense.reversed();
        coedge
            .pcurves
            .retain(|use_| interval(use_, edge_range).is_some());
        let Ok(()) = reverse_uses(&mut coedge.pcurves, |use_| {
            Ok::<_, Infallible>(interval(use_, edge_range))
        });
    }
    for loop_ in &mut geometry.loops {
        let Ok(()) = loop_
            .boundary
            .reverse(|use_| Ok::<_, Infallible>(interval(use_, None)));
    }
    drop(records);
    geometry.edges = pcurve_holder.edges;
    geometry.pcurves = pcurve_holder.pcurves;
    let used = geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .chain(geometry.loops.iter().flat_map(Loop::vertex_pcurves))
        .map(|use_| use_.pcurve.clone())
        .collect::<BTreeSet<_>>();
    geometry.pcurves.retain(|pcurve| used.contains(&pcurve.id));
}

fn joined_curve_record(
    ctx: &DecodeContext<'_>,
    compounds: &convert::CompoundIndex<'_>,
    curve: &cadmpeg_ir::geometry::Curve,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    let id = curve.id.as_str();
    let unwritable = |reason: String| {
        CodecError::NotImplemented(format!("joined curve {id} has no one NURBS form: {reason}"))
    };
    let domain = compounds.domain(ctx, curve).map_err(unwritable)?;
    let nurbs = compounds
        .joined_nurbs(ctx, id, domain)
        .ok_or_else(|| unwritable("it is not a joined curve".into()))?
        .map_err(unwritable)?;
    let mut joined = curve.clone();
    joined.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
        cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs),
    );
    let (class, payload) = WritableObjectCurve::try_new(&joined)?.payload()?;
    attributed_object_record_styled(4, class, ObjectPayload::Direct(&payload), id, None, style)
}

fn body_object_name<'a>(
    body: &'a cadmpeg_ir::topology::Body,
    fallback: Option<&'a str>,
) -> Option<&'a str> {
    match body.name.as_deref() {
        Some(name) if !name.trim().is_empty() => Some(name),
        other => fallback.or(other),
    }
}

fn written_name(name: Option<&str>) -> Option<&str> {
    name.map(|name| name.find('\0').map_or(name, |end| &name[..end]))
}

fn point_record(
    point: cadmpeg_ir::math::Point3,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    let mut payload = vec![0x10];
    payload.extend(point.x.to_le_bytes());
    payload.extend(point.y.to_le_bytes());
    payload.extend(point.z.to_le_bytes());
    attributed_object_record_styled(
        1,
        POINT_CLASS,
        ObjectPayload::Direct(&payload),
        identity,
        name,
        style,
    )
}

fn push_scope_losses(
    scope: &BrepScope,
    scope_pieces: &[BrepScope],
    scope_findings: &convert::ScopeFindings,
    ranges: &EdgeRangePlan,
    losses: &mut Vec<LossNote>,
) {
    let used_edges = if scope_findings.rejoined.is_empty() {
        BTreeSet::new()
    } else {
        scope_pieces
            .iter()
            .flat_map(|piece| &piece.ir.geometry.coedges)
            .map(|coedge| coedge.edge.as_str())
            .collect::<BTreeSet<_>>()
    };
    for (edge, gap) in &scope_findings.rejoined {
        if used_edges.contains(edge.as_str()) {
            losses.push(RhinoLossCode::WriterEdgeGapJoined.note(format!(
                "the curve pieces of edge {edge} of {} are joined at the midpoint of their \
                 ends, which are up to {gap} apart within the edge tolerance",
                scope.identity
            )));
        }
    }
    let written_edges = if scope_findings.split.is_empty()
        && scope_findings.seams.is_empty()
        && scope_findings.apexes.is_empty()
    {
        BTreeSet::new()
    } else {
        scope_pieces
            .iter()
            .flat_map(|piece| &piece.ir.geometry.edges)
            .map(|edge| edge.id.as_str())
            .collect::<BTreeSet<_>>()
    };
    for split in &scope_findings.split {
        if split
            .pieces
            .iter()
            .any(|id| written_edges.contains(id.as_str()))
        {
            losses.push(RhinoLossCode::WriterEdgeSplit.note(format!(
                "edge {} of {} is written as the edges {}, one for each run of its curve \
                 pieces that meet within the edge tolerance, with a vertex at the midpoint \
                 of each gap; the gaps are up to {} wide; each trim breaks where its image \
                 comes closest to the gap vertex, and the edges at a gap take a tolerance \
                 of up to {} that reaches the vertex and the trim ends",
                split.edge,
                scope.identity,
                split.pieces.join(", "),
                split.gap,
                split.tolerance
            )));
        }
    }
    for seam in &scope_findings.seams {
        if written_edges.contains(seam.edge.as_str()) {
            losses.push(RhinoLossCode::WriterSeamEdgeAdded.note(format!(
                "face {} of {} is written with the seam edge {}, the generator line between \
                 its ring vertices {} and {}, used twice in the one loop that its two \
                 loops become",
                seam.face, scope.identity, seam.edge, seam.vertices[0], seam.vertices[1]
            )));
        }
    }
    for apex in &scope_findings.apexes {
        if written_edges.contains(apex.edge.as_str()) {
            losses.push(RhinoLossCode::WriterApexTrimAdded.note(format!(
                "face {} of {} is written with the singular trim {} at its apex vertex {}, \
                 which joins the two generator lines that meet there in the parameters of \
                 its cone",
                apex.face, scope.identity, apex.edge, apex.vertex
            )));
        }
    }
    if !scope_findings.assumed_bands.is_empty() {
        let written_faces = scope_pieces
            .iter()
            .flat_map(|piece| &piece.ir.geometry.faces)
            .map(|face| face.id.as_str())
            .collect::<BTreeSet<_>>();
        for band in &scope_findings.assumed_bands {
            if written_faces.contains(band.face.as_str()) {
                losses.push(RhinoLossCode::WriterTorusBandAssumed.note(format!(
                    "face {} of {} is written on the band of its torus between the stated v \
                     values of its rings, as the directions of its rings {} and {} along \
                     their coedges are not decided",
                    band.face, scope.identity, band.rings[0], band.rings[1]
                )));
            }
        }
    }
    losses.extend(range_losses(
        ranges,
        scope,
        scope_pieces,
        &scope_findings.split,
        &scope_findings.unjoined_origins,
    ));
}

#[derive(Default)]
struct CageLosses<'a> {
    unheld_content: BTreeMap<subd::Unheld, Vec<&'a str>>,
    shared_bodies: BTreeMap<&'a str, Vec<&'a str>>,
    control_meshes: Vec<String>,
    reduced_cages: Vec<String>,
    fanned_cages: Vec<&'a str>,
    quantized_cages: Vec<&'a str>,
}

fn push_cage_losses(cage_losses: CageLosses<'_>, losses: &mut Vec<LossNote>) {
    losses.extend(RhinoLossCode::WriterSubdControlMesh.listed(
        "writes these T-spline cages as meshes of their control nets, which hold the name, \
         color, and visibility of each body, without their bodies, subdivision rule, edge \
         sharpness, vertex tags, symmetries, secondary grips, and knot intervals",
        cage_losses.control_meshes,
    ));
    losses.extend(RhinoLossCode::WriterSubdControlMesh.listed(
        "writes each control-net face of more than four sides of these cages as a fan of \
         triangles from its first corner",
        cage_losses.fanned_cages,
    ));
    losses.extend(RhinoLossCode::WriterTsplineReduced.listed(
        "writes these T-spline cages as Catmull-Clark ON_SubD objects without their edge knot \
         intervals and user knots; the Catmull-Clark limit surface differs from the T-spline \
         limit surface where knot intervals are unequal, at T-junctions, and at the G1 caps \
         around extraordinary vertices",
        cage_losses.reduced_cages,
    ));
    if !cage_losses.quantized_cages.is_empty() {
        losses.push(RhinoLossCode::MeshVertexPrecisionReduced.note(format!(
            "archive version 50 stores mesh vertices as f32, and the control nets of these \
             cages are written as meshes: {}",
            cage_losses.quantized_cages.join(", ")
        )));
    }
    for (content, cages) in cage_losses.unheld_content {
        losses.extend(RhinoLossCode::WriterSubdContentOmitted.listed(content.reason(), cages));
    }
    for (body, cages) in cage_losses.shared_bodies {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "body {body} is written as separate objects, one for each of its cages and one for \
             its other content: {}",
            cages.join(", ")
        )));
    }
}

struct WriteSummaries {
    splits: Vec<(String, Vec<String>)>,
    parts: Vec<(String, Vec<String>)>,
    omitted: Vec<(String, String)>,
    held: BTreeSet<String>,
    written_carriers: BTreeSet<String>,
    cut_names: Vec<String>,
    tolerant_vertices: Vec<String>,
    deflected: Vec<String>,
    associations: usize,
    withheld_supports: [usize; 3],
}

fn push_final_losses(ir: &CadIr, summary: WriteSummaries, losses: &mut Vec<LossNote>) {
    let geometry = &ir.geometry;
    for (body, pieces) in summary.splits {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "body {body} is written as {} Brep objects, one for each of its shells or of the \
             faces of a region that does not state every shell or face: {}",
            pieces.len(),
            pieces.join(", ")
        )));
    }
    for (id, pieces) in summary.parts {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "{id} is written as {} Brep objects, one for each edge-connected set of its written \
             faces: {}",
            pieces.len(),
            pieces.join(", ")
        )));
    }
    for (id, reason) in summary.omitted {
        losses.push(RhinoLossCode::WriterRecordOmitted.note(format!(
            "{id} is not written, with the records only it uses: {reason}"
        )));
    }
    let unheld = topology_and_pcurve_ids(geometry)
        .filter(|id| !summary.held.contains(*id))
        .collect::<Vec<_>>();
    if !unheld.is_empty() {
        losses.push(RhinoLossCode::WriterRecordOmitted.note(format!(
            "{} topology or pcurve record(s) belong to no Brep or free-vertex body the writer \
             writes and are not written: {}",
            unheld.len(),
            unheld.join(", ")
        )));
    }
    losses.extend(RhinoLossCode::WriterAttributesOmitted.listed(
        "writes these object names up to their first NUL character, which ends a 3DM name",
        summary.cut_names,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these free vertices as points without their tolerance",
        summary.tolerant_vertices,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these polylines as degree-1 NURBS curves without their chordal deflection",
        summary.deflected,
    ));
    let written_carriers = summary
        .written_carriers
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these NURBS carriers without their periodic flag, which 3DM derives from the \
         knot vector",
        periodic_flags_changed(ir, &written_carriers),
    ));
    losses.extend(
        RhinoLossCode::WriterValueOmitted.listed(
            "writes these coedges on the curve of their edge, without the curve of their own",
            (geometry.coedges.iter())
                .filter(|coedge| {
                    coedge.use_curve.is_some() && summary.held.contains(coedge.id.as_str())
                })
                .map(|coedge| coedge.id.as_str()),
        ),
    );
    if summary.associations != 0 {
        losses.push(RhinoLossCode::WriterSourceAssociationOmitted.note(format!(
            "{} source-object association(s) were not written; a 3DM object holds \
             no source-format object identity",
            summary.associations
        )));
    }
    if summary.withheld_supports != [0; 3] {
        let [points, curves, surfaces] = summary.withheld_supports;
        losses.push(RhinoLossCode::WriterSupportGeometryWithheld.note(format!(
            "{points} support point record(s), {curves} support curve record(s) and {surfaces} \
             support surface record(s) were withheld; Rhino cannot encode dependent standalone \
             geometry"
        )));
    }
}

fn prepare_write(
    ir: &CadIr,
    archive_version: RhinoArchiveVersion,
    unjoined: &BTreeSet<&str>,
    ctx: &DecodeContext<'_>,
    schedule: Schedule,
) -> Result<WritePlan, CodecError> {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_lower::solved_form_pcurves::{undrawn_message, with_redrawn_pcurves};

    let mut losses = Vec::new();
    let angular = if ir.tolerances.angular.get() > std::f64::consts::PI {
        losses.extend(RhinoLossCode::WriterValueOmitted.listed(
            "writes the default angular tolerance pi/180 in place of an angular tolerance above \
             pi, which 3DM does not hold",
            ["document angular tolerance"],
        ));
        DEFAULT_ANGULAR_TOLERANCE
    } else {
        ir.tolerances.angular.get()
    };
    let (redrawn, undrawn) =
        with_redrawn_pcurves(EvaluationAdmission::Write(ctx), Cow::Borrowed(ir))?;
    losses.extend(
        undrawn_message("Rhino", &undrawn)
            .map(|message| RhinoLossCode::WriterRecordOmitted.note(message)),
    );
    // A 3DM instance reference places a definition and states nothing inside it.
    let expanded = without_nested_overrides(redrawn.as_ref());
    let ir = expanded.as_ref().unwrap_or(redrawn.as_ref());
    let geometry = &ir.geometry;
    let (breps, splits) = brep_scopes(ir, unjoined, schedule);
    let mut held = BTreeSet::new();
    let mut topology_points = BTreeSet::new();
    let mut topology_curves = BTreeSet::new();
    let mut topology_surfaces = BTreeSet::new();
    for scope in &breps {
        topology_points.extend(scope.points.iter().map(String::as_str));
        topology_curves.extend(scope.curves.iter().map(String::as_str));
        topology_surfaces.extend(scope.surfaces.iter().map(String::as_str));
    }
    let compounds = convert::CompoundIndex::new(ir);
    let components = compounds.components(topology_curves.iter().copied().collect::<Vec<_>>());
    topology_curves.extend(components);
    topology_curves.extend(
        (geometry.coedges.iter())
            .filter_map(|coedge| Some(coedge.use_curve.as_ref()?.curve.as_str())),
    );
    let loop_vertices = (breps.iter())
        .flat_map(|scope| &scope.ir.geometry.loops)
        .flat_map(Loop::vertices)
        .collect::<BTreeSet<_>>();
    topology_points.extend(
        (geometry.vertices.iter())
            .filter(|vertex| loop_vertices.contains(&vertex.id))
            .map(|vertex| vertex.point.as_str()),
    );
    let mut materials = materials::MaterialPlan::prepare(ir)?;
    let mut point_bodies = point_scopes(ir);
    point_bodies.retain(|scope| {
        !scope
            .vertices
            .iter()
            .any(|vertex| materials.binds_point(&vertex.point))
    });
    for scope in &point_bodies {
        held.extend(scope.held.iter().copied());
        topology_points.extend(scope.vertices.iter().map(|vertex| vertex.point.as_str()));
    }
    let in_an_object = |carrier: CarrierRef<'_>| match carrier {
        CarrierRef::Curve(id) => topology_curves.contains(id.as_str()),
        CarrierRef::Surface(id) => topology_surfaces.contains(id.as_str()),
        CarrierRef::Point(id) => topology_points.contains(id.as_str()),
    };
    let used = UsedCarriers::of(geometry, WireCarriers::OfTheBody);
    let loose =
        LooseCarriers::beside_left_out(ctx, geometry, &used, |carrier| !in_an_object(carrier))?;

    let mut product_plan = product::ProductPlan::prepare(ir);
    let mut records = Records {
        file: std::io::Cursor::new(Vec::new()),
        omitted: Vec::new(),
    };
    let mut written_pieces = Vec::new();
    let mut cut_names = Vec::new();
    let mut written_carriers = BTreeSet::new();
    let mut parts = Vec::new();
    let mut brep_styles = Vec::with_capacity(breps.len());
    for scope in &breps {
        let body = &scope.ir.geometry.bodies[0];
        let owner = product_plan.body_owner(body.id.as_str());
        let faces = scope.ir.geometry.faces.iter().collect::<Vec<_>>();
        let (mut style, face_styles) =
            materials.brep_style(&scope.identity, body, owner, &faces)?;
        style.idef_member = product_plan.is_idef_body(body.id.as_str());
        brep_styles.push(BrepStyle {
            style,
            face_styles,
            fallback_name: product_plan.fallback_body_name(body.id.as_str()),
        });
    }
    let brep_inputs = breps.iter().zip(&brep_styles).collect::<Vec<_>>();
    let model = ModelIndex::new_model_only(ir);
    let scope_writes =
        ctx.try_map_ordered_with(schedule, &brep_inputs, |ctx, (scope, brep_style)| {
            scope_write(ctx, &model, &compounds, scope, archive_version, brep_style)
        })?;
    for (scope, write) in breps.iter().zip(scope_writes) {
        let ScopeWrite {
            pieces,
            findings: mut scope_findings,
            ranges,
        } = write;
        records
            .omitted
            .extend(std::mem::take(&mut scope_findings.dropped));
        let mut unjoined_edges = std::collections::BTreeMap::<_, Vec<&str>>::new();
        for (reason, edge) in &scope_findings.unjoined {
            unjoined_edges.entry(*reason).or_default().push(edge);
        }
        for (reason, edges) in unjoined_edges {
            losses.push(RhinoLossCode::WriterEdgeUnjoined.note(format!(
                "{} is written with each use of these edges on its own edge, as {}: {}",
                scope.identity,
                reason.reason(),
                edges.join(", ")
            )));
        }
        if pieces.is_empty() {
            records.omitted.push((
                scope.identity.clone(),
                "each of its faces is left out".to_owned(),
            ));
            continue;
        }
        if pieces.len() > 1 {
            parts.push((
                scope.identity.clone(),
                pieces
                    .iter()
                    .map(|(piece, _)| piece.identity.clone())
                    .collect::<Vec<_>>(),
            ));
        }
        let first_written = written_pieces.len();
        for (piece, built) in pieces {
            let Some((findings, _, bbox)) = records.write_admitted(
                &piece.identity,
                built.map(|(record, findings, misses, bbox)| (record, (findings, misses, bbox))),
            )?
            else {
                continue;
            };
            let body = &piece.ir.geometry.bodies[0];
            let raw_name =
                body_object_name(body, product_plan.fallback_body_name(body.id.as_str()));
            let written = written_name(raw_name);
            product_plan.record_body_object(
                body.id.as_str(),
                object_uuid(&piece.identity),
                bbox,
                written,
            );
            losses.extend(findings);
            if raw_name != written {
                cut_names.push(piece.identity.clone());
            }
            written_pieces.push(piece);
        }
        let scope_pieces = &written_pieces[first_written..];
        if !scope_pieces.is_empty() {
            held.extend(scope.held.iter().map(String::as_str));
        }
        push_scope_losses(scope, scope_pieces, &scope_findings, &ranges, &mut losses);
    }
    for piece in &written_pieces {
        written_carriers.extend(
            piece
                .curves
                .iter()
                .chain(&piece.surfaces)
                .chain(&piece.pcurves)
                .map(String::as_str),
        );
    }
    for point in
        (geometry.points.iter()).filter(|point| loose.contains(CarrierRef::Point(&point.id)))
    {
        let style = materials.object_style(&point.id, None, None);
        let built = point_record(point.position().get(), point.id.as_str(), None, style);
        records.write_record(point.id.as_str(), built)?;
    }
    let mut tolerant_vertices = Vec::new();
    let topology = TopologyRecords::new(&ir.geometry);
    for scope in &point_bodies {
        let body = scope.body;
        let mut style = materials.object_style(
            &body.id,
            product_plan.body_owner(body.id.as_str()),
            body.visible,
        );
        style.idef_member = product_plan.is_idef_body(body.id.as_str());
        let raw_name = body_object_name(body, product_plan.fallback_body_name(body.id.as_str()));
        let name = written_name(raw_name);
        let built = point_group(&topology, scope).and_then(|group| {
            let bbox = product::BBox::from_points(group.points.iter().copied());
            let record = if let [point] = group.points.as_slice() {
                point_record(*point, body.id.as_str(), name, style)?
            } else {
                attributed_object_record_styled(
                    2,
                    POINT_CLOUD_CLASS,
                    ObjectPayload::Direct(&point_cloud_payload(&group.points)?),
                    body.id.as_str(),
                    name,
                    style,
                )?
            };
            Ok((record, (group.tolerant_vertices, bbox)))
        });
        let Some((vertices, bbox)) = records.write_admitted(body.id.as_str(), built)? else {
            continue;
        };
        product_plan.record_body_object(
            body.id.as_str(),
            object_uuid(body.id.as_str()),
            bbox,
            name,
        );
        tolerant_vertices.extend(vertices);
        if raw_name != name {
            cut_names.push(body.id.as_str().to_owned());
        }
    }
    let joined = (geometry.curves.iter())
        .filter(|curve| {
            loose.contains(CarrierRef::Curve(&curve.id)) && compounds.is_joined(curve.id.as_str())
        })
        .collect::<Vec<_>>();
    let nested = compounds.components(joined.iter().map(|curve| curve.id.as_str()));
    let mut pending = joined
        .iter()
        .rev()
        .copied()
        .filter(|curve| !nested.contains(curve.id.as_str()))
        .collect::<Vec<_>>();
    let mut covered = BTreeSet::new();
    let mut pieces = BTreeSet::new();
    while let Some(curve) = pending.pop() {
        let id = curve.id.as_str();
        if !covered.insert(id) {
            continue;
        }
        let style = materials.object_style(&curve.id, None, None);
        match joined_curve_record(ctx, &compounds, curve, style) {
            Ok(record) => {
                records.file.write_all(&record)?;
                written_carriers.insert(id);
                covered.extend(compounds.components([id]));
            }
            Err(error) => {
                if crate::loss::PartError::is_limit(&error) {
                    return Err(error);
                }
                losses.push(RhinoLossCode::WriterCurveSplit.note(format!(
                    "{id} is written as a curve object for each of its pieces: {error}"
                )));
                for piece in compounds.direct_components(id).into_iter().rev() {
                    if compounds.is_joined(piece.id.as_str()) {
                        pending.push(piece);
                    } else {
                        pieces.insert(piece.id.as_str());
                    }
                }
            }
        }
    }
    let mut deflected = Vec::new();
    for curve in geometry.curves.iter().filter(|curve| {
        let id = curve.id.as_str();
        !covered.contains(id)
            && (pieces.contains(id) || loose.contains(CarrierRef::Curve(&curve.id)))
    }) {
        let style = materials.object_style(&curve.id, None, None);
        let built = WritableObjectCurve::try_new(curve)
            .and_then(|writable| writable.payload())
            .and_then(|(class, payload)| {
                attributed_object_record_styled(
                    4,
                    class,
                    ObjectPayload::Direct(&payload),
                    curve.id.as_str(),
                    None,
                    style,
                )
            });
        if !records.write_record(curve.id.as_str(), built)? {
            continue;
        }
        written_carriers.insert(curve.id.as_str());
        if let CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)) = &curve.geometry {
            if polyline
                .chordal_deflection()
                .is_some_and(|value| value.get() > 0.0)
            {
                deflected.push(curve.id.as_str().to_owned());
            }
        }
    }
    for surface in (geometry.surfaces.iter())
        .filter(|surface| loose.contains(CarrierRef::Surface(&surface.id)))
    {
        let style = materials.object_style(&surface.id, None, None);
        let built = WritableFaceSurface::try_new(surface)
            .and_then(WritableFaceSurface::payload)
            .and_then(|(class, payload)| {
                attributed_object_record_styled(
                    8,
                    class,
                    ObjectPayload::Direct(&payload),
                    surface.id.as_str(),
                    None,
                    style,
                )
            });
        if records.write_record(surface.id.as_str(), built)? {
            written_carriers.insert(surface.id.as_str());
        }
    }
    let mut withheld_supports = [0_usize; 3];
    let mut associations = geometry
        .subds
        .iter()
        .filter(|cage| cage.source_object.is_some())
        .count();
    for (carrier, source) in CarrierRef::all(geometry) {
        let (kind, in_a_joint) = match carrier {
            CarrierRef::Point(_) => (0, false),
            CarrierRef::Curve(id) => {
                let id = id.as_str();
                (1, covered.contains(id) || pieces.contains(id))
            }
            CarrierRef::Surface(_) => (2, false),
        };
        if in_an_object(carrier) || loose.contains(carrier) || in_a_joint {
            associations += usize::from(source.is_some());
        } else {
            withheld_supports[kind] += 1;
        }
    }
    let withheld = withheld_display_meshes(ir);
    let mut mesh_vertex_quantized = false;
    let mut mesh_normal_quantized = false;
    for mesh in ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| !withheld.contains(mesh.id.as_str()))
    {
        associations += usize::from(mesh.source_object.is_some());
        let (own_name, own_visible) = match &mesh.of {
            cadmpeg_ir::tessellation::Meshed::Definition { name, visible, .. } => (
                name.as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str),
                *visible,
            ),
            _ => (None, None),
        };
        let written_mesh_name = written_name(own_name);
        let mut style = materials.object_style(
            &mesh.id,
            product_plan.mesh_owner(mesh.id.as_str()),
            own_visible,
        );
        style.idef_member = product_plan.is_idef_mesh(mesh.id.as_str());
        let bbox = product::BBox::from_points(mesh.vertices().iter().map(|point| point.get()));
        let built = check_mesh(mesh).and_then(|admission| {
            let rows = MeshRows::of(mesh, &admission.channels, &admission.vertex_colors);
            let payload = mesh_payload(&rows, archive_version)?;
            Ok((
                attributed_object_record_styled(
                    0x20,
                    MESH_CLASS,
                    ObjectPayload::Nested(&payload),
                    mesh.id.as_str(),
                    written_mesh_name,
                    style,
                )?,
                (
                    admission.omitted,
                    !mesh_vertex_quantized
                        && !archive_version.stores_mesh_vertices_as_f64()
                        && quantizes(&rows.vertices),
                    !mesh_normal_quantized
                        && quantizes_triples(rows.normals.iter().map(|v| [v.x, v.y, v.z])),
                ),
            ))
        });
        let Some((omitted, vertex_q, normal_q)) =
            records.write_admitted(mesh.id.as_str(), built)?
        else {
            continue;
        };
        mesh_vertex_quantized |= vertex_q;
        mesh_normal_quantized |= normal_q;
        product_plan.record_mesh_object(mesh.id.as_str(), object_uuid(mesh.id.as_str()), bbox);
        if own_name != written_mesh_name {
            cut_names.push(mesh.id.as_str().to_owned());
        }
        if matches!(mesh.of, cadmpeg_ir::tessellation::Meshed::Unresolved) {
            losses.push(RhinoLossCode::WriterUnresolvedMesh.note(format!(
                "mesh '{}' was written with an unresolved role",
                mesh.id
            )));
        }
        if !omitted.is_empty() {
            losses.push(RhinoLossCode::WriterMeshDataOmitted.note(format!(
                "mesh {} is written without its {}, which a 3DM mesh does not hold",
                mesh.id,
                omitted.join(", ")
            )));
        }
    }

    let cage_owners = subd::cage_owners(ir);
    let mut cage_losses = CageLosses::default();
    for surface in &geometry.subds {
        let owner = cage_owners.get(surface.id.as_str());
        let body = owner.map(|owner| owner.body);
        let identity = match owner {
            Some(owner) if !owner.shared => owner.body.id.as_str(),
            _ => surface.id.as_str(),
        };
        let raw_name = body.and_then(|body| {
            body_object_name(body, product_plan.fallback_body_name(body.id.as_str()))
        });
        let name = written_name(raw_name);
        let named = match owner {
            Some(owner) => format!("cage {} of body {}", surface.id, owner.body.id),
            None => surface.id.as_str().to_owned(),
        };
        let style = if let Some(body) = body {
            let body_id = body.id.as_str();
            let mut style =
                materials.object_style(&body.id, product_plan.body_owner(body_id), body.visible);
            style.idef_member = product_plan.is_idef_body(body_id);
            style
        } else {
            materials::ObjectStyle::default()
        };
        let built = cage_record(surface, body, identity, name, style, archive_version);
        let Some(written) = records.write_admitted(&named, built)? else {
            continue;
        };
        if raw_name != name {
            cut_names.push(identity.to_owned());
        }
        if let Some(owner) = owner {
            product_plan.record_body_object(
                owner.body.id.as_str(),
                object_uuid(identity),
                written.bbox,
                name,
            );
        }
        if written.fanned {
            cage_losses.fanned_cages.push(surface.id.as_str());
        }
        if written.quantized {
            cage_losses.quantized_cages.push(surface.id.as_str());
        }
        for content in written.unheld {
            cage_losses
                .unheld_content
                .entry(content)
                .or_default()
                .push(surface.id.as_str());
        }
        if written.form == subd::CageForm::ControlMesh {
            cage_losses.control_meshes.push(named);
            continue;
        }
        if surface.scheme == cadmpeg_ir::SubdScheme::TSpline {
            cage_losses.reduced_cages.push(named);
        }
        let Some(owner) = owner else {
            continue;
        };
        held.extend([owner.body.id.as_str(), owner.region, owner.shell]);
        if owner.shared {
            cage_losses
                .shared_bodies
                .entry(owner.body.id.as_str())
                .or_default()
                .push(surface.id.as_str());
        }
    }
    if mesh_vertex_quantized {
        losses.push(RhinoLossCode::MeshVertexPrecisionReduced.note(
            "archive version 50 stores standalone mesh vertices as f32; \
             rhino:archive-60, rhino:archive-70, and rhino:archive-80 store them as f64 \
             and would not charge this",
        ));
    }
    if mesh_normal_quantized {
        losses.push(RhinoLossCode::MeshNormalPrecisionReduced.note(
            "3DM mesh normals are stored as f32; every rhino write target charges this, \
             so no other target avoids it",
        ));
    }
    push_cage_losses(cage_losses, &mut losses);

    let (instance_definitions, notes) = product_plan.emit_references_and_definitions(
        ir,
        archive_version,
        &mut materials,
        &mut records,
    )?;
    let material_records = materials.encode_records(archive_version)?;
    losses.extend(materials.into_losses(ir));
    losses.extend(product_plan.into_losses());

    push_final_losses(
        ir,
        WriteSummaries {
            splits,
            parts,
            omitted: records.omitted,
            held: held.into_iter().map(str::to_owned).collect(),
            written_carriers: written_carriers.into_iter().map(str::to_owned).collect(),
            cut_names,
            tolerant_vertices,
            deflected,
            associations,
            withheld_supports,
        },
        &mut losses,
    );
    Ok(WritePlan {
        materials: material_records,
        instance_definitions,
        records: records.file,
        angular,
        notes,
        losses,
    })
}

struct CageRecord {
    bbox: product::BBox,
    form: subd::CageForm,
    unheld: Vec<subd::Unheld>,
    fanned: bool,
    quantized: bool,
}

fn cage_record(
    surface: &cadmpeg_ir::subd::SubdSurface,
    body: Option<&cadmpeg_ir::topology::Body>,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
    archive_version: RhinoArchiveVersion,
) -> Result<(Vec<u8>, CageRecord), CodecError> {
    let form = subd::cage_form(surface.scheme, &surface.cage, archive_version)?;
    let transform = body.and_then(|body| body.transform);
    let cage = subd::placed(&surface.cage, transform)?;
    let bbox =
        product::BBox::from_points(cage.vertices().iter().map(|vertex| vertex.point().get()));
    let reflection = subd::reflection(&surface.cage, transform, archive_version);
    let attributes = object_attributes_payload_styled(identity, name, style)?;
    let unheld = match form {
        subd::CageForm::ControlMesh => Vec::new(),
        subd::CageForm::Subd | subd::CageForm::MeshProxy => subd::unheld(
            &surface.cage,
            surface.scheme,
            reflection.is_some(),
            archive_version,
        ),
    };
    if form == subd::CageForm::Subd {
        let payload = subd::payload(&cage, reflection, archive_version)?;
        let record = framed_object_record(
            subd::SUBD_OBJECT_TYPE,
            subd::SUBD_CLASS,
            &payload.body,
            Some(&payload.direct),
            &[],
            Some(attributes),
        )?;
        return Ok((
            record,
            CageRecord {
                bbox,
                form,
                unheld,
                fanned: false,
                quantized: false,
            },
        ));
    }
    let mesh = subd::control_mesh(&cage)?;
    let proxied = form == subd::CageForm::MeshProxy;
    let userdata = if proxied {
        subd::mesh_proxy(&subd::payload(&cage, None, archive_version)?, &mesh)?
    } else {
        Vec::new()
    };
    let rows = MeshRows {
        vertices: mesh.vertices,
        faces: mesh.faces,
        normals: Vec::new(),
        channels: [&[]; 4],
    };
    let payload = mesh_payload(&rows, archive_version)?;
    let record = framed_object_record(
        0x20,
        MESH_CLASS,
        &payload.body,
        Some(&payload.direct),
        &userdata,
        Some(attributes),
    )?;
    Ok((
        record,
        CageRecord {
            bbox,
            form,
            unheld,
            fanned: !proxied && mesh.fanned,
            quantized: !proxied
                && !archive_version.stores_mesh_vertices_as_f64()
                && quantizes(&rows.vertices),
        },
    ))
}

fn periodic_flags_changed(ir: &CadIr, written: &BTreeSet<&str>) -> Vec<String> {
    use cadmpeg_ir::geometry::{
        pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
        SurfaceGeometry,
    };

    fn changed(knots: &[f64], degree: u32, count: usize, periodic: bool) -> bool {
        usize::try_from(degree).is_ok_and(|degree| {
            knots.len() > 2
                && crate::surfaces::periodic_knots(&knots[1..knots.len() - 1], degree + 1, count)
                    != periodic
        })
    }
    let geometry = &ir.geometry;
    let curves = geometry
        .curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))
                if changed(
                    nurbs.knots(),
                    nurbs.degree(),
                    nurbs.pole_count(),
                    nurbs.periodic(),
                ) =>
            {
                Some(curve.id.as_str())
            }
            _ => None,
        });
    let surfaces = geometry
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
                if changed(
                    nurbs.u_knots(),
                    nurbs.u_degree(),
                    nurbs.u_count(),
                    nurbs.u_periodic(),
                ) || changed(
                    nurbs.v_knots(),
                    nurbs.v_degree(),
                    nurbs.v_count(),
                    nurbs.v_periodic(),
                ) =>
            {
                Some(surface.id.as_str())
            }
            _ => None,
        });
    let pcurves = geometry
        .pcurves
        .iter()
        .filter_map(|pcurve| match &pcurve.geometry {
            PcurveGeometry::Nurbs { nurbs } => nurbs
                .lift(|point| cadmpeg_ir::math::Point3::new(point.u, point.v, 0.0))
                .ok()
                .filter(|nurbs| {
                    changed(
                        nurbs.knots(),
                        nurbs.degree(),
                        nurbs.pole_count(),
                        nurbs.periodic(),
                    )
                })
                .map(|_| pcurve.id.as_str()),
            _ => None,
        });
    curves
        .chain(surfaces)
        .chain(pcurves)
        .filter(|id| written.contains(id))
        .map(str::to_owned)
        .collect()
}

fn omitted_native_records(namespace: &cadmpeg_ir::NativeNamespace) -> Vec<String> {
    let arenas = namespace.arenas();
    let generated_comment = arenas.get("opaque_records").is_some_and(|records| {
        records.iter().any(|record| {
            record.id() == "rhino:source:opaque#comment"
                && record.fields().is_ok_and(|fields| {
                    fields.get("typecode").and_then(serde_json::Value::as_str) == Some("0x00000001")
                        && fields.get("data").and_then(serde_json::Value::as_str)
                            == Some("AQAAAAcAAAAAAAAAY2FkbXBlZw==")
                })
        })
    });
    let one_layer = arenas
        .get("layers")
        .is_some_and(|records| records.len() == 1);
    let regenerated = |arena: &str, record: &cadmpeg_ir::NativeRecord| match arena {
        "byte_spans" | "document_settings" => true,
        "opaque_records" => {
            generated_comment
                && matches!(
                    record
                        .field("typecode")
                        .as_ref()
                        .and_then(serde_json::Value::as_str),
                    Some("0x00000001" | "0xa0000026" | "0x20008031" | "0x20008050")
                )
        }
        "layers" => one_layer && crate::presentation::is_default_native_layer(record),
        "object_presentation" => crate::presentation::is_default_native_presentation(record),
        "unknowns" => record
            .field("links")
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .is_some_and(|links| {
                !links.is_empty()
                    && links.iter().all(|link| {
                        link.as_str().is_some_and(|link| {
                            [
                                "rhino:object:body#",
                                "rhino:object:curve#",
                                "rhino:object:point#",
                                "rhino:object:surface#",
                                "rhino:object:tessellation#",
                            ]
                            .iter()
                            .any(|prefix| link.starts_with(prefix))
                        })
                    })
            }),
        _ => false,
    };
    arenas
        .iter()
        .flat_map(|(arena, records)| {
            records
                .iter()
                .filter(|record| !regenerated(arena.as_str(), record))
                .map(|record| record.id().to_owned())
        })
        .collect()
}

fn brep_bbox(model: &WritableModel<'_>) -> product::BBox {
    let vertices = model.vertices.iter().map(|vertex| vertex.point);
    let curves = model.edges.iter().filter_map(|edge| match edge.curve {
        WritableEdgeCurve::Nurbs(nurbs) => Some(nurbs.control_points()),
        WritableEdgeCurve::Line(_) => None,
    });
    let surfaces = model.surfaces.iter().filter_map(|surface| match surface {
        WritableFaceSurface::Nurbs { surface: nurbs, .. } => Some(nurbs.poles()),
        WritableFaceSurface::Plane { .. } => None,
    });
    product::BBox::from_points(
        vertices
            .chain(curves.flatten().map(cadmpeg_ir::scalar::FinitePoint3::get))
            .chain(
                surfaces
                    .flatten()
                    .map(cadmpeg_ir::scalar::FinitePoint3::get),
            ),
    )
}

fn brep_payload(
    ctx: &DecodeContext<'_>,
    model: &WritableModel<'_>,
    bbox: product::BBox,
    archive_version: RhinoArchiveVersion,
    face_styles: &HashMap<String, materials::FaceStyle>,
    unset_face_colors: &mut Vec<String>,
) -> Result<NestedPayload, CodecError> {
    use cadmpeg_ir::topology::{BodyKind, Sense};

    let version = if archive_version.uses_extended_brep_layout() {
        0x33
    } else {
        0x32
    };
    let mut payload = vec![version];
    let mut direct = vec![version];
    payload.extend(polymorphic_array(
        model.coedges.iter().map(|coedge| &coedge.c2),
    )?);
    let c3 = model
        .edges
        .iter()
        .map(|edge| brep_c3_curve(model, edge))
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(polymorphic_array(c3.iter())?);
    let surfaces = model
        .surfaces
        .iter()
        .map(|surface| surface.payload())
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(polymorphic_array(surfaces.iter())?);
    let mut incidents = vec![Vec::new(); model.vertices.len()];
    for (position, edge) in model.edges.iter().enumerate() {
        for endpoint in [edge.start, edge.end] {
            if let Some(list) = incidents.get_mut(endpoint) {
                list.push(position);
            }
        }
    }
    let vertices = model
        .vertices
        .iter()
        .enumerate()
        .map(|(index, vertex)| {
            let incident = wire_indexes(incidents[index].iter().copied())?;
            let mut record = wire_index(index)?.to_le_bytes().to_vec();
            for value in [vertex.point.x, vertex.point.y, vertex.point.z] {
                record.extend(value.to_le_bytes());
            }
            record.extend(indexes(&incident)?);
            record.extend(
                vertex
                    .tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)
                    .to_le_bytes(),
            );
            Ok(record)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(raw_array(&vertices)?);
    let edges = model
        .edges
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            let index = wire_index(index)?;
            let mut record = index.to_le_bytes().to_vec();
            record.extend(index.to_le_bytes());
            record.extend(0_i32.to_le_bytes());
            record.extend(
                edge.domain
                    .into_iter()
                    .flat_map(|value| value.get().to_le_bytes()),
            );
            record.extend(wire_index(edge.start)?.to_le_bytes());
            record.extend(wire_index(edge.end)?.to_le_bytes());
            record.extend(indexes(&wire_indexes(edge.uses.iter().copied())?)?);
            record.extend(
                edge.source
                    .tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)
                    .to_le_bytes(),
            );
            record.extend(
                edge.domain
                    .into_iter()
                    .flat_map(|value| value.get().to_le_bytes()),
            );
            Ok(record)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(raw_array(&edges)?);
    let trims = model
        .coedges
        .iter()
        .enumerate()
        .map(|(index, coedge)| {
            let (from, to) = model.endpoints(index);
            let (edge_index, trim_type) = match coedge.edge {
                TrimEdge::Edge(position) => {
                    let edge = &model.edges[position];
                    let same_loop = edge.uses.len() == 2
                        && model.coedges[edge.uses[0]].owner_loop
                            == model.coedges[edge.uses[1]].owner_loop;
                    (
                        wire_index(position)?,
                        brep_trim_type(edge.uses.len(), same_loop),
                    )
                }
                TrimEdge::Singular(_) => (-1, SINGULAR_TRIM_TYPE),
            };
            let index = wire_index(index)?;
            let mut record = index.to_le_bytes().to_vec();
            record.extend(index.to_le_bytes());
            record.extend(coedge.domain.into_iter().flat_map(f64::to_le_bytes));
            record.extend(edge_index.to_le_bytes());
            record.extend(wire_index(from)?.to_le_bytes());
            record.extend(wire_index(to)?.to_le_bytes());
            record.extend(i32::from(coedge.reversed).to_le_bytes());
            record.extend(trim_type.to_le_bytes());
            record.extend(coedge.iso.to_le_bytes());
            record.extend(wire_index(coedge.owner_loop)?.to_le_bytes());
            record.extend(
                [coedge.fit_tolerance, 0.0_f64]
                    .into_iter()
                    .flat_map(f64::to_le_bytes),
            );
            record.extend(coedge.domain.into_iter().flat_map(f64::to_le_bytes));
            record.push(0);
            record.extend([0_u8; 31]);
            record.extend([0.0_f64, 0.0].into_iter().flat_map(f64::to_le_bytes));
            Ok(record)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(raw_array(&trims)?);
    let loops = model
        .loops
        .iter()
        .enumerate()
        .map(|(index, loop_)| {
            let mut record = wire_index(index)?.to_le_bytes().to_vec();
            record.extend(indexes(&wire_indexes(loop_.coedges.iter().copied())?)?);
            record.extend(brep_loop_type(loop_.role).to_le_bytes());
            record.extend(wire_index(loop_.face)?.to_le_bytes());
            Ok(record)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(raw_array(&loops)?);
    let faces = model
        .faces
        .iter()
        .enumerate()
        .map(|(index, face)| {
            let material_channel = face_styles
                .get(face.source.id.as_str())
                .map_or(0, |style| style.material_channel);
            let mut record = wire_index(index)?.to_le_bytes().to_vec();
            record.extend(indexes(&wire_indexes(face.loops.iter().copied())?)?);
            record.extend(wire_index(face.surface)?.to_le_bytes());
            record.extend(i32::from(face.source.sense == Sense::Reversed).to_le_bytes());
            record.extend(material_channel.to_le_bytes());
            Ok(record)
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    payload.extend(face_array(
        &faces,
        &model
            .faces
            .iter()
            .map(|face| face.source)
            .collect::<Vec<_>>(),
        face_styles,
        archive_version,
        unset_face_colors,
    )?);
    let corners = bbox.to_array();
    for value in corners {
        let bytes = value.to_le_bytes();
        payload.extend(bytes);
        direct.extend(bytes);
    }
    let mesh_presence = ctx.alloc_filled(model.faces.len(), 0_u8, "Rhino Brep mesh presence")?;
    payload.extend(crc_chunk(0x4000_8000, &mesh_presence)?);
    payload.extend(crc_chunk(0x4000_8000, &mesh_presence)?);
    let polyhedral = model
        .surfaces
        .iter()
        .all(|surface| matches!(surface, WritableFaceSurface::Plane { .. }))
        && model
            .edges
            .iter()
            .all(|edge| matches!(edge.curve, WritableEdgeCurve::Line(_)));
    let solid = if model.body.kind == BodyKind::Solid
        && polyhedral
        && model.edges.iter().all(|edge| edge.uses.len() == 2)
    {
        planar_solid_orientation(model)
    } else {
        0
    }
    .to_le_bytes();
    payload.extend(solid);
    direct.extend(solid);
    if archive_version.uses_extended_brep_layout() {
        payload.extend(empty_region_wrapper()?);
    }
    Ok(NestedPayload {
        body: payload,
        direct,
    })
}

const SINGULAR_TRIM_TYPE: i32 = 4;

fn brep_trim_type(edge_use_count: usize, two_uses_in_one_loop: bool) -> i32 {
    if edge_use_count == 1 {
        1
    } else if two_uses_in_one_loop {
        3
    } else {
        2
    }
}

fn brep_loop_type(role: self::model::ResolvedLoopRole) -> i32 {
    match role {
        self::model::ResolvedLoopRole::Outer => 1,
        self::model::ResolvedLoopRole::Inner => 2,
    }
}

fn planar_solid_orientation(model: &WritableModel<'_>) -> i32 {
    let Some(reference) = model.vertices.first().map(|vertex| vertex.point) else {
        return 0;
    };
    let scale = model
        .vertices
        .iter()
        .map(|vertex| {
            let delta = vertex.point.vector_from(reference);
            delta.x.abs().max(delta.y.abs()).max(delta.z.abs())
        })
        .fold(0.0, f64::max);
    if !scale.is_finite() || scale == 0.0 {
        return 0;
    }
    let local = |point: cadmpeg_ir::math::Point3| {
        let delta = point.vector_from(reference);
        cadmpeg_ir::math::Point3::new(delta.x / scale, delta.y / scale, delta.z / scale)
    };
    let mut volume = ShellVolume::default();
    for face in &model.faces {
        let rings = face
            .loops
            .iter()
            .map(|loop_| {
                let mut ring = model.loops[*loop_]
                    .coedges
                    .iter()
                    .map(|coedge| local(model.vertices[model.endpoints(*coedge).0].point))
                    .collect::<Vec<_>>();
                if face.source.sense == cadmpeg_ir::topology::Sense::Reversed {
                    ring.reverse();
                }
                ring
            })
            .collect::<Vec<_>>();
        if volume.add_face(&rings, None).is_none() {
            return 0;
        }
    }
    match volume.signed() {
        Some(signed) if signed > 0.0 => 1,
        Some(_) => 2,
        None => 0,
    }
}

fn close_point(
    left: cadmpeg_ir::math::Point3,
    right: cadmpeg_ir::math::Point3,
    tolerance: f64,
) -> bool {
    left.distance(right) <= tolerance
}

fn per_axis_close(
    left: cadmpeg_ir::math::Point3,
    right: cadmpeg_ir::math::Point3,
    tolerance: f64,
) -> bool {
    (left.x - right.x).abs() <= tolerance
        && (left.y - right.y).abs() <= tolerance
        && (left.z - right.z).abs() <= tolerance
}

fn brep_c3_curve(
    model: &WritableModel<'_>,
    edge: &WritableEdge<'_>,
) -> Result<([u8; 16], Vec<u8>), CodecError> {
    Ok(match edge.curve {
        WritableEdgeCurve::Line(_) => {
            let from = model.vertices[edge.start].point;
            let to = model.vertices[edge.end].point;
            (
                LINE_CLASS,
                bounded_line_payload(
                    [from.x, from.y, from.z],
                    [to.x, to.y, to.z],
                    FiniteReal::raw_array(edge.domain),
                    3,
                )?,
            )
        }
        WritableEdgeCurve::Nurbs(nurbs) => (NURBS_CURVE_CLASS, nurbs_curve_payload(nurbs)?),
    })
}

fn generated_projected_brep_c2_curve(
    vertices: &[WritableVertex<'_>],
    edge: &WritableEdge<'_>,
    reversed: bool,
    origin: cadmpeg_ir::math::Point3,
    normal: cadmpeg_ir::math::Vector3,
    u_axis: cadmpeg_ir::math::Vector3,
    tolerance: f64,
) -> Result<([u8; 16], Vec<u8>), CodecError> {
    let off_plane = |point: cadmpeg_ir::math::Point3| {
        let distance = point.vector_from(origin).dot(normal).abs();
        if !distance.is_finite() || distance > tolerance {
            Err(CodecError::NotImplemented(format!(
                "edge curve {} leaves its planar face by {distance}, exceeding tolerance {tolerance}",
                edge.curve_id
            )))
        } else {
            Ok(())
        }
    };
    Ok(match edge.curve {
        WritableEdgeCurve::Line(_) => {
            let (from, to) = if reversed {
                (edge.end, edge.start)
            } else {
                (edge.start, edge.end)
            };
            let from = vertices[from].point;
            let to = vertices[to].point;
            off_plane(from)?;
            off_plane(to)?;
            (
                LINE_CLASS,
                bounded_line_payload(
                    plane_uv(from, origin, normal, u_axis),
                    plane_uv(to, origin, normal, u_axis),
                    FiniteReal::raw_array(edge.domain),
                    2,
                )?,
            )
        }
        WritableEdgeCurve::Nurbs(nurbs) => {
            let mut projected = nurbs.clone();
            projected
                .try_map_control_points(|_, point| {
                    let mut point = point.get();
                    let distance = point.vector_from(origin).dot(normal).abs();
                    if !distance.is_finite() || distance > tolerance {
                        return Err(cadmpeg_ir::geometry::nurbs::NurbsError::Structure(format!(
                            "edge curve {} leaves its planar face by {distance}, exceeding tolerance {tolerance}",
                            edge.curve_id
                        )));
                    }
                    let uv = plane_uv(point, origin, normal, u_axis);
                    point = cadmpeg_ir::math::Point3::new(uv[0], uv[1], 0.0);
                    cadmpeg_ir::scalar::FinitePoint3::new(point).ok_or_else(|| {
                        cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                            "control_points contains a non-finite point".into(),
                        )
                    })
                })
                .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
            if reversed {
                let [start, end] = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                    projected.degree(),
                    projected.knots(),
                    projected.pole_count(),
                )
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "curve {} has no active knot domain",
                        edge.curve_id
                    ))
                })?;
                let sum = start + end;
                projected.reverse_parameterization();
                projected
                    .edit_knots(|knots| {
                        for knot in knots {
                            *knot += sum;
                        }
                    })
                    .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
                canonicalize_native_curve_knots(&mut projected, edge.curve_id)?;
            }
            (
                NURBS_CURVE_CLASS,
                nurbs_curve_payload_dimension(&projected, 2)?,
            )
        }
    })
}

fn canonicalize_native_curve_knots(
    curve: &mut cadmpeg_ir::geometry::nurbs::NurbsCurve,
    id: &str,
) -> Result<(), CodecError> {
    let order = usize::try_from(curve.degree())
        .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))?
        + 1;
    let count = curve.control_points().len();
    let stored = curve.knots()[1..curve.knots().len() - 1].to_vec();
    let reconstructed = crate::surfaces::reconstruct_knots(&stored, order, count)
        .map_err(|error| CodecError::NotImplemented(format!("curve {id}: {error}")))?;
    curve
        .edit_knots(|knots| knots.copy_from_slice(&reconstructed))
        .map_err(|error| CodecError::NotImplemented(format!("curve {id}: {error}")))?;
    Ok(())
}

fn admit_pcurve<'a>(
    edge_domain: Option<[f64; 2]>,
    use_: &cadmpeg_ir::topology::PcurveUse,
    pcurve: &'a cadmpeg_ir::geometry::pcurve::Pcurve,
    reversed: bool,
) -> Result<WritablePcurve<'a>, CodecError> {
    let unsupported =
        |what: &str| CodecError::NotImplemented(format!("pcurve {} {what}", pcurve.id.as_str()));
    if pcurve.native_tail_flags().is_some() {
        return Err(unsupported("has tail flags"));
    }
    let mut domain = convert::use_interval(use_, pcurve, edge_domain)
        .map_err(|_| unsupported("states no parameter interval"))?;
    if domain[0] > domain[1] {
        domain = [domain[1], domain[0]];
    }
    if domain[0].partial_cmp(&domain[1]) != Some(std::cmp::Ordering::Less) {
        return Err(unsupported("has an empty or decreasing parameter interval"));
    }
    let (payload, domain_extent_points) = match &pcurve.geometry {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) => {
            let origin = line.origin().as_raw();
            let direction = line.direction().as_raw();
            let from = [
                origin.u + direction.u * domain[0],
                origin.v + direction.v * domain[0],
                0.0,
            ];
            let to = [
                origin.u + direction.u * domain[1],
                origin.v + direction.v * domain[1],
                0.0,
            ];
            let (from, to) = if reversed { (to, from) } else { (from, to) };
            (
                (LINE_CLASS, bounded_line_payload(from, to, domain, 2)?),
                vec![
                    cadmpeg_ir::math::Point2::new(from[0], from[1]),
                    cadmpeg_ir::math::Point2::new(to[0], to[1]),
                ],
            )
        }
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => {
            let mut curve = nurbs
                .lift(|point| cadmpeg_ir::math::Point3::new(point.u, point.v, 0.0))
                .map_err(|error| {
                    CodecError::NotImplemented(format!("pcurve {}: {error}", pcurve.id.as_str()))
                })?;
            check_nurbs_curve(pcurve.id.as_str(), &curve)?;
            let knot_domain = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
                curve.degree(),
                curve.knots(),
                curve.pole_count(),
            );
            let Some(kd) = knot_domain.filter(|_| !curve.periodic()) else {
                return Err(unsupported(
                    "is not a nonperiodic NURBS curve over its whole knot domain",
                ));
            };
            let slack =
                cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING * (kd[1] - kd[0]).max(1.0);
            if (domain[0] - kd[0]).abs() > slack || (domain[1] - kd[1]).abs() > slack {
                return Err(unsupported(
                    "is not a nonperiodic NURBS curve over its whole knot domain",
                ));
            }
            domain = kd;
            if reversed {
                let [Some(start), Some(end)] = domain.map(FiniteReal::new) else {
                    return Err(unsupported("has a non-finite parameter interval"));
                };
                curve
                    .reverse_parameterization_in_range(start, end)
                    .ok_or_else(|| unsupported("cannot be reversed over its knot domain"))?;
            }
            (
                (NURBS_CURVE_CLASS, nurbs_curve_payload_dimension(&curve, 2)?),
                nurbs.pole_rows().raw_points(),
            )
        }
        _ => {
            return Err(unsupported(
                "geometry is not writable as Rhino Brep trim geometry",
            ));
        }
    };
    Ok(WritablePcurve {
        source: pcurve,
        payload,
        domain_extent_points,
        domain,
        reversed,
    })
}

fn singular_trim_iso(surface: WritableFaceSurface<'_>, pcurve: &WritablePcurve<'_>) -> i32 {
    let WritableFaceSurface::Nurbs { surface, .. } = surface else {
        return 0;
    };
    let Some((u, v)) = convert::nurbs_surface_domain(surface) else {
        return 0;
    };
    let points = &pcurve.domain_extent_points;
    let on = |lane: fn(&cadmpeg_ir::math::Point2) -> f64, domain: [f64; 2], side: usize| {
        let slack = EPS_WRITE_DEGENERATE * (domain[1] - domain[0]);
        points
            .iter()
            .all(|point| (lane(point) - domain[side]).abs() <= slack)
    };
    let u_of = |point: &cadmpeg_ir::math::Point2| point.u;
    let v_of = |point: &cadmpeg_ir::math::Point2| point.v;
    if on(u_of, u, 0) {
        3
    } else if on(v_of, v, 0) {
        4
    } else if on(u_of, u, 1) {
        5
    } else if on(v_of, v, 1) {
        6
    } else {
        0
    }
}

fn plane_uv(
    point: cadmpeg_ir::math::Point3,
    origin: cadmpeg_ir::math::Point3,
    normal: cadmpeg_ir::math::Vector3,
    u_axis: cadmpeg_ir::math::Vector3,
) -> [f64; 3] {
    let [u, v] = crate::surfaces::plane_parameters(point, origin, normal, u_axis);
    [u, v, 0.0]
}

fn bounded_line_payload(
    from: [f64; 3],
    to: [f64; 3],
    domain: [f64; 2],
    dimension: i32,
) -> Result<Vec<u8>, CodecError> {
    let mut payload = vec![0x10];
    for value in from.into_iter().chain(to) {
        payload.extend(
            computed(value, "line endpoint coordinate")?
                .get()
                .to_le_bytes(),
        );
    }
    for value in domain {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(dimension.to_le_bytes());
    Ok(payload)
}

fn computed(value: f64, field: &str) -> Result<FiniteReal, CodecError> {
    FiniteReal::new(value).ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "Rhino writer computed the non-finite {field} {value}, which 3DM cannot state"
        ))
    })
}

fn native_count_limit(limit: u64, count: u64) -> CodecError {
    CodecError::NotImplemented(format!(
        "Rhino native count {count} exceeds the format limit {limit}"
    ))
}

fn checked_native_len<T: TryFrom<usize>>(len: usize, max: u64) -> Result<T, CodecError> {
    T::try_from(len).map_err(|_| native_count_limit(max, cadmpeg_core::decode::u64_from_index(len)))
}

fn checked_i32_len(len: usize) -> Result<i32, CodecError> {
    checked_native_len(len, 2_147_483_647)
}

fn checked_u32_len(len: usize) -> Result<u32, CodecError> {
    checked_native_len(len, u64::from(u32::MAX))
}

fn polymorphic_array<'a>(
    children: impl ExactSizeIterator<Item = &'a ([u8; 16], Vec<u8>)>,
) -> Result<Vec<u8>, CodecError> {
    let mut body = vec![0x10];
    body.extend(checked_i32_len(children.len())?.to_le_bytes());
    let mut direct = body.clone();
    for (class, payload) in children {
        body.extend(1_i32.to_le_bytes());
        direct.extend(1_i32.to_le_bytes());
        body.extend(class_wrapper(*class, payload)?);
    }
    crc_chunk_with_direct(0x4000_8000, &body, &direct)
}

fn raw_array(records: &[Vec<u8>]) -> Result<Vec<u8>, CodecError> {
    let mut body = vec![0x10];
    body.extend(checked_i32_len(records.len())?.to_le_bytes());
    body.extend(records.concat());
    crc_chunk(0x4000_8000, &body)
}

fn face_array(
    records: &[Vec<u8>],
    faces: &[&cadmpeg_ir::topology::Face],
    face_styles: &HashMap<String, materials::FaceStyle>,
    archive_version: RhinoArchiveVersion,
    unset_face_colors: &mut Vec<String>,
) -> Result<Vec<u8>, CodecError> {
    let version_two = archive_version.uses_face_array_v2();
    let minor = if version_two { 2 } else { 1 };
    let mut body = vec![0x10 | minor];
    body.extend(checked_i32_len(records.len())?.to_le_bytes());
    body.extend(records.concat());
    for face in faces {
        body.extend(&Sha256::digest(face.id.as_str().as_bytes())[..16]);
    }
    if version_two {
        if let Some(colors) = materials::encode_face_colors(faces, face_styles) {
            body.push(1);
            body.extend(colors.bytes);
            unset_face_colors.extend(colors.unset_collisions);
        } else {
            body.push(0);
        }
    }
    crc_chunk(0x4000_8000, &body)
}

fn empty_region_wrapper() -> Result<Vec<u8>, CodecError> {
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(1_i32.to_le_bytes());
    body.push(0);
    crc_chunk(0x4000_8000, &body)
}

fn wire_index(position: usize) -> Result<i32, CodecError> {
    native_i32_count(
        position,
        "Brep record index exceeds the native index range".into(),
    )
}

fn native_i32_count(value: usize, message: String) -> Result<i32, CodecError> {
    i32::try_from(value).map_err(|_| CodecError::NotImplemented(message))
}

fn archive_body_len(value: u64) -> Result<i64, CodecError> {
    i64::try_from(value)
        .map_err(|_| CodecError::NotImplemented("3DM object table size overflow".into()))
}

fn archive_final_size(position: u64) -> Result<u64, CodecError> {
    position
        .checked_add(20)
        .ok_or_else(|| CodecError::NotImplemented("3DM output size overflow".into()))
}

fn wire_indexes(positions: impl IntoIterator<Item = usize>) -> Result<Vec<i32>, CodecError> {
    positions.into_iter().map(wire_index).collect()
}

fn indexes(values: &[i32]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = wire_index(values.len())?.to_le_bytes().to_vec();
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    Ok(bytes)
}

fn class_wrapper(class_uuid: [u8; 16], payload: &[u8]) -> Result<Vec<u8>, CodecError> {
    class_wrapper_parts(class_uuid, payload, None, &[])
}

struct MeshAdmission {
    channels: BTreeSet<String>,
    vertex_colors: Vec<u8>,
    omitted: Vec<String>,
}

fn check_mesh(mesh: &cadmpeg_ir::tessellation::Tessellation) -> Result<MeshAdmission, CodecError> {
    let vertex_count = mesh.vertices().len();
    if vertex_count == 0
        || vertex_count > crate::mesh::MAX_MESH_COUNT
        || mesh.triangles().len() > crate::mesh::MAX_MESH_COUNT
    {
        return Err(CodecError::NotImplemented(format!(
            "mesh {} counts are outside Rhino's native range",
            mesh.id
        )));
    }
    if mesh.vertices().iter().any(|p| {
        cadmpeg_core::convert::f32_from_f64(p.x).is_none()
            || cadmpeg_core::convert::f32_from_f64(p.y).is_none()
            || cadmpeg_core::convert::f32_from_f64(p.z).is_none()
    }) || mesh.vertex_normals().iter().any(|n| {
        cadmpeg_core::convert::f32_from_f64(n.x).is_none()
            || cadmpeg_core::convert::f32_from_f64(n.y).is_none()
            || cadmpeg_core::convert::f32_from_f64(n.z).is_none()
    }) {
        return Err(CodecError::NotImplemented(format!(
            "mesh {} values exceed Rhino's native finite range",
            mesh.id
        )));
    }
    let mut channels = BTreeSet::new();
    let mut unheld_channels = Vec::new();
    for channel in mesh.channels() {
        let expected = match channel.kind() {
            CHANNEL_UV => Some(8),
            CHANNEL_COLOR => Some(4),
            CHANNEL_SURFACE_PARAMETERS | CHANNEL_CURVATURE => Some(16),
            _ => None,
        };
        let admitted = expected.is_some_and(|expected| {
            channel.flags().is_none()
                && channel.item_size() == expected
                && usize::try_from(channel.count()).is_ok_and(|count| count == vertex_count)
                && channels.insert(channel.kind().to_owned())
        });
        if !admitted {
            unheld_channels.push(format!("channel {}", channel.kind()));
        }
    }
    let mut vertex_colors = Vec::new();
    if let Some(colors) = mesh.colors() {
        let usable = colors.addressing == cadmpeg_ir::tessellation::ColorAddressing::Vertex
            && colors.values.len() == vertex_count
            && !channels.contains(CHANNEL_COLOR);
        if usable {
            vertex_colors.reserve(colors.values.len() * 4);
            for color in &colors.values {
                vertex_colors.extend(color.invert_alpha().to_rgba8());
            }
        }
    }
    let mut omitted = Vec::new();
    for property in mesh.stated_properties() {
        match property {
            MeshProperty::Strips => omitted.push("strips".to_owned()),
            MeshProperty::FeatureEdges
            | MeshProperty::CornerNormals
            | MeshProperty::TriangleGroups
            | MeshProperty::TextureAssignments
            | MeshProperty::TextureCoordinates
            | MeshProperty::ChordalDeflection => omitted.push(property.name().to_owned()),
            MeshProperty::Channels => omitted.append(&mut unheld_channels),
            MeshProperty::Colors if vertex_colors.is_empty() => {
                omitted.push(property.name().to_owned());
            }
            MeshProperty::Colors | MeshProperty::SourceObject => {}
        }
    }
    Ok(MeshAdmission {
        channels,
        vertex_colors,
        omitted,
    })
}

struct PointScope<'a> {
    body: &'a cadmpeg_ir::topology::Body,
    held: BTreeSet<&'a str>,
    vertices: Vec<&'a cadmpeg_ir::topology::Vertex>,
}

fn point_scopes(ir: &CadIr) -> Vec<PointScope<'_>> {
    use std::collections::HashMap;

    let geometry = &ir.geometry;
    let points = geometry.point_bodies();
    let mut scopes = geometry
        .bodies
        .iter()
        .filter(|body| {
            body.kind == cadmpeg_ir::topology::BodyKind::General || points.contains(&body.id)
        })
        .map(|body| PointScope {
            body,
            held: BTreeSet::from([body.id.as_str()]),
            vertices: Vec::new(),
        })
        .collect::<Vec<_>>();
    if scopes.is_empty() {
        return scopes;
    }
    let by_body = scopes
        .iter()
        .enumerate()
        .map(|(scope, held)| (&held.body.id, scope))
        .collect::<HashMap<_, _>>();
    let mut by_shell = HashMap::new();
    for region in &geometry.regions {
        if let Some(&scope) = by_body.get(&region.body) {
            scopes[scope].held.insert(region.id.as_str());
            by_shell.extend(
                region
                    .stated_shells()
                    .map(|shell| ((&region.id, shell), scope)),
            );
        }
    }
    let mut free = vec![BTreeSet::<usize>::new(); scopes.len()];
    let places = geometry
        .vertices
        .iter()
        .enumerate()
        .map(|(place, vertex)| (&vertex.id, place))
        .collect::<HashMap<_, _>>();
    for shell in &geometry.shells {
        if let Some(&scope) = by_shell.get(&(&shell.region, &shell.id)) {
            scopes[scope].held.insert(shell.id.as_str());
            free[scope].extend(shell.free_vertices().filter_map(|id| places.get(id)));
        }
    }
    for (scope, free) in scopes.iter_mut().zip(free) {
        scope.vertices = free
            .into_iter()
            .map(|place| &geometry.vertices[place])
            .collect();
        scope
            .held
            .extend(scope.vertices.iter().map(|vertex| vertex.id.as_str()));
    }
    scopes
}

struct PointGroup {
    points: Vec<cadmpeg_ir::math::Point3>,
    tolerant_vertices: Vec<String>,
}

fn point_group(
    records: &TopologyRecords<'_>,
    scope: &PointScope<'_>,
) -> Result<PointGroup, CodecError> {
    let body = scope.body;
    let mut points = Vec::new();
    for vertex in &scope.vertices {
        let point = records
            .points(vertex.point.as_str())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("point {} is missing", vertex.point.as_str()))
            })?
            .position()
            .get();
        points.push(match body.transform {
            Some(transform) => transform
                .apply_point(point)
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "vertex {} leaves the finite range under the body placement",
                        vertex.id
                    ))
                })?
                .get(),
            None => point,
        });
    }
    if points.is_empty() {
        return Err(CodecError::NotImplemented(format!(
            "body {} holds no free vertex, and 3DM writes a General body as its free vertices",
            body.id
        )));
    }
    Ok(PointGroup {
        points,
        tolerant_vertices: scope
            .vertices
            .iter()
            .filter(|vertex| vertex.tolerance.is_some())
            .map(|vertex| vertex.id.as_str().to_owned())
            .collect(),
    })
}

fn check_frame(
    id: &str,
    frame: cadmpeg_ir::scalar::OrthonormalFrame3,
    family: &str,
) -> Result<(), CodecError> {
    let [normal, x] = [*frame.axis().as_raw(), *frame.reference().as_raw()];
    if [normal.norm() - 1.0, x.norm() - 1.0, normal.dot(x)]
        .iter()
        .all(|deviation| deviation.abs() <= EPS_WRITE_DEGENERATE)
    {
        return Ok(());
    }
    Err(CodecError::NotImplemented(format!(
        "{family} {id} frame is not orthonormal to Rhino's tighter bound {EPS_WRITE_DEGENERATE}"
    )))
}

/// Admits a NURBS surface the Rhino archive can state, returning its pole
/// count at the archive's own lane width.
///
/// The pole lane is an `i32`, so the rule
/// [`cadmpeg_core::decode::id_from_index`] states applies at that width: a
/// count the lane cannot state is a refusal naming the surface. The proven
/// figure is returned rather than discarded, so the writer states the lane
/// from this admission instead of narrowing the population again.
fn check_nurbs_surface(
    id: &str,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> Result<i32, CodecError> {
    let u_order = usize::try_from(surface.u_degree())
        .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))?
        + 1;
    let v_order = usize::try_from(surface.v_degree())
        .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))?
        + 1;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let count_error = || format!("surface {id} cannot be represented by Rhino NURBS counts");
    let pole_count = native_i32_count(surface.poles().len(), count_error())?;
    if u_order < 2 || v_order < 2 {
        return Err(CodecError::NotImplemented(count_error()));
    }
    native_i32_count(u_order, count_error())?;
    native_i32_count(v_order, count_error())?;
    native_i32_count(u_count, count_error())?;
    native_i32_count(v_count, count_error())?;
    check_knot_roundtrip(id, "surface U", surface.u_knots(), u_order, u_count)?;
    check_knot_roundtrip(id, "surface V", surface.v_knots(), v_order, v_count)?;
    Ok(pole_count)
}

fn check_nurbs_curve(
    id: &str,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Result<(), CodecError> {
    let order = usize::try_from(curve.degree())
        .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))?
        + 1;
    let count = curve.control_points().len();
    let count_error = || format!("curve {id} cannot be represented by Rhino NURBS counts");
    if order < 2 {
        return Err(CodecError::NotImplemented(count_error()));
    }
    native_i32_count(order, count_error())?;
    native_i32_count(count, count_error())?;
    check_knot_roundtrip(id, "curve", curve.knots(), order, count)?;
    Ok(())
}

fn check_knot_roundtrip(
    id: &str,
    direction: &str,
    full: &[f64],
    order: usize,
    count: usize,
) -> Result<(), CodecError> {
    let stored = &full[1..full.len() - 1];
    if stored[order - 2] >= stored[count - 1] {
        return Err(CodecError::NotImplemented(format!(
            "{direction} {id} has a non-increasing native NURBS domain"
        )));
    }
    crate::surfaces::reconstruct_knots(stored, order, count).map_err(|error| {
        error.unless_limit().map_or_else(
            |limit| limit,
            |error| CodecError::NotImplemented(format!("{direction} {id}: {error}")),
        )
    })?;
    Ok(())
}

fn header(version: RhinoArchiveVersion) -> Vec<u8> {
    let text = version.value().to_string();
    let mut bytes = MAGIC.to_vec();
    bytes.extend(std::iter::repeat_with(|| b' ').take(8 - text.len()));
    bytes.extend(text.bytes());
    bytes
}

fn long_chunk(typecode: u32, body: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = typecode.to_le_bytes().to_vec();
    bytes.extend(checked_native_len::<i64>(body.len(), 9_223_372_036_854_775_807)?.to_le_bytes());
    bytes.extend(body);
    Ok(bytes)
}

fn crc_chunk(typecode: u32, body: &[u8]) -> Result<Vec<u8>, CodecError> {
    crc_chunk_with_direct(typecode, body, body)
}

pub(crate) fn crc_chunk_with_direct(
    typecode: u32,
    body: &[u8],
    direct: &[u8],
) -> Result<Vec<u8>, CodecError> {
    let mut payload = body.to_vec();
    payload.extend(crc32fast::hash(direct).to_le_bytes());
    long_chunk(typecode, &payload)
}

fn zero_crc_chunk(typecode: u32, body: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut payload = body.to_vec();
    payload.extend(0_u32.to_le_bytes());
    long_chunk(typecode, &payload)
}

fn short_chunk(typecode: u32, value: i64) -> Vec<u8> {
    let mut bytes = (typecode | TCODE_SHORT).to_le_bytes().to_vec();
    bytes.extend(value.to_le_bytes());
    bytes
}

fn table(typecode: u32, records: &[Vec<u8>]) -> Result<Vec<u8>, CodecError> {
    let mut body = records.concat();
    body.extend(short_chunk(TCODE_ENDOFTABLE, 0));
    long_chunk(typecode, &body)
}

fn notes_record(text: &str) -> Result<Vec<u8>, CodecError> {
    let mut body = vec![0x11_u8];
    body.extend(0_i32.to_le_bytes());
    body.extend(utf16(text)?);
    body.extend(0_i32.to_le_bytes());
    body.extend([0_i32; 4].into_iter().flat_map(i32::to_le_bytes));
    body.push(0_u8);
    crc_chunk(crate::container::TCODE_NOTES, &body)
}

fn units_record(linear: f64, angular: f64) -> Result<Vec<u8>, CodecError> {
    let mut body = 100_i32.to_le_bytes().to_vec();
    body.extend(2_i32.to_le_bytes());
    body.extend(linear.to_le_bytes());
    body.extend(angular.to_le_bytes());
    body.extend(DEFAULT_RELATIVE_TOLERANCE.to_le_bytes());
    crc_chunk(TCODE_UNITS_AND_TOLERANCES, &body)
}

fn point_cloud_payload(points: &[cadmpeg_ir::math::Point3]) -> Result<Vec<u8>, CodecError> {
    if points.is_empty() {
        return Err(CodecError::NotImplemented(
            "Rhino point cloud requires at least one point".into(),
        ));
    }
    let mut payload = vec![0x10];
    payload.extend(checked_i32_len(points.len())?.to_le_bytes());
    for point in points {
        payload.extend(point.x.to_le_bytes());
        payload.extend(point.y.to_le_bytes());
        payload.extend(point.z.to_le_bytes());
    }
    for value in [
        0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
    ] {
        payload.extend(value.to_le_bytes());
    }
    for value in product::BBox::from_points(points.iter().copied()).to_array() {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(0_i32.to_le_bytes());
    Ok(payload)
}

fn circle_payload(
    center: cadmpeg_ir::math::Point3,
    axis: cadmpeg_ir::math::Vector3,
    x: cadmpeg_ir::math::Vector3,
    radius: f64,
    range: [f64; 2],
) -> Result<Vec<u8>, CodecError> {
    let y = cadmpeg_ir::math::Vector3::new(
        axis.y * x.z - axis.z * x.y,
        axis.z * x.x - axis.x * x.z,
        axis.x * x.y - axis.y * x.x,
    );
    let equation_d = computed(
        -(axis.x * center.x + axis.y * center.y + axis.z * center.z),
        "circle plane equation constant",
    )?;
    let arc_point = |value: f64| computed(value, "circle arc point coordinate");
    let mut payload = vec![0x10];
    for value in [
        center.x,
        center.y,
        center.z,
        x.x,
        x.y,
        x.z,
        y.x,
        y.y,
        y.z,
        axis.x,
        axis.y,
        axis.z,
        axis.x,
        axis.y,
        axis.z,
        equation_d.get(),
        radius,
        arc_point(center.x + radius * x.x)?.get(),
        arc_point(center.y + radius * x.y)?.get(),
        arc_point(center.z + radius * x.z)?.get(),
        arc_point(center.x + radius * y.x)?.get(),
        arc_point(center.y + radius * y.y)?.get(),
        arc_point(center.z + radius * y.z)?.get(),
        arc_point(center.x - radius * x.x)?.get(),
        arc_point(center.y - radius * x.y)?.get(),
        arc_point(center.z - radius * x.z)?.get(),
        range[0],
        range[1],
        range[0],
        range[1],
    ] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(3_i32.to_le_bytes());
    Ok(payload)
}

fn nurbs_curve_payload(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
) -> Result<Vec<u8>, CodecError> {
    nurbs_curve_payload_dimension(curve, 3)
}

fn push_interior_knots(payload: &mut Vec<u8>, knots: &[f64]) -> Result<(), CodecError> {
    payload.extend(checked_i32_len(knots.len() - 2)?.to_le_bytes());
    for knot in &knots[1..knots.len() - 1] {
        payload.extend(knot.to_le_bytes());
    }
    Ok(())
}

fn write_nurbs_payload(
    header_ints: &[i32],
    dimension: i32,
    knot_vectors: &[&[f64]],
    pole_count: i32,
    poles: &[cadmpeg_ir::scalar::FinitePoint3],
    weights: Option<&[cadmpeg_ir::scalar::NonZeroReal]>,
    pole_label: &str,
) -> Result<Vec<u8>, CodecError> {
    let rational = weights.is_some();
    let mut payload = vec![0x10];
    for value in header_ints {
        payload.extend(value.to_le_bytes());
    }
    for value in product::BBox::from_points(poles.iter().map(|p| p.get())).to_array() {
        payload.extend(value.to_le_bytes());
    }
    for knots in knot_vectors {
        push_interior_knots(&mut payload, knots)?;
    }
    payload.extend(pole_count.to_le_bytes());
    for (index, point) in poles.iter().enumerate() {
        let weight = weights.map_or(1.0, |weights| weights[index].get());
        payload.extend(computed(point.x * weight, pole_label)?.get().to_le_bytes());
        payload.extend(computed(point.y * weight, pole_label)?.get().to_le_bytes());
        if dimension == 3 {
            payload.extend(computed(point.z * weight, pole_label)?.get().to_le_bytes());
        }
        if rational {
            payload.extend(weight.to_le_bytes());
        }
    }
    Ok(payload)
}

fn nurbs_curve_payload_dimension(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    dimension: i32,
) -> Result<Vec<u8>, CodecError> {
    let poles = curve.control_points();
    let weights = curve.weights();
    let order = i32::try_from(curve.degree() + 1)
        .map_err(|_| native_count_limit(2_147_483_647, u64::from(curve.degree() + 1)))?;
    let count = checked_i32_len(poles.len())?;
    write_nurbs_payload(
        &[dimension, i32::from(weights.is_some()), order, count, 0, 0],
        dimension,
        &[curve.knots()],
        count,
        &poles,
        weights.as_deref(),
        "NURBS curve homogeneous pole coordinate",
    )
}

fn plane_surface_payload(
    origin: cadmpeg_ir::math::Point3,
    normal: cadmpeg_ir::math::Vector3,
    x: cadmpeg_ir::math::Vector3,
) -> Result<Vec<u8>, CodecError> {
    let y = normal.cross(x);
    let d = computed(
        -(normal.x * origin.x + normal.y * origin.y + normal.z * origin.z),
        "plane equation constant",
    )?;
    let mut payload = vec![0x10];
    for value in [
        origin.x,
        origin.y,
        origin.z,
        x.x,
        x.y,
        x.z,
        y.x,
        y.y,
        y.z,
        normal.x,
        normal.y,
        normal.z,
        normal.x,
        normal.y,
        normal.z,
        d.get(),
        -1.0,
        1.0,
        -1.0,
        1.0,
    ] {
        payload.extend(value.to_le_bytes());
    }
    Ok(payload)
}

fn nurbs_surface_payload(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pole_count: i32,
) -> Result<Vec<u8>, CodecError> {
    let header = [
        3,
        i32::from(surface.weights().is_some()),
        i32::try_from(surface.u_degree() + 1)
            .map_err(|_| native_count_limit(2_147_483_647, u64::from(surface.u_degree() + 1)))?,
        i32::try_from(surface.v_degree() + 1)
            .map_err(|_| native_count_limit(2_147_483_647, u64::from(surface.v_degree() + 1)))?,
        checked_i32_len(surface.u_count())?,
        checked_i32_len(surface.v_count())?,
        0,
        0,
    ];
    let poles = surface.poles();
    let pole_weights = surface.pole_weights();
    write_nurbs_payload(
        &header,
        3,
        &[surface.u_knots(), surface.v_knots()],
        pole_count,
        &poles,
        pole_weights.as_deref(),
        "NURBS surface homogeneous pole coordinate",
    )
}

struct MeshRows<'a> {
    vertices: Vec<cadmpeg_ir::scalar::FinitePoint3>,
    faces: Vec<[u32; 4]>,
    normals: Vec<cadmpeg_ir::scalar::FiniteVector3>,
    channels: [&'a [u8]; 4],
}

impl<'a> MeshRows<'a> {
    fn of(
        mesh: &'a cadmpeg_ir::tessellation::Tessellation,
        channels: &BTreeSet<String>,
        fallback_colors: &'a [u8],
    ) -> Self {
        let raw_color = mesh_channel(mesh, channels, CHANNEL_COLOR);
        let color = if raw_color.is_empty() {
            fallback_colors
        } else {
            raw_color
        };
        Self {
            vertices: mesh.vertices(),
            faces: mesh
                .triangles()
                .into_iter()
                .map(|[a, b, c]| [a, b, c, c])
                .collect(),
            normals: mesh.vertex_normals(),
            channels: [
                mesh_channel(mesh, channels, CHANNEL_UV),
                mesh_channel(mesh, channels, CHANNEL_CURVATURE),
                color,
                mesh_channel(mesh, channels, CHANNEL_SURFACE_PARAMETERS),
            ],
        }
    }
}

fn quantizes_triples(triples: impl IntoIterator<Item = [f64; 3]>) -> bool {
    triples.into_iter().any(|triple| {
        triple
            .into_iter()
            .any(|value| cadmpeg_core::convert::f32_from_f64(value).map(f64::from) != Some(value))
    })
}

fn quantizes(vertices: &[cadmpeg_ir::scalar::FinitePoint3]) -> bool {
    quantizes_triples(vertices.iter().map(|p| [p.x, p.y, p.z]))
}

fn mesh_payload(
    mesh: &MeshRows<'_>,
    archive_version: RhinoArchiveVersion,
) -> Result<NestedPayload, CodecError> {
    let [uv, curvature, color, surface_parameters] = mesh.channels;
    let writes_double_vertices = archive_version.stores_mesh_vertices_as_f64();
    let payload_version = if writes_double_vertices { 0x38 } else { 0x35 };
    let mut payload = vec![payload_version];
    payload.extend(checked_i32_len(mesh.vertices.len())?.to_le_bytes());
    payload.extend(checked_i32_len(mesh.faces.len())?.to_le_bytes());
    for _ in 0..4 {
        payload.extend(0.0_f64.to_le_bytes());
        payload.extend(1.0_f64.to_le_bytes());
    }
    payload.extend([0_u8; 16]);
    payload.extend([0_u8; 16 * 4]);
    payload.extend(0_i32.to_le_bytes());
    payload.extend([0_u8; 5]);

    let width = if mesh.vertices.len() < 256 {
        FaceIndexWidth::One
    } else if mesh.vertices.len() < 65_536 {
        FaceIndexWidth::Two
    } else {
        FaceIndexWidth::Four
    };
    payload.extend(checked_i32_len(width.bytes())?.to_le_bytes());
    for face in &mesh.faces {
        for &index in face {
            match width {
                FaceIndexWidth::One => payload.push(u8::try_from(index).map_err(|_| {
                    CodecError::Malformed("mesh face index exceeds chosen width".into())
                })?),
                FaceIndexWidth::Two => payload.extend(
                    (u16::try_from(index).map_err(|_| {
                        CodecError::Malformed("mesh face index exceeds chosen width".into())
                    })?)
                    .to_le_bytes(),
                ),
                FaceIndexWidth::Four => payload.extend(index.to_le_bytes()),
            }
        }
    }

    let mut float_vertices = Vec::new();
    for point in &mesh.vertices {
        for value in [point.x, point.y, point.z] {
            let value = cadmpeg_core::convert::f32_from_f64(value)
                .ok_or_else(|| CodecError::Malformed("mesh vertex exceeds f32 range".into()))?;
            float_vertices.extend(value.to_le_bytes());
        }
    }
    let mut normals = Vec::new();
    for normal in &mesh.normals {
        for value in [normal.x, normal.y, normal.z] {
            let value = cadmpeg_core::convert::f32_from_f64(value)
                .ok_or_else(|| CodecError::Malformed("mesh normal exceeds f32 range".into()))?;
            normals.extend(value.to_le_bytes());
        }
    }
    for data in [&float_vertices[..], &normals[..], uv, curvature, color] {
        payload.extend(mesh_buffer(data)?);
    }
    payload.extend(0_i32.to_le_bytes());
    payload.extend([0_u8; 16]);
    payload.extend(mesh_buffer(surface_parameters)?);
    let mut direct = payload.clone();
    payload.extend(mesh_mapping_tag()?);
    payload.extend([0_u8; 3]);
    direct.extend([0_u8; 3]);
    if writes_double_vertices {
        payload.push(0);
        direct.push(0);
        payload.push(1);
        direct.push(1);
        let doubles = mesh
            .vertices
            .iter()
            .flat_map(|point| {
                [point.x, point.y, point.z]
                    .into_iter()
                    .flat_map(f64::to_le_bytes)
            })
            .collect::<Vec<_>>();
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(0_i32.to_le_bytes());
        body.extend(checked_u32_len(mesh.vertices.len())?.to_le_bytes());
        body.extend(mesh_buffer(&doubles)?);
        payload.extend(crc_chunk(0x4000_8000, &body)?);
        let corners = product::BBox::from_points(mesh.vertices.iter().map(|p| p.get())).to_array();
        let bounding_box = corners
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        payload.extend(&bounding_box);
        direct.extend(bounding_box);
    }
    Ok(NestedPayload {
        body: payload,
        direct,
    })
}

fn mesh_mapping_tag() -> Result<Vec<u8>, CodecError> {
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(0_i32.to_le_bytes());
    body.extend([0_u8; 16]);
    body.extend(0_i32.to_le_bytes());
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ] {
        body.extend(value.to_le_bytes());
    }
    crc_chunk(0x4000_8000, &body)
}

fn mesh_channel<'a>(
    mesh: &'a cadmpeg_ir::tessellation::Tessellation,
    channels: &BTreeSet<String>,
    kind: &str,
) -> &'a [u8] {
    mesh.channels()
        .iter()
        .find(|channel| channel.kind() == kind && channels.contains(kind))
        .map_or(&[], |channel| channel.data())
}

fn mesh_buffer(data: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut result = checked_u32_len(data.len())?.to_le_bytes().to_vec();
    if !data.is_empty() {
        result.extend(crc32fast::hash(data).to_le_bytes());
        result.push(0);
        result.extend(data);
    }
    Ok(result)
}

#[derive(Clone, Copy)]
enum ObjectPayload<'a> {
    Direct(&'a [u8]),
    Nested(&'a NestedPayload),
}

fn attributed_object_record_styled(
    object_type: i64,
    class_uuid: [u8; 16],
    payload: ObjectPayload<'_>,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    let (body, direct) = match payload {
        ObjectPayload::Direct(body) => (body, None),
        ObjectPayload::Nested(nested) => (nested.body.as_slice(), Some(nested.direct.as_slice())),
    };
    framed_object_record(
        object_type,
        class_uuid,
        body,
        direct,
        &[],
        Some(object_attributes_payload_styled(identity, name, style)?),
    )
}

fn class_wrapper_parts(
    class_uuid: [u8; 16],
    payload: &[u8],
    direct_class_data: Option<&[u8]>,
    userdata: &[u8],
) -> Result<Vec<u8>, CodecError> {
    let mut uuid_body = class_uuid.to_vec();
    uuid_body.extend(crc32fast::hash(&class_uuid).to_le_bytes());
    let uuid = long_chunk(TCODE_CLASS_UUID, &uuid_body)?;
    let class_data = if let Some(direct) = direct_class_data {
        crc_chunk_with_direct(TCODE_CLASS_DATA, payload, direct)?
    } else {
        crc_chunk(TCODE_CLASS_DATA, payload)?
    };
    let class_end = short_chunk(TCODE_CLASS_END, 0);
    long_chunk(
        TCODE_CLASS_WRAPPER,
        &[uuid, class_data, userdata.to_vec(), class_end].concat(),
    )
}

fn framed_object_record(
    object_type: i64,
    class_uuid: [u8; 16],
    payload: &[u8],
    direct_class_data: Option<&[u8]>,
    userdata: &[u8],
    attributes: Option<Vec<u8>>,
) -> Result<Vec<u8>, CodecError> {
    let object_type = short_chunk(TCODE_OBJECT_RECORD_TYPE, object_type);
    let class = class_wrapper_parts(class_uuid, payload, direct_class_data, userdata)?;
    let object_end = short_chunk(TCODE_OBJECT_RECORD_END, 0);
    let mut body = [object_type, class].concat();
    if let Some(attributes) = attributes {
        body.extend(crc_chunk(TCODE_OBJECT_RECORD_ATTRIBUTES, &attributes)?);
    }
    body.extend(object_end);
    zero_crc_chunk(TCODE_OBJECT_RECORD, &body)
}

fn object_uuid(identity: &str) -> [u8; 16] {
    let digest = Sha256::digest(identity.as_bytes());
    let mut id = [0_u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

fn object_attributes_payload_styled(
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    let mut payload = vec![0x20];
    payload.extend(object_uuid(identity));
    payload.extend(0_i32.to_le_bytes());
    if let Some(name) = name {
        payload.push(1);
        payload.extend(utf16(name)?);
    }
    if let Some(material_index) = style.material_index {
        payload.push(4);
        payload.extend(material_index.to_le_bytes());
    }
    if let Some(color) = style.color {
        payload.push(6);
        payload.extend(color.invert_alpha().to_rgba8());
    }
    if let Some(visible) = style.visible {
        payload.extend([11, u8::from(visible)]);
    }
    if style.idef_member {
        payload.extend([12, 3]);
    }
    if style.color.is_some() {
        payload.extend([13, 1]);
    }
    if style.material_index.is_some() {
        payload.extend([16, 1]);
    }
    payload.push(0);
    Ok(payload)
}

fn default_layer_payload() -> Result<Vec<u8>, CodecError> {
    let mut payload = vec![0x15];
    payload.extend(0_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend([0_u8, 0, 0, 0]);
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0.0_f64.to_le_bytes());
    payload.extend(1.0_f64.to_le_bytes());
    payload.extend(utf16("Default")?);
    payload.push(1);
    payload.extend((-1_i32).to_le_bytes());
    payload.extend([0_u8, 0, 0, 0]);
    payload.extend(0.0_f64.to_le_bytes());
    payload.push(0);
    payload.extend(&Sha256::digest(b"cadmpeg:default-layer")[..16]);
    Ok(payload)
}

fn is_singular_edge(edge: &cadmpeg_ir::topology::Edge) -> bool {
    edge.curve().is_none()
        && edge
            .ends
            .as_ref()
            .is_some_and(|ends| ends.start == ends.end)
}

fn utf16(value: &str) -> Result<Vec<u8>, CodecError> {
    let mut units = value.encode_utf16().collect::<Vec<_>>();
    if !units.is_empty() {
        units.push(0);
    }
    let mut bytes = checked_u32_len(units.len())?.to_le_bytes().to_vec();
    for unit in units {
        bytes.extend(unit.to_le_bytes());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
