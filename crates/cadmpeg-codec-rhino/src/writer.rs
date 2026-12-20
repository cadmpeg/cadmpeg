// SPDX-License-Identifier: Apache-2.0
//! Native Rhino 3DM archive writing.

use crate::mesh::FaceIndexWidth;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Seek, SeekFrom, Write};

mod convert;
mod exact;
mod materials;
mod model;
mod ordered;
mod product;
mod subd;
pub(crate) mod target;
use model::{
    TrimEdge, WritableEdge, WritableEdgeCurve, WritableFaceSurface, WritableModel,
    WritableObjectCurve, WritablePcurve, WritableVertex,
};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::{Ordered, Schedule};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::edge_ranges::{open_edge_ranges, EdgeRangePlan};
use cadmpeg_ir::codec::write::{record_invalid, value_unwritable};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::LoopBoundaryRole;
use sha2::{Digest, Sha256};

use crate::chunks::{MAGIC, TCODE_ENDOFFILE, TCODE_SHORT};
use crate::loss::RhinoLossCode;
use crate::RhinoArchiveVersion;

const EPS_WRITE_DEGENERATE: f64 = 1.0e-10;
/// Power iterations that estimate a placement's largest stretch.
const STRETCH_ITERATIONS: usize = 64;

/// Returns the IR-stated linear tolerance that governs `owner`, at least
/// `EPS_WRITE_DEGENERATE`.
///
/// An absent per-entity tolerance defers to the document linear tolerance.
/// Rhino Brep write routes compare evaluated geometry against this tolerance.
/// The writer resolves no finer distance than `EPS_WRITE_DEGENERATE`, and it
/// writes the stated tolerance unchanged.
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
const OPENNURBS_WRITER_VERSION: i64 = 0xa000_0026;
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
const CHANNEL_UV: &str = "rhino:uv";
const CHANNEL_COLOR: &str = "rhino:color";
const CHANNEL_SURFACE_PARAMETERS: &str = "rhino:surface-parameters";
const CHANNEL_CURVATURE: &str = "rhino:curvature";
const DEFAULT_RELATIVE_TOLERANCE: f64 = 0.01;
/// The angular tolerance openNURBS states by default, written where the
/// document states one above pi.
const DEFAULT_ANGULAR_TOLERANCE: f64 = std::f64::consts::PI / 180.0;

fn is_support(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> bool {
    source
        .is_some_and(|source| source.geometry_role == Some(cadmpeg_ir::SourceGeometryRole::Support))
}

/// Each mesh that displays a body the archive holds as a Brep: a body that
/// holds a face. 3DM keeps a Brep's display mesh in the Brep's own render
/// cache, which this writer does not write, so the writer withholds the mesh
/// rather than write it again as a separate object.
fn withheld_body_meshes(ir: &CadIr) -> std::collections::BTreeSet<&str> {
    let geometry = &ir.geometry;
    let regions = geometry
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.body.as_str()))
        .collect::<std::collections::HashMap<_, _>>();
    let shells = geometry
        .shells
        .iter()
        .map(|shell| (shell.id.as_str(), shell.region.as_str()))
        .collect::<std::collections::HashMap<_, _>>();
    let breps = geometry
        .faces
        .iter()
        .filter_map(|face| regions.get(shells.get(face.shell.as_str())?))
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    ir.model
        .tessellations
        .iter()
        .filter(|mesh| {
            mesh.of
                .body()
                .is_some_and(|body| breps.contains(body.as_str()))
        })
        .map(|mesh| mesh.id.as_str())
        .collect()
}

/// What the writer wrote: whether the object table holds an object, and the
/// losses its records charge.
pub(super) struct Written {
    pub(super) wrote_object: bool,
    pub(super) losses: Vec<LossNote>,
}

/// Writes the archive. Each face of a region in `unjoined` is written as its
/// own Brep, so that faces the document does not state as closed stay open.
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
    materials: &[Vec<u8>],
    instance_definitions: &[Vec<u8>],
    version: RhinoArchiveVersion,
    output: &mut dyn WriteSeek,
) -> Result<(), CodecError> {
    output.write_all(&header(version))?;
    output.write_all(&long_chunk(1, b"cadmpeg")?)?;
    output.write_all(&table(
        TCODE_PROPERTIES_TABLE,
        &[short_chunk(
            TCODE_PROPERTIES_OPENNURBS_VERSION,
            OPENNURBS_WRITER_VERSION,
        )],
    )?)?;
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

/// One Brep object: a shell of a Sheet or Solid body, or one face of it.
struct BrepScope {
    /// The object identity: the body's, or the shell's or face's where the
    /// body is written as several Breps.
    identity: String,
    ir: CadIr,
    /// Each topology and pcurve record the scope holds.
    held: BTreeSet<String>,
    points: BTreeSet<String>,
    surfaces: BTreeSet<String>,
    curves: BTreeSet<String>,
    pcurves: BTreeSet<String>,
}

struct BrepPayload {
    body: Vec<u8>,
    direct: Vec<u8>,
}

struct WritePlan {
    /// Material table records.
    materials: Vec<Vec<u8>>,
    /// Instance definition table records.
    instance_definitions: Vec<Vec<u8>>,
    /// The object records, in object-table order.
    records: std::io::Cursor<Vec<u8>>,
    /// The angular tolerance the settings table states.
    angular: f64,
    losses: Vec<LossNote>,
}

/// The object records the writer encodes, and each record it leaves out with
/// the reason.
struct Records {
    file: std::io::Cursor<Vec<u8>>,
    omitted: Vec<(String, String)>,
}

impl Records {
    /// The value `built` holds, or `None` with `id` named as left out where
    /// the record has no 3DM form. A resource limit stops the write.
    fn admit<T>(
        &mut self,
        id: &str,
        built: Result<T, CodecError>,
    ) -> Result<Option<T>, CodecError> {
        match built {
            Ok(value) => Ok(Some(value)),
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => {
                self.omitted.push((id.to_owned(), error.to_string()));
                Ok(None)
            }
        }
    }
}

/// Each arena position, grouped by the key of its entity.
fn positions_by<'a, T>(
    arena: &'a [T],
    key: impl Fn(&'a T) -> &'a str,
) -> std::collections::HashMap<&'a str, Vec<usize>> {
    let mut index = std::collections::HashMap::<&str, Vec<usize>>::new();
    for (position, entity) in arena.iter().enumerate() {
        index.entry(key(entity)).or_default().push(position);
    }
    index
}

/// The entities of `arena` whose key is in `keys`, in arena order.
fn members<'a, 'k, T>(
    arena: &'a [T],
    index: &std::collections::HashMap<&str, Vec<usize>>,
    keys: impl IntoIterator<Item = &'k str>,
) -> Vec<&'a T> {
    let mut positions = keys
        .into_iter()
        .filter_map(|key| index.get(key))
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    positions.sort_unstable();
    positions.dedup();
    positions
        .into_iter()
        .map(|position| &arena[position])
        .collect()
}

/// The arena indexes a Brep scope reads.
struct TopologyIndex<'a> {
    faces_by_shell: std::collections::HashMap<&'a str, Vec<usize>>,
    shells_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    loops_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    coedges_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    edges_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    vertices_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    points_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    surfaces_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    curves_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
    pcurves_by_id: std::collections::HashMap<&'a str, Vec<usize>>,
}

impl<'a> TopologyIndex<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let geometry = &ir.geometry;
        Self {
            faces_by_shell: positions_by(&geometry.faces, |face| face.shell.as_str()),
            shells_by_id: positions_by(&geometry.shells, |shell| shell.id.as_str()),
            loops_by_id: positions_by(&geometry.loops, |loop_| loop_.id.as_str()),
            coedges_by_id: positions_by(&geometry.coedges, |coedge| coedge.id.as_str()),
            edges_by_id: positions_by(&geometry.edges, |edge| edge.id.as_str()),
            vertices_by_id: positions_by(&geometry.vertices, |vertex| vertex.id.as_str()),
            points_by_id: positions_by(&geometry.points, |point| point.id.as_str()),
            surfaces_by_id: positions_by(&geometry.surfaces, |surface| surface.id.as_str()),
            curves_by_id: positions_by(&geometry.curves, |curve| curve.id.as_str()),
            pcurves_by_id: positions_by(&geometry.pcurves, |pcurve| pcurve.id.as_str()),
        }
    }
}

/// One Brep scope for each shell of each Sheet or Solid body, or for each
/// face of a shell whose region is in `unjoined`, and each body written as
/// several Breps with the identities of its Breps. A carrier that several
/// scopes use is copied into each. The scopes are built on the threads of
/// `schedule`.
fn brep_scopes(
    ir: &CadIr,
    unjoined: &BTreeSet<&str>,
    schedule: Schedule,
) -> (Vec<BrepScope>, Vec<(String, Vec<String>)>) {
    use cadmpeg_ir::topology::BodyKind;

    let geometry = &ir.geometry;
    let regions_by_body = positions_by(&geometry.regions, |region| region.body.as_str());
    let index = TopologyIndex::new(ir);
    let mut planned = Vec::new();
    let mut splits = Vec::new();
    for body in geometry
        .bodies
        .iter()
        .filter(|body| matches!(body.kind, BodyKind::Sheet | BodyKind::Solid))
    {
        let mut pieces = Vec::new();
        for region in members(&geometry.regions, &regions_by_body, [body.id.as_str()]) {
            for shell in region.stated_shells() {
                let faces = members(&geometry.faces, &index.faces_by_shell, [shell.as_str()]);
                if faces.is_empty() {
                    continue;
                }
                if unjoined.contains(region.id.as_str()) {
                    pieces.extend(
                        faces
                            .into_iter()
                            .map(|face| (face.id.as_str().to_owned(), region, shell, vec![face])),
                    );
                } else {
                    pieces.push((shell.as_str().to_owned(), region, shell, faces));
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
    let build = |at: usize| {
        let (identity, body, region, shell, faces) = &planned[at];
        brep_scope(ir, &index, identity.clone(), body, region, shell, faces)
    };
    let Ordered { serial, parallel } =
        schedule.ordered(planned.len(), &build, || Some(()), |(), at| build(at));
    (serial.into_iter().chain(parallel).collect(), splits)
}

/// The Brep scope of `faces`, which `shell` of `region` of `body` holds.
/// The scoped region states `shell` alone, the scoped shell holds no wire
/// edge or free vertex, and each radial ring closes past the coedges outside
/// the scope.
fn brep_scope(
    ir: &CadIr,
    index: &TopologyIndex<'_>,
    identity: String,
    body: &cadmpeg_ir::topology::Body,
    region: &cadmpeg_ir::topology::Region,
    shell: &cadmpeg_ir::ids::ShellId,
    faces: &[&cadmpeg_ir::topology::Face],
) -> BrepScope {
    let geometry = &ir.geometry;
    let loops = faces
        .iter()
        .flat_map(|face| face.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str))
        .collect::<BTreeSet<_>>();
    let scope_loops = members(&geometry.loops, &index.loops_by_id, loops.iter().copied());
    let coedges = scope_loops
        .iter()
        .flat_map(|loop_| {
            loop_
                .coedges()
                .iter()
                .map(cadmpeg_ir::ids::CoedgeId::as_str)
        })
        .collect::<BTreeSet<_>>();
    let scope_coedges = members(
        &geometry.coedges,
        &index.coedges_by_id,
        coedges.iter().copied(),
    );
    let edges = scope_coedges
        .iter()
        .map(|coedge| coedge.edge.as_str())
        .collect::<BTreeSet<_>>();
    let pcurves = scope_coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.as_str()))
        .collect::<BTreeSet<_>>();
    let scope_edges = members(&geometry.edges, &index.edges_by_id, edges.iter().copied());
    let vertices = scope_edges
        .iter()
        .flat_map(|edge| edge.vertices().map(cadmpeg_ir::ids::VertexId::as_str))
        .collect::<BTreeSet<_>>();
    let curves = scope_edges
        .iter()
        .filter_map(|edge| edge.curve().map(cadmpeg_ir::ids::CurveId::as_str))
        .collect::<BTreeSet<_>>();
    let scope_vertices = members(
        &geometry.vertices,
        &index.vertices_by_id,
        vertices.iter().copied(),
    );
    let points = scope_vertices
        .iter()
        .map(|vertex| vertex.point.as_str())
        .collect::<BTreeSet<_>>();
    let surfaces = faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect::<BTreeSet<_>>();
    let radial = |id: &str| {
        index
            .coedges_by_id
            .get(id)
            .and_then(|positions| positions.last())
            .map(|position| &geometry.coedges[*position].radial_next)
    };

    let mut scoped = CadIr::empty();
    scoped.tolerances = ir.tolerances;
    scoped.geometry.bodies.push(body.clone());
    let mut region = region.clone();
    if !region.stated_shells().eq(std::iter::once(shell)) {
        region.set_shells(vec![shell.clone()]);
    }
    scoped.geometry.regions.push(region);
    scoped.geometry.shells = members(&geometry.shells, &index.shells_by_id, [shell.as_str()])
        .into_iter()
        .map(|shell| {
            let mut shell = shell.clone();
            shell.members.clear();
            shell
        })
        .collect();
    scoped.geometry.faces = faces.iter().map(|face| (*face).clone()).collect();
    scoped.geometry.loops = scope_loops.into_iter().cloned().collect();
    scoped.geometry.coedges = scope_coedges
        .into_iter()
        .map(|coedge| {
            let mut next = &coedge.radial_next;
            for _ in 0..geometry.coedges.len() {
                match radial(next.as_str()) {
                    Some(following) if !coedges.contains(next.as_str()) => next = following,
                    _ => break,
                }
            }
            let mut coedge = coedge.clone();
            if coedges.contains(next.as_str()) {
                coedge.radial_next = next.clone();
            } else {
                coedge.radial_next = coedge.id.clone();
            }
            coedge
        })
        .collect();
    scoped.geometry.edges = scope_edges.into_iter().cloned().collect();
    scoped.geometry.vertices = scope_vertices.into_iter().cloned().collect();
    scoped.geometry.points = members(
        &geometry.points,
        &index.points_by_id,
        points.iter().copied(),
    )
    .into_iter()
    .cloned()
    .collect();
    scoped.geometry.surfaces = members(
        &geometry.surfaces,
        &index.surfaces_by_id,
        surfaces.iter().copied(),
    )
    .into_iter()
    .cloned()
    .collect();
    scoped.geometry.curves = members(
        &geometry.curves,
        &index.curves_by_id,
        curves.iter().copied(),
    )
    .into_iter()
    .cloned()
    .collect();
    scoped.geometry.pcurves = members(
        &geometry.pcurves,
        &index.pcurves_by_id,
        pcurves.iter().copied(),
    )
    .into_iter()
    .cloned()
    .collect();

    let owned = |ids: BTreeSet<&str>| ids.into_iter().map(str::to_owned).collect::<BTreeSet<_>>();
    let mut held = owned(
        [
            body.id.as_str(),
            scoped.geometry.regions[0].id.as_str(),
            shell.as_str(),
        ]
        .into_iter()
        .chain(faces.iter().map(|face| face.id.as_str()))
        .chain(loops)
        .chain(coedges.iter().copied())
        .chain(edges)
        .chain(vertices)
        .collect(),
    );
    held.extend(pcurves.iter().map(|id| (*id).to_owned()));
    BrepScope {
        identity,
        held,
        points: owned(points),
        surfaces: owned(surfaces),
        curves: owned(curves),
        pcurves: owned(pcurves),
        ir: scoped,
    }
}

/// `ir` with each open edge that states no parameter range, other than those
/// of `held`, ranged over the range its vertices fix on its curve, and the
/// plan that states the ranges ([`open_edge_ranges`]): a 3DM edge stores the
/// domain of its curve that it runs over (§15.2). A trim or a use curve of the
/// edge fixes its direction.
fn range_open_edges<'ir>(
    ctx: &DecodeContext<'_>,
    source: &'ir CadIr,
    held: &BTreeSet<String>,
) -> Result<(Cow<'ir, CadIr>, EdgeRangePlan), CodecError> {
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use std::collections::HashMap;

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

    let constructions = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|construction| (&construction.id, construction))
        .collect::<HashMap<_, _>>();
    let curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<HashMap<_, _>>();
    let Some(plan) = open_edge_ranges(
        ctx,
        ir,
        |curve| {
            let construction = curves.get(curve)?.geometry.procedural_construction()?;
            constructions
                .get(construction)?
                .cache_fit_tolerance()
                .map(FitTolerance::get)
        },
        |edge| {
            ir.geometry.coedges.iter().any(|coedge| {
                coedge.edge == edge.id && (coedge.use_curve.is_some() || !coedge.pcurves.is_empty())
            })
        },
    )?
    else {
        return Ok((Cow::Borrowed(source), EdgeRangePlan::default()));
    };
    let mut ranged = source.clone();
    plan.apply(&mut ranged);
    let mut plan = plan;
    widen_to_edge_ends(ctx, source, &mut ranged, &mut plan)?;
    Ok((Cow::Owned(ranged), plan))
}

/// Raises the tolerance of each vertex that lies farther from the end of an
/// edge that `plan` ranges than the reach of the endpoint check of the Brep
/// writer, the larger of the vertex's own and the edge's tolerance, to that
/// distance, and records it in `plan`. A vertex of an edge that `plan` ranges
/// between the vertices' feet keeps its tolerance.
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
    let positions = cadmpeg_ir::codec::write::edge_ranges::vertex_positions(&ranged.geometry);
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ranged);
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
                    return Err(CodecError::ResourceLimit(limit))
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

/// The Breps `scope` is written as, from `ranged`, its IR with its open edges
/// ranged ([`range_open_edges`]), with the converted scope's findings
/// ([`convert::convert_scope`]). The carriers take their 3DM form; the faces
/// left are written as one Brep for each edge-connected set of them. The
/// faces of `refused` are left out with their reasons. A solid that loses a
/// face or an edge join is written as a sheet.
fn brep_pieces(
    ctx: &DecodeContext<'_>,
    compounds: &convert::CompoundIndex<'_>,
    scope: &BrepScope,
    ranged: &CadIr,
    refused: &BTreeMap<String, String>,
) -> Result<(Vec<BrepScope>, convert::ScopeFindings), CodecError> {
    use cadmpeg_ir::topology::BodyKind;

    let convert::ConvertedScope { mut ir, findings } =
        convert::convert_scope(ctx, compounds, ranged, refused)?;
    if !findings.dropped.is_empty() || !findings.unjoined.is_empty() {
        for body in &mut ir.geometry.bodies {
            if body.kind == BodyKind::Solid {
                body.kind = BodyKind::Sheet;
            }
        }
    }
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
        return Ok((vec![piece], findings));
    };
    let index = TopologyIndex::new(&ir);
    let components = face_components(&ir);
    let single = components.len() == 1;
    let pieces = components
        .into_iter()
        .map(|faces| {
            let identity = if single {
                scope.identity.clone()
            } else {
                faces[0].id.as_str().to_owned()
            };
            brep_scope(&ir, &index, identity, body, region, &shell.id, &faces)
        })
        .collect();
    Ok((pieces, findings))
}

/// The faces of `source` with a coedge on an edge that `ranged` states a
/// parameter range for and `source` does not.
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
    let loop_faces = source
        .geometry
        .loops
        .iter()
        .map(|loop_| (loop_.id.as_str(), loop_.face.as_str()))
        .collect::<BTreeMap<_, _>>();
    source
        .geometry
        .coedges
        .iter()
        .filter(|coedge| edges.contains(coedge.edge.as_str()))
        .filter_map(|coedge| loop_faces.get(coedge.owner_loop.as_str()))
        .map(|face| (*face).to_owned())
        .collect()
}

/// The losses of the open-edge ranges `ranges` states in `scope`
/// ([`range_open_edges`]), for the vertices and edges that `pieces` write; an
/// edge is written where its copy for one of its uses, or a piece of it or of
/// such a copy, is.
fn range_losses(
    ranges: &EdgeRangePlan,
    scope: &BrepScope,
    pieces: &[BrepScope],
    split: &[convert::EdgeSplit],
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
    let is_edge = |id: &str, edge: &str| {
        id.strip_prefix(edge)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(".on-"))
    };
    let edge_written = |edge: &str| {
        written_edges.iter().any(|id| is_edge(id, edge))
            || split.iter().any(|split| {
                is_edge(&split.edge, edge)
                    && split
                        .pieces
                        .iter()
                        .any(|piece| written_edges.contains(piece.as_str()))
            })
    };
    for (vertex, tolerance) in &ranges.widened {
        if written_vertices.contains(vertex.as_str()) {
            losses.push(RhinoLossCode::VertexToleranceWidened.note(format!(
                "vertex {vertex} of {}: tolerance raised to {:.6}, its distance from the end \
                 of an edge's curve",
                scope.identity,
                tolerance.get()
            )));
        }
    }
    for (edge, [first, last]) in &ranges.assumed_arcs {
        if edge_written(edge.as_str()) {
            losses.push(RhinoLossCode::WriterEdgeRangeAssumed.note(format!(
                "edge {edge} of {}: its curve passes a vertex of the edge on two arcs; the \
                 edge runs from {first:.6} to {last:.6} on it, the shortest arc the writer \
                 can state that passes neither vertex between its ends",
                scope.identity
            )));
        }
    }
    let off_curve = ranges
        .off_curve
        .iter()
        .filter(|(edge, _)| edge_written(edge.as_str()))
        .map(|(edge, off)| {
            format!(
                "edge {edge} ({})",
                off.iter()
                    .map(|(vertex, distance)| format!(
                        "vertex {vertex} lies {distance:.6} off its curve"
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect::<Vec<_>>();
    if !off_curve.is_empty() {
        losses.push(record_invalid(
            cadmpeg_ir::schema::EntityKind::Edge,
            format!(
                "{} open edge(s) of {} are written with a vertex off their curve, ranged \
                 between the vertices' feet: {}",
                off_curve.len(),
                scope.identity,
                off_curve.join("; ")
            ),
        ));
    }
    losses
}

/// A Brep object record, the validation losses of its geometry, the trims of
/// its measured faces that leave their edges ([`model::TrimMiss`]), and its bbox.
type BrepRecord = (Vec<u8>, Vec<LossNote>, Vec<model::TrimMiss>, product::BBox);

/// The Breps one scope is written as, each with its object record or the
/// reason it has none, and the scope's findings.
struct ScopeWrite {
    pieces: Vec<(BrepScope, Result<BrepRecord, CodecError>)>,
    findings: convert::ScopeFindings,
    ranges: EdgeRangePlan,
}

/// The Breps of `scope` with their records ([`brep_pieces`], [`brep_record`]),
/// through the first piece a resource limit refuses. A face that uses an edge
/// only the open-edge plan ranges is left out, as it is without the plan,
/// where a trim of it lies off its edge curve or its coedge's vertices by more
/// than its trim tolerance ([`model::TrimMiss`]). The plan then leaves
/// unranged the edges that only left-out faces use, where every other edge it
/// ranged keeps its range.
fn scope_write(
    ctx: &DecodeContext<'_>,
    compounds: &convert::CompoundIndex<'_>,
    scope: &BrepScope,
    archive_version: RhinoArchiveVersion,
    style: materials::ObjectStyle,
    face_styles: &HashMap<String, materials::FaceStyle>,
) -> Result<ScopeWrite, CodecError> {
    let (first, first_ranges) = range_open_edges(ctx, &scope.ir, &BTreeSet::new())?;
    let ranging = faces_on_ranged_edges(&scope.ir, &first);
    let first_ranged = ranged_edges(&first);
    let mut refused = BTreeMap::<String, String>::new();
    loop {
        let replanned;
        let (ranged, ranges) = if refused.is_empty() {
            (&*first, first_ranges.clone())
        } else {
            let held = edges_only_of(&scope.ir, &refused.keys().cloned().collect());
            let (ranged, ranges) = range_open_edges(ctx, &scope.ir, &held)?;
            let kept = ranged_edges(&ranged);
            if first_ranged
                .iter()
                .all(|edge| held.contains(edge) || kept.contains(edge))
            {
                replanned = ranged;
                (&*replanned, ranges)
            } else {
                (&*first, first_ranges.clone())
            }
        };
        let (pieces, findings) = brep_pieces(ctx, compounds, scope, ranged, &refused)?;
        let pieces = pieces
            .into_iter()
            .map(|piece| {
                match brep_record(ctx, &piece, archive_version, &ranging, style, face_styles) {
                    Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                    record => Ok((piece, record)),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let before = refused.len();
        for (_, record) in &pieces {
            let Ok((_, _, misses, _)) = record else {
                continue;
            };
            for miss in misses {
                refused
                    .entry(miss.face.clone())
                    .or_insert_with(|| miss.reason.clone());
            }
        }
        if refused.len() == before {
            return Ok(ScopeWrite {
                pieces,
                findings,
                ranges,
            });
        }
    }
}

/// The ids of the edges of `ir` that state a parameter range.
fn ranged_edges(ir: &CadIr) -> BTreeSet<String> {
    ir.geometry
        .edges
        .iter()
        .filter(|edge| edge.param_range().is_some())
        .map(|edge| edge.id.as_str().to_owned())
        .collect()
}

/// The edges of `ir` whose every coedge lies on a face of `faces`.
fn edges_only_of(ir: &CadIr, faces: &BTreeSet<String>) -> BTreeSet<String> {
    if faces.is_empty() {
        return BTreeSet::new();
    }
    let loop_faces = ir
        .geometry
        .loops
        .iter()
        .map(|loop_| (loop_.id.as_str(), loop_.face.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut only = BTreeMap::<&str, bool>::new();
    for coedge in &ir.geometry.coedges {
        let on_refused = loop_faces
            .get(coedge.owner_loop.as_str())
            .is_some_and(|face| faces.contains(*face));
        *only.entry(coedge.edge.as_str()).or_insert(true) &= on_refused;
    }
    only.into_iter()
        .filter(|(_, only)| *only)
        .map(|(edge, _)| edge.to_owned())
        .collect()
}

/// The faces of `ir`, in sets joined through shared edges, each set in
/// arena order.
fn face_components(ir: &CadIr) -> Vec<Vec<&cadmpeg_ir::topology::Face>> {
    use std::collections::HashMap;

    let geometry = &ir.geometry;
    let loops = geometry
        .loops
        .iter()
        .map(|loop_| (loop_.id.as_str(), loop_))
        .collect::<HashMap<_, _>>();
    let coedges = geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge))
        .collect::<HashMap<_, _>>();
    let mut parent = (0..geometry.faces.len()).collect::<Vec<_>>();
    let root = |parent: &mut Vec<usize>, mut index: usize| {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    };
    let mut first_face = HashMap::<&str, usize>::new();
    for (index, face) in geometry.faces.iter().enumerate() {
        let edges = face
            .loops
            .stated()
            .filter_map(|id| loops.get(id.as_str()))
            .flat_map(|loop_| loop_.coedges())
            .filter_map(|id| coedges.get(id.as_str()))
            .map(|coedge| coedge.edge.as_str());
        for edge in edges {
            let other = *first_face.entry(edge).or_insert(index);
            let (left, right) = (root(&mut parent, index), root(&mut parent, other));
            parent[left.max(right)] = left.min(right);
        }
    }
    let mut components = Vec::<Vec<&cadmpeg_ir::topology::Face>>::new();
    let mut slots = HashMap::<usize, usize>::new();
    for (index, face) in geometry.faces.iter().enumerate() {
        let key = root(&mut parent, index);
        let slot = *slots.entry(key).or_insert_with(|| {
            components.push(Vec::new());
            components.len() - 1
        });
        components[slot].push(face);
    }
    components
}

/// The Brep object record of `scope`, the validation losses of its geometry,
/// and the trims of the faces of `measured` that leave their edges.
fn brep_record(
    ctx: &DecodeContext<'_>,
    scope: &BrepScope,
    archive_version: RhinoArchiveVersion,
    measured: &BTreeSet<String>,
    style: materials::ObjectStyle,
    face_styles: &HashMap<String, materials::FaceStyle>,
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
    let mut model =
        WritableModel::try_new(ctx, ir, measured, archive_version.uses_face_array_v2())?;
    model.losses.extend(dropped_tolerances);
    let bbox = product::BBox::from_points(model.vertices.iter().map(|vertex| vertex.point));
    let payload = brep_payload(ctx, &model, archive_version, face_styles)?;
    let body = model.body;
    let record = brep_object_record(
        &payload,
        &scope.identity,
        written_name(body.name.as_deref()),
        style,
    )?;
    Ok((record, model.losses, model.trim_misses, bbox))
}

/// The largest factor by which the linear part of `rows` stretches a
/// length: the square root of the largest eigenvalue of `AᵀA`, by power
/// iteration.
fn largest_stretch(rows: [[f64; 4]; 3]) -> f64 {
    let gram: [[f64; 3]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| (0..3).map(|k| rows[k][i] * rows[k][j]).sum())
    });
    let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let mut vector = gram
        .iter()
        .copied()
        .max_by(|left, right| norm(*left).total_cmp(&norm(*right)))
        .unwrap_or([1.0, 0.0, 0.0]);
    let mut value = norm(vector);
    for _ in 0..STRETCH_ITERATIONS {
        if !(value > 0.0 && value.is_finite()) {
            return value;
        }
        let unit = vector.map(|lane| lane / value);
        vector = std::array::from_fn(|i| (0..3).map(|j| gram[i][j] * unit[j]).sum());
        value = norm(vector);
    }
    value.sqrt()
}

/// The Brep piece `ir` with its body placement applied: 3DM holds a Brep in
/// model coordinates. Points and NURBS poles are mapped. A rigid placement
/// keeps lines and planes. Any other placement writes a line as the
/// degree-1 NURBS curve over the same range, and a plane with the
/// orthonormal frame of its mapped axes, whose faces then take the
/// projections of their edges as trims; tolerances grow by the largest
/// stretch, and a reflection reverses each face. A tolerance that grows past
/// the finite range is left out, with the loss that names its records.
fn placed_brep(
    ir: &CadIr,
    transform: cadmpeg_ir::transform::Transform,
) -> Result<(CadIr, Option<LossNote>), CodecError> {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let orientation = transform
        .orientation()
        .filter(|sign| *sign != 0.0)
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "the body placement is singular, and a 3DM Brep holds no placement".into(),
            )
        })?;
    let rigid = transform.is_proper_rigid();
    let unplaceable =
        || CodecError::NotImplemented("the placed body leaves the finite range".into());
    let point = |point: cadmpeg_ir::units::FinitePoint3| {
        transform.apply_point(point.get()).ok_or_else(unplaceable)
    };
    let direction = |direction: cadmpeg_ir::units::UnitVector3| {
        transform
            .apply_unit_normal(direction)
            .ok_or_else(unplaceable)
    };
    let linear = |vector: cadmpeg_ir::math::Vector3| {
        transform
            .apply_vector(vector)
            .map(|vector| *vector.as_raw())
            .ok_or_else(unplaceable)
    };
    let mut placed = ir.clone();
    placed.geometry.bodies[0].transform = None;
    let geometry = &mut placed.geometry;
    for record in &mut geometry.points {
        record.set_position(point(record.position())?);
    }
    for curve in &mut geometry.curves {
        match &mut curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) if rigid => {
                *line = cadmpeg_ir::geometry::analytic::LineCurve::new(
                    point(line.origin())?,
                    direction(line.direction())?,
                );
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                nurbs.try_map_control_points(|_, pole| point(pole))?;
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
                    cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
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
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) if rigid => {
                let frame = cadmpeg_ir::units::OrthonormalFrame3::from_units(
                    direction(*plane.frame().axis())?,
                    direction(*plane.frame().reference())?,
                )
                .ok_or_else(unplaceable)?;
                *plane = cadmpeg_ir::geometry::analytic::PlaneSurface::new(
                    point(plane.origin())?,
                    frame,
                );
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
                let reference = cadmpeg_ir::units::UnitVector3::normalized(linear(
                    *plane.frame().reference().as_raw(),
                )?)
                .ok_or_else(unplaceable)?;
                let mapped = linear(*plane.frame().binormal().as_raw())?;
                let along = mapped.dot(*reference.as_raw());
                let r = *reference.as_raw();
                let binormal =
                    cadmpeg_ir::units::UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
                        mapped.x - along * r.x,
                        mapped.y - along * r.y,
                        mapped.z - along * r.z,
                    ))
                    .ok_or_else(unplaceable)?;
                let axis = cadmpeg_ir::units::UnitVector3::normalized(r.cross(*binormal.as_raw()))
                    .ok_or_else(unplaceable)?;
                let frame = cadmpeg_ir::units::OrthonormalFrame3::from_units(axis, reference)
                    .ok_or_else(unplaceable)?;
                *plane = cadmpeg_ir::geometry::analytic::PlaneSurface::new(
                    point(plane.origin())?,
                    frame,
                );
                reframed.insert(surface.id.as_str().to_owned());
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                nurbs.try_map_control_points(|_, pole| point(pole))?;
            }
            _ => {
                return Err(CodecError::NotImplemented(format!(
                    "surface {} has no placed 3DM form",
                    surface.id.as_str()
                )))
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
    let mut unwritable = Vec::new();
    if !rigid {
        let stretch = largest_stretch(transform.affine_rows());
        let mut grow = |id: &str, tolerance: &mut Option<cadmpeg_ir::scalar::PositiveLength>| {
            if let Some(value) = *tolerance {
                *tolerance = cadmpeg_ir::scalar::PositiveLength::new(value.get() * stretch);
                if tolerance.is_none() {
                    unwritable.push(id.to_owned());
                }
            }
        };
        for edge in &mut geometry.edges {
            grow(edge.id.as_str(), &mut edge.tolerance);
        }
        for vertex in &mut geometry.vertices {
            grow(vertex.id.as_str(), &mut vertex.tolerance);
        }
        for face in &mut geometry.faces {
            grow(face.id.as_str(), &mut face.tolerance);
        }
    }
    if orientation < 0.0 {
        for face in &mut geometry.faces {
            face.sense = match face.sense {
                cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
                cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
            };
        }
        reverse_loops(geometry)?;
    }
    let loss = value_unwritable(
        "Rhino",
        "writes these records without their tolerance, which the body placement scales past \
         the finite range",
        unwritable,
    );
    Ok((placed, loss))
}

/// Reverses each loop of `geometry`: the ring order, each coedge's sense, and
/// each coedge's pcurve uses, which keep their pcurve interval in the other
/// direction. A reflection turns a loop the other way about its face's
/// oriented normal. A use whose interval is not derivable is dropped with its
/// pcurve: a plane face takes the trim from its edge, and a NURBS face then
/// refuses the coedge.
fn reverse_loops(geometry: &mut cadmpeg_ir::document::Topology) -> Result<(), CodecError> {
    let edge_ranges = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((edge.id.as_str(), edge.param_range()?.get())))
        .collect::<std::collections::HashMap<_, _>>();
    let pcurves = geometry
        .pcurves
        .iter()
        .map(|pcurve| (pcurve.id.as_str(), pcurve))
        .collect::<std::collections::HashMap<_, _>>();
    let uses = geometry
        .coedges
        .iter()
        .map(|coedge| {
            let edge_range = edge_ranges.get(coedge.edge.as_str()).copied();
            coedge
                .pcurves
                .iter()
                .filter_map(|use_| {
                    let Some(pcurve) = pcurves.get(use_.pcurve.as_str()) else {
                        return Some(use_.clone());
                    };
                    let [start, end] = convert::use_interval(use_, pcurve, edge_range).ok()?;
                    let range =
                        cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new([
                            end, start,
                        ])
                        .ok()?;
                    Some(cadmpeg_ir::topology::PcurveUse {
                        parameter_range: Some(range),
                        ..use_.clone()
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for (coedge, uses) in geometry.coedges.iter_mut().zip(uses) {
        coedge.sense = match coedge.sense {
            cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
            cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
        };
        coedge.pcurves = uses;
    }
    let used = geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .chain(geometry.loops.iter().flat_map(|loop_| {
            loop_
                .anchored_vertex_uses()
                .iter()
                .flat_map(|vertex| vertex.pcurves.iter().map(|use_| use_.pcurve.clone()))
                .chain(
                    loop_
                        .singular_vertex()
                        .into_iter()
                        .flat_map(|(_, uses)| uses.iter().map(|use_| use_.pcurve.clone())),
                )
        }))
        .collect::<BTreeSet<_>>();
    geometry.pcurves.retain(|pcurve| used.contains(&pcurve.id));
    for loop_ in &mut geometry.loops {
        let old = loop_.coedges().to_vec();
        if old.is_empty() {
            continue;
        }
        let vertex_uses = loop_
            .anchored_vertex_uses()
            .iter()
            .map(|vertex| {
                let position = old.iter().position(|id| *id == vertex.after);
                cadmpeg_ir::topology::AnchoredVertexUse {
                    after: position.map_or_else(
                        || vertex.after.clone(),
                        |position| old[(position + 1) % old.len()].clone(),
                    ),
                    ..vertex.clone()
                }
            })
            .rev()
            .collect();
        let mut coedges = old;
        coedges.reverse();
        loop_.replace_ring(coedges, vertex_uses).map_err(|error| {
            CodecError::malformed(format_args!("loop {}: {error}", loop_.id.as_str()))
        })?;
    }
    Ok(())
}

/// The curve object record of the joined curve `curve`: one NURBS curve over
/// its domain.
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
    attributed_object_record_styled(4, class, &payload, id, None, style)
}

/// An object name as 3DM holds it: up to its first NUL character.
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
    attributed_object_record_styled(1, POINT_CLASS, &payload, identity, name, style)
}

fn prepare_write(
    ir: &CadIr,
    archive_version: RhinoArchiveVersion,
    unjoined: &BTreeSet<&str>,
    ctx: &DecodeContext<'_>,
    schedule: Schedule,
) -> Result<WritePlan, CodecError> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::BodyKind;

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
    let geometry = &ir.geometry;
    let (breps, splits) = brep_scopes(ir, unjoined, schedule);
    let mut held = BTreeSet::new();
    let mut topology_points = BTreeSet::new();
    let mut topology_curves = BTreeSet::new();
    let mut topology_surfaces = BTreeSet::new();
    for scope in &breps {
        held.extend(scope.held.iter().map(String::as_str));
        topology_points.extend(scope.points.iter().map(String::as_str));
        topology_curves.extend(scope.curves.iter().map(String::as_str));
        topology_surfaces.extend(scope.surfaces.iter().map(String::as_str));
    }
    let compounds = convert::CompoundIndex::new(ir);
    let components = compounds.components(topology_curves.iter().copied().collect::<Vec<_>>());
    topology_curves.extend(components);
    let general = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::General)
        .map(|body| (body, general_scope(ir, body)))
        .collect::<Vec<_>>();
    for (_, scope) in &general {
        held.extend(scope.held.iter().copied());
        topology_points.extend(scope.points.iter().copied());
    }

    let mut materials = materials::MaterialPlan::prepare(ir)?;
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
        let body_id = body.id.as_str();
        let owner_def = product_plan.body_owner(body_id);
        let faces = scope.ir.geometry.faces.iter().collect::<Vec<_>>();
        let (mut style, face_styles) = materials.brep_style(
            &scope.identity,
            body_id,
            owner_def,
            body.color,
            body.visible,
            &faces,
        )?;
        style.idef_member = product_plan.is_idef_body(body_id);
        brep_styles.push((style, face_styles));
    }
    let brep_inputs = breps.iter().zip(&brep_styles).collect::<Vec<_>>();
    let scope_writes = ordered::map_until_error(
        schedule,
        ctx,
        &brep_inputs,
        |ctx, (scope, (style, face_styles))| {
            scope_write(ctx, &compounds, scope, archive_version, *style, face_styles)
        },
    );
    for (scope, write) in breps.iter().zip(scope_writes) {
        let ScopeWrite {
            pieces,
            findings: scope_findings,
            ranges,
        } = write?;
        records.omitted.extend(scope_findings.dropped);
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
            let Some((record, findings, _, bbox)) = records.admit(&piece.identity, built)? else {
                continue;
            };
            records.file.write_all(&record)?;
            product_plan.record_body_object(
                piece.ir.geometry.bodies[0].id.as_str(),
                object_uuid(&piece.identity),
                bbox,
            );
            losses.extend(findings);
            let name = piece.ir.geometry.bodies[0].name.as_deref();
            if name != written_name(name) {
                cut_names.push(piece.identity.clone());
            }
            written_pieces.push(piece);
        }
        let scope_pieces = &written_pieces[first_written..];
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
            &ranges,
            scope,
            scope_pieces,
            &scope_findings.split,
        ));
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
    for point in geometry.points.iter().filter(|point| {
        !topology_points.contains(point.id.as_str()) && !is_support(point.source_object.as_ref())
    }) {
        let style = materials.object_style(
            &materials::TargetKey::Point(point.id.as_str().to_owned()),
            None,
            None,
            None,
        );
        let built = point_record(point.position().get(), point.id.as_str(), None, style);
        if let Some(record) = records.admit(point.id.as_str(), built)? {
            records.file.write_all(&record)?;
        }
    }
    let mut tolerant_vertices = Vec::new();
    for (body, scope) in &general {
        let mut style = materials.object_style(
            &materials::TargetKey::Body(body.id.as_str().to_owned()),
            product_plan.body_owner(body.id.as_str()),
            body.color,
            body.visible,
        );
        style.idef_member = product_plan.is_idef_body(body.id.as_str());
        let built = point_group(ir, body, scope).and_then(|group| {
            let name = written_name(body.name.as_deref());
            let bbox = product::BBox::from_points(group.points.iter().copied());
            let record = if let [point] = group.points.as_slice() {
                point_record(*point, body.id.as_str(), name, style)?
            } else {
                attributed_object_record_styled(
                    2,
                    POINT_CLOUD_CLASS,
                    &point_cloud_payload(&group.points)?,
                    body.id.as_str(),
                    name,
                    style,
                )?
            };
            Ok((record, group.tolerant_vertices, bbox))
        });
        let Some((record, vertices, bbox)) = records.admit(body.id.as_str(), built)? else {
            continue;
        };
        records.file.write_all(&record)?;
        product_plan.record_body_object(body.id.as_str(), object_uuid(body.id.as_str()), bbox);
        tolerant_vertices.extend(vertices);
        if body.name.as_deref() != written_name(body.name.as_deref()) {
            cut_names.push(body.id.as_str().to_owned());
        }
    }
    let free = geometry
        .curves
        .iter()
        .filter(|curve| {
            !topology_curves.contains(curve.id.as_str())
                && !is_support(curve.source_object.as_ref())
        })
        .collect::<Vec<_>>();
    let joined = free
        .iter()
        .map(|curve| curve.id.as_str())
        .filter(|id| compounds.is_joined(id))
        .collect::<Vec<_>>();
    let nested = compounds.components(joined.iter().copied());
    let free_by_id = free
        .iter()
        .map(|curve| (curve.id.as_str(), *curve))
        .collect::<std::collections::HashMap<_, _>>();
    let mut pending = joined
        .iter()
        .rev()
        .copied()
        .filter(|id| !nested.contains(id))
        .collect::<Vec<_>>();
    let mut covered = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !covered.insert(id) {
            continue;
        }
        let Some(curve) = free_by_id.get(id).copied() else {
            continue;
        };
        let style = materials.object_style(
            &materials::TargetKey::Curve(id.to_owned()),
            None,
            None,
            None,
        );
        match joined_curve_record(ctx, &compounds, curve, style) {
            Ok(record) => {
                records.file.write_all(&record)?;
                written_carriers.insert(id);
                covered.extend(compounds.components([id]));
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                losses.push(RhinoLossCode::WriterCurveSplit.note(format!(
                    "{id} is written as a curve object for each of its pieces: {error}"
                )));
                pending.extend(compounds.joined_components(id).into_iter().rev());
            }
        }
    }
    let mut deflected = Vec::new();
    for curve in free
        .iter()
        .copied()
        .filter(|curve| !covered.contains(curve.id.as_str()))
    {
        let style = materials.object_style(
            &materials::TargetKey::Curve(curve.id.as_str().to_owned()),
            None,
            None,
            None,
        );
        let built = WritableObjectCurve::try_new(curve)
            .and_then(|writable| writable.payload())
            .and_then(|(class, payload)| {
                attributed_object_record_styled(4, class, &payload, curve.id.as_str(), None, style)
            });
        let Some(record) = records.admit(curve.id.as_str(), built)? else {
            continue;
        };
        records.file.write_all(&record)?;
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
    for surface in geometry
        .surfaces
        .iter()
        .filter(|surface| !topology_surfaces.contains(surface.id.as_str()))
    {
        let style = materials.object_style(
            &materials::TargetKey::Surface(surface.id.as_str().to_owned()),
            None,
            None,
            None,
        );
        let built = WritableFaceSurface::try_new(surface)
            .and_then(WritableFaceSurface::payload)
            .and_then(|(class, payload)| {
                attributed_object_record_styled(
                    8,
                    class,
                    &payload,
                    surface.id.as_str(),
                    None,
                    style,
                )
            });
        if let Some(record) = records.admit(surface.id.as_str(), built)? {
            records.file.write_all(&record)?;
            written_carriers.insert(surface.id.as_str());
        }
    }
    let withheld = withheld_body_meshes(ir);
    let mut unbound = Vec::new();
    for mesh in ir.model.tessellations.iter().filter(|mesh| {
        !withheld.contains(mesh.id.as_str())
            && !matches!(
                mesh.of,
                cadmpeg_ir::tessellation::Meshed::Presentation { .. }
            )
    }) {
        let (own_name, own_color, own_visible) = match &mesh.of {
            cadmpeg_ir::tessellation::Meshed::Definition {
                name,
                color,
                visible,
                ..
            } => (
                name.as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str),
                *color,
                *visible,
            ),
            _ => (None, None, None),
        };
        let written_mesh_name = written_name(own_name);
        let mut style = materials.object_style(
            &materials::TargetKey::Tessellation(mesh.id.as_str().to_owned()),
            product_plan.mesh_owner(mesh.id.as_str()),
            own_color,
            own_visible,
        );
        style.idef_member = product_plan.is_idef_mesh(mesh.id.as_str());
        let bbox = product::BBox::from_points(mesh.vertices().iter().map(|point| point.get()));
        let built = check_mesh(mesh).and_then(|admission| {
            let payload = mesh_payload(
                &MeshRows::of(mesh, &admission.channels, &admission.vertex_colors),
                archive_version,
            )?;
            Ok((
                mesh_object_record(&payload, mesh.id.as_str(), written_mesh_name, style)?,
                admission.omitted,
            ))
        });
        let Some((record, omitted)) = records.admit(mesh.id.as_str(), built)? else {
            continue;
        };
        records.file.write_all(&record)?;
        product_plan.record_mesh_object(mesh.id.as_str(), object_uuid(mesh.id.as_str()), bbox);
        if own_name != written_mesh_name {
            cut_names.push(mesh.id.as_str().to_owned());
        }
        if !omitted.is_empty() {
            losses.push(RhinoLossCode::WriterMeshDataOmitted.note(format!(
                "mesh {} is written without its {}, which a 3DM mesh does not hold",
                mesh.id,
                omitted.join(", ")
            )));
        }
        if mesh.of.body().is_some() {
            unbound.push(mesh.id.as_str().to_owned());
        }
    }

    let cage_owners = subd::cage_owners(ir);
    let mut unheld_cage_content = std::collections::BTreeMap::<_, Vec<&str>>::new();
    let mut shared_cage_bodies = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    let mut control_meshes = Vec::new();
    let mut reduced_cages = Vec::new();
    let mut fanned_cages = Vec::new();
    let mut quantized_cages = Vec::new();
    for surface in &geometry.subds {
        let owner = cage_owners.get(surface.id.as_str());
        let body = owner.map(|owner| owner.body);
        let identity = match owner {
            Some(owner) if !owner.shared => owner.body.id.as_str(),
            _ => surface.id.as_str(),
        };
        let name = body.and_then(|body| written_name(body.name.as_deref()));
        let named = match owner {
            Some(owner) => format!("cage {} of body {}", surface.id, owner.body.id),
            None => surface.id.as_str().to_owned(),
        };
        let style = if let Some(body) = body {
            let body_id = body.id.as_str();
            let mut style = materials.object_style(
                &materials::TargetKey::Body(body_id.to_owned()),
                product_plan.body_owner(body_id),
                body.color,
                body.visible,
            );
            style.idef_member = product_plan.is_idef_body(body_id);
            style
        } else {
            materials::ObjectStyle::default()
        };
        let built = cage_record(surface, body, identity, name, style, archive_version);
        let Some(written) = records.admit(&named, built)? else {
            continue;
        };
        records.file.write_all(&written.record)?;
        if let Some(owner) = owner {
            product_plan.record_body_object(
                owner.body.id.as_str(),
                object_uuid(identity),
                written.bbox,
            );
        }
        if written.fanned {
            fanned_cages.push(surface.id.as_str());
        }
        if written.quantized {
            quantized_cages.push(surface.id.as_str());
        }
        for content in written.unheld {
            unheld_cage_content
                .entry(content)
                .or_default()
                .push(surface.id.as_str());
        }
        if let Some(owner) = owner {
            if owner.body.name.as_deref() != name {
                cut_names.push(identity.to_owned());
            }
        }
        if written.form == subd::CageForm::ControlMesh {
            control_meshes.push(named);
            continue;
        }
        if surface.scheme == cadmpeg_ir::SubdScheme::TSpline {
            reduced_cages.push(named);
        }
        let Some(owner) = owner else {
            continue;
        };
        held.extend([owner.body.id.as_str(), owner.region, owner.shell]);
        if owner.shared {
            shared_cage_bodies
                .entry(owner.body.id.as_str())
                .or_default()
                .push(surface.id.as_str());
        }
    }
    losses.extend(RhinoLossCode::WriterSubdControlMesh.listed(
        "writes these T-spline cages as meshes of their control nets, which hold the name, \
         color, and visibility of each body, without their bodies, subdivision rule, edge \
         sharpness, vertex tags, symmetries, secondary grips, and knot intervals",
        control_meshes,
    ));
    losses.extend(RhinoLossCode::WriterSubdControlMesh.listed(
        "writes each control-net face of more than four sides of these cages as a fan of \
         triangles from its first corner",
        fanned_cages,
    ));
    losses.extend(RhinoLossCode::WriterTsplineReduced.listed(
        "writes these T-spline cages as Catmull-Clark ON_SubD objects without their edge knot \
         intervals and user knots; the Catmull-Clark limit surface differs from the T-spline \
         limit surface where knot intervals are unequal, at T-junctions, and at the G1 caps \
         around extraordinary vertices",
        reduced_cages,
    ));
    if !quantized_cages.is_empty() {
        losses.push(RhinoLossCode::MeshVertexPrecisionReduced.note(format!(
            "archive version 50 stores mesh vertices as f32, and the control nets of these \
             cages are written as meshes: {}",
            quantized_cages.join(", ")
        )));
    }
    for (content, cages) in unheld_cage_content {
        losses.extend(RhinoLossCode::WriterSubdContentOmitted.listed(content.reason(), cages));
    }
    for (body, cages) in shared_cage_bodies {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "body {body} is written as separate objects, one for each of its cages and one for \
             its other content: {}",
            cages.join(", ")
        )));
    }

    let instance_definitions = product_plan.emit_references_and_definitions(
        ir,
        archive_version,
        &mut materials,
        &mut records,
    )?;
    let material_records = materials.encode_records(archive_version)?;
    losses.extend(materials.into_losses(ir));
    losses.extend(product_plan.into_losses());

    for (body, pieces) in splits {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "body {body} is written as {} Brep objects, one for each of its shells or of the \
             faces of a region that does not state every shell or face: {}",
            pieces.len(),
            pieces.join(", ")
        )));
    }
    for (id, pieces) in parts {
        losses.push(RhinoLossCode::WriterBodySplit.note(format!(
            "{id} is written as {} Brep objects, one for each edge-connected set of its written \
             faces: {}",
            pieces.len(),
            pieces.join(", ")
        )));
    }
    for (id, reason) in records.omitted {
        losses.push(RhinoLossCode::WriterRecordOmitted.note(format!(
            "{id} is not written, with the records only it uses: {reason}"
        )));
    }
    let unheld = [
        geometry
            .bodies
            .iter()
            .map(|record| record.id.as_str())
            .collect::<Vec<_>>(),
        geometry
            .regions
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .shells
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .faces
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .loops
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .coedges
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .edges
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .vertices
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
        geometry
            .pcurves
            .iter()
            .map(|record| record.id.as_str())
            .collect(),
    ]
    .into_iter()
    .flatten()
    .filter(|id| !held.contains(id))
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
        cut_names,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these free vertices as points without their tolerance",
        tolerant_vertices,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these polylines as degree-1 NURBS curves without their chordal deflection",
        deflected,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these meshes as standalone objects without their body binding",
        unbound,
    ));
    losses.extend(RhinoLossCode::WriterValueOmitted.listed(
        "writes these NURBS carriers without their periodic flag, which 3DM derives from the \
         knot vector",
        periodic_flags_changed(ir, &written_carriers),
    ));
    Ok(WritePlan {
        materials: material_records,
        instance_definitions,
        records: records.file,
        angular,
        losses,
    })
}

/// A cage's object record, how it holds the cage, the cage content it does
/// not hold, and whether its control net is fanned or quantized.
struct CageRecord {
    record: Vec<u8>,
    bbox: product::BBox,
    form: subd::CageForm,
    unheld: Vec<subd::Unheld>,
    fanned: bool,
    quantized: bool,
}

/// The object record of `surface`, which `body` holds, with the attributes
/// of `body` under `identity` and `name`.
fn cage_record(
    surface: &cadmpeg_ir::subd::SubdSurface,
    body: Option<&cadmpeg_ir::topology::Body>,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
    archive_version: RhinoArchiveVersion,
) -> Result<CageRecord, CodecError> {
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
        return Ok(CageRecord {
            record,
            bbox,
            form,
            unheld,
            fanned: false,
            quantized: false,
        });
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
    Ok(CageRecord {
        record,
        bbox,
        form,
        unheld,
        fanned: !proxied && mesh.fanned,
        quantized: !proxied
            && !archive_version.stores_mesh_vertices_as_f64()
            && quantizes(&rows.vertices),
    })
}

/// The written NURBS curves, surfaces, and pcurves whose periodic flag
/// differs from the one 3DM derives from their knot vector.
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

/// The ids of the records of the native `rhino` namespace that the archive
/// this writer writes does not regenerate: the byte spans and document
/// settings, the generated comment and the opaque records it names, one
/// default layer, default object presentations, and unknowns that link
/// written objects are regenerated.
fn omitted_native_records(namespace: &cadmpeg_ir::NativeNamespace) -> Vec<String> {
    let arenas = namespace.arenas();
    let generated_comment = arenas.get("opaque_records").is_some_and(|records| {
        records.iter().any(|record| {
            record.id() == "rhino:source:opaque#comment"
                && record.fields().is_ok_and(|fields| {
                    json_str(&fields, "typecode") == Some("0x00000001")
                        && json_str(&fields, "data") == Some("AQAAAAcAAAAAAAAAY2FkbXBlZw==")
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
        "layers" => one_layer && default_native_layer(record),
        "object_presentation" => default_native_presentation(record),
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

fn default_native_layer(record: &cadmpeg_ir::NativeRecord) -> bool {
    let Ok(fields) = record.fields() else {
        return false;
    };
    let fields = &fields;
    json_i64(fields, "archive_index") == Some(0)
        && json_i64(fields, "linetype_index") == Some(-1)
        && json_i64(fields, "material_index") == Some(-1)
        && json_str(fields, "name") == Some("Default")
        && json_bool(fields, "visible") == Some(true)
        && json_bool(fields, "locked") == Some(false)
        && json_array_empty(fields, "rendering_materials")
        && json_array_empty_or_missing(fields, "per_viewport_settings")
}

fn default_native_presentation(record: &cadmpeg_ir::NativeRecord) -> bool {
    let Ok(fields) = record.fields() else {
        return false;
    };
    let fields = &fields;
    json_i64(fields, "layer_index") == Some(0)
        && json_i64(fields, "material_index") == Some(-1)
        && json_i64(fields, "linetype_index") == Some(-1)
        && json_i64(fields, "hatch_pattern_index") == Some(-1)
        && json_i64(fields, "object_mode") == Some(0)
        && json_str(fields, "name") == Some("")
        && json_str(fields, "url") == Some("")
        && json_bool(fields, "visible") == Some(true)
        && json_array_empty(fields, "group_indexes")
        && json_array_empty(fields, "display_materials")
        && json_array_empty(fields, "rendering_materials")
        && json_array_empty_or_missing(fields, "rendering_mappings")
        && fields.get("casts_shadows").is_none()
        && fields.get("receives_shadows").is_none()
        && fields.get("advanced_texture_preview").is_none()
        && fields.get("custom_render_mesh").is_none()
        && fields.get("mesh_modifiers").is_none()
        && json_array_empty(fields, "clipping_plane_uuids")
        && json_array_empty_or_missing(fields, "user_strings")
        && json_array_empty_or_missing(fields, "attribute_user_strings")
}

type NativeFields = serde_json::Map<String, serde_json::Value>;

fn json_i64(fields: &NativeFields, name: &str) -> Option<i64> {
    fields.get(name)?.as_i64()
}

fn json_str<'a>(fields: &'a NativeFields, name: &str) -> Option<&'a str> {
    fields.get(name)?.as_str()
}

fn json_bool(fields: &NativeFields, name: &str) -> Option<bool> {
    fields.get(name)?.as_bool()
}

fn json_array_empty(fields: &NativeFields, name: &str) -> bool {
    fields
        .get(name)
        .and_then(serde_json::Value::as_array)
        .is_some_and(Vec::is_empty)
}

fn json_array_empty_or_missing(fields: &NativeFields, name: &str) -> bool {
    fields
        .get(name)
        .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
}

fn brep_payload(
    ctx: &DecodeContext<'_>,
    model: &WritableModel<'_>,
    archive_version: RhinoArchiveVersion,
    face_styles: &HashMap<String, materials::FaceStyle>,
) -> Result<BrepPayload, CodecError> {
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
    let vertices = model
        .vertices
        .iter()
        .enumerate()
        .map(|(index, vertex)| {
            let incident =
                wire_indexes(model.edges.iter().enumerate().flat_map(|(position, edge)| {
                    [edge.start, edge.end]
                        .into_iter()
                        .filter(move |endpoint| *endpoint == index)
                        .map(move |_| position)
                }))?;
            let mut record = wire_index(index)?.to_le_bytes().to_vec();
            for value in [vertex.point.x, vertex.point.y, vertex.point.z] {
                record.extend(value.to_le_bytes());
            }
            record.extend(indexes(&incident)?);
            record.extend(
                vertex
                    .source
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
            let face = &model.faces[loop_.face];
            let mut record = wire_index(index)?.to_le_bytes().to_vec();
            record.extend(indexes(&wire_indexes(loop_.coedges.iter().copied())?)?);
            record.extend(
                brep_loop_type(
                    face.source.loop_role(&loop_.source.id),
                    face.loops.first() == Some(&index),
                )
                .to_le_bytes(),
            );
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
    )?);
    let min = model.vertices.iter().fold([f64::INFINITY; 3], |a, vertex| {
        let p = vertex.point;
        [a[0].min(p.x), a[1].min(p.y), a[2].min(p.z)]
    });
    let max = model
        .vertices
        .iter()
        .fold([f64::NEG_INFINITY; 3], |a, vertex| {
            let p = vertex.point;
            [a[0].max(p.x), a[1].max(p.y), a[2].max(p.z)]
        });
    for value in min.into_iter().chain(max) {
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
    Ok(BrepPayload {
        body: payload,
        direct,
    })
}

/// The 3DM trim type of a trim with no edge whose ends meet at one vertex.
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

fn brep_loop_type(role: LoopBoundaryRole, first_on_face: bool) -> i32 {
    match role {
        LoopBoundaryRole::Outer => 1,
        LoopBoundaryRole::Inner => 2,
        LoopBoundaryRole::Unspecified if first_on_face => 1,
        LoopBoundaryRole::Unspecified => 2,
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
        cadmpeg_ir::math::Vector3::new(delta.x / scale, delta.y / scale, delta.z / scale)
    };
    let mut correction = 0.0;
    let mut volume6 = 0.0;
    for loop_ in &model.loops {
        let sign = if model.faces[loop_.face].source.sense == cadmpeg_ir::topology::Sense::Reversed
        {
            -1.0
        } else {
            1.0
        };
        let ring = loop_
            .coedges
            .iter()
            .map(|coedge| model.vertices[model.endpoints(*coedge).0].point)
            .collect::<Vec<_>>();
        if let Some(origin) = ring.first() {
            for triangle in ring[1..].windows(2) {
                let a = local(triangle[0]);
                let b = local(triangle[1]);
                let term = sign * local(*origin).dot(a.cross(b));
                let adjusted = term - correction;
                let total = volume6 + adjusted;
                correction = (total - volume6) - adjusted;
                volume6 = total;
            }
        }
    }
    if volume6 > 0.0 {
        1
    } else if volume6 < 0.0 {
        2
    } else {
        0
    }
}

fn close_point(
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
) -> Result<([u8; 16], Vec<u8>), CodecError> {
    Ok(match edge.curve {
        WritableEdgeCurve::Line(_) => {
            let (from, to) = if reversed {
                (edge.end, edge.start)
            } else {
                (edge.start, edge.end)
            };
            let from = vertices[from].point;
            let to = vertices[to].point;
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
                    let uv = plane_uv(point, origin, normal, u_axis);
                    point = cadmpeg_ir::math::Point3::new(uv[0], uv[1], 0.0);
                    cadmpeg_ir::units::FinitePoint3::new(point).ok_or_else(|| {
                        cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                            "control_points contains a non-finite point".into(),
                        )
                    })
                })
                .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
            if reversed {
                let sum = projected.knots()[usize::try_from(projected.degree()).map_err(|_| {
                    CodecError::Malformed("Rhino count exceeds address space".into())
                })?] + projected.knots()[projected.pole_count()];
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

/// The pcurve `pcurve` as a trim carrier over its own interval: its stated
/// range, else its NURBS knot domain, else `edge_domain`, the range of its
/// edge where the edge has a curve. A `reversed` carrier runs `pcurve`
/// backwards over the same interval.
fn admit_pcurve(
    edge_domain: Option<[f64; 2]>,
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
    reversed: bool,
) -> Result<WritablePcurve<'_>, CodecError> {
    let unsupported =
        |what: &str| CodecError::NotImplemented(format!("pcurve {} {what}", pcurve.id.as_str()));
    if pcurve.native_tail_flags().is_some() {
        return Err(unsupported("has tail flags"));
    }
    let knot_domain = match &pcurve.geometry {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => {
            let degree = usize::try_from(nurbs.degree())
                .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))?;
            let knots = nurbs.knots();
            match (knots.get(degree), knots.get(nurbs.pole_rows().count())) {
                (Some(lo), Some(hi)) => Some([*lo, *hi]),
                _ => None,
            }
        }
        _ => None,
    };
    let domain = pcurve
        .parameter_range()
        .map(cadmpeg_ir::units::FiniteVector::get)
        .or(knot_domain)
        .or(edge_domain)
        .ok_or_else(|| unsupported("states no parameter interval"))?;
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
            if curve.periodic() || knot_domain != Some(domain) {
                return Err(unsupported(
                    "is not a nonperiodic NURBS curve over its whole knot domain",
                ));
            }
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
            ))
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

/// Samples per knot span of a trim or of its edge curve.
const TRIM_SAMPLES_PER_SPAN: u32 = 16;
/// Golden-section steps that refine the closest edge parameter to a trim
/// sample.
const CLOSEST_POINT_STEPS: usize = 48;

/// The point of `edge`'s curve at `parameter`: a non-finite point as it is,
/// `None` where the curve has no point there.
fn edge_curve_point(
    ctx: &DecodeContext<'_>,
    edge: &WritableEdge<'_>,
    parameter: f64,
) -> Result<Option<cadmpeg_ir::math::Point3>, CodecError> {
    let parameter = FiniteReal::new(parameter)
        .ok_or_else(|| CodecError::malformed("non-finite edge sample parameter"))?;
    match edge.curve.point(ctx, parameter) {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => Ok(failure.non_finite()?),
    }
}

/// Parameters that split `domain` at `knots` into spans, each sampled
/// `TRIM_SAMPLES_PER_SPAN` times.
fn span_samples(domain: [f64; 2], knots: impl IntoIterator<Item = f64>) -> Vec<f64> {
    let mut breaks = vec![domain[0], domain[1]];
    breaks.extend(
        knots
            .into_iter()
            .filter(|value| *value > domain[0] && *value < domain[1]),
    );
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut samples = Vec::new();
    for span in breaks.windows(2) {
        for step in 0..TRIM_SAMPLES_PER_SPAN {
            let fraction = f64::from(step) / f64::from(TRIM_SAMPLES_PER_SPAN);
            if let Some(sample) = cadmpeg_ir::math::interpolate(span[0], span[1], fraction) {
                samples.push(sample.get());
            }
        }
    }
    samples.push(domain[1]);
    samples
}

/// Checks that an explicit pcurve, mapped through its NURBS surface, runs
/// along its edge curve from the coedge's start vertex to its end vertex,
/// and returns the finding where it does not. The pcurve and the edge are
/// parameterized independently: each trim sample is measured against the
/// closest point of the edge curve.
///
/// `face_tolerance` is the IR-stated tolerance `stated_write_tolerance`
/// gives. `edge_samples` holds the samples of `edge` once a trim along it
/// computed them.
fn validate_nurbs_trim(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    edge_samples: &std::cell::OnceCell<Option<EdgeSamples>>,
    ends: [cadmpeg_ir::math::Point3; 2],
    explicit: &WritablePcurve<'_>,
) -> Result<Option<String>, CodecError> {
    let inside_domain = surface_domain_test(surface)?;
    let pcurve = explicit.source;
    let ends = if explicit.reversed {
        [ends[1], ends[0]]
    } else {
        ends
    };
    if !explicit
        .domain_extent_points
        .iter()
        .all(|point| inside_domain(point.u, point.v))
    {
        return Ok(Some(format!(
            "pcurve {} leaves its NURBS surface parameter domain",
            pcurve.id.as_str()
        )));
    }
    let edge_samples = match edge_samples.get() {
        Some(samples) => samples,
        None => {
            let samples = EdgeSamples::of(ctx, edge)?;
            edge_samples.get_or_init(|| samples)
        }
    };
    let Some(edge_samples) = edge_samples else {
        return Ok(Some(format!(
            "edge curve {} cannot be evaluated over its edge domain",
            edge.curve_id
        )));
    };
    let pcurve_knots = match &pcurve.geometry {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => nurbs.knots().to_vec(),
        _ => Vec::new(),
    };
    let tolerance = trim_tolerance(face_tolerance, edge, pcurve);
    let mut closest_sample = 0;
    let mut sample_distances = Vec::new();
    let samples = span_samples(explicit.domain, pcurve_knots);
    let last = samples.len() - 1;
    for (index, parameter) in samples.into_iter().enumerate() {
        // A non-finite pcurve point fails the domain test.
        let uv = match cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            &pcurve.geometry,
            parameter,
        ) {
            Ok(uv) => uv.get(),
            Err(failure) => match failure.non_finite()? {
                Some(point) => point,
                None => {
                    return Ok(Some(format!(
                        "pcurve {} cannot be evaluated over its parameter interval",
                        pcurve.id.as_str()
                    )))
                }
            },
        };
        if !inside_domain(uv.u, uv.v) {
            return Ok(Some(format!(
                "pcurve {} leaves its NURBS surface parameter domain",
                pcurve.id.as_str()
            )));
        }
        // A non-finite surface point is measured as a finite one is.
        let mapped = match cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            surface,
            uv.u,
            uv.v,
        ) {
            Ok(point) => point.get(),
            Err(failure) => match failure.non_finite()? {
                Some(point) => point,
                None => {
                    return Ok(Some(format!(
                        "pcurve {} cannot be evaluated through its NURBS surface",
                        pcurve.id.as_str()
                    )))
                }
            },
        };
        let distance = closest_edge_distance(
            ctx,
            edge,
            edge_samples,
            mapped,
            tolerance,
            &mut closest_sample,
            &mut sample_distances,
        )?;
        if !distance.is_finite() || distance > tolerance {
            return Ok(Some(format!(
                "pcurve {} misses edge curve {} by {distance}",
                pcurve.id.as_str(),
                edge.curve_id
            )));
        }
        let end = if index == 0 {
            Some((ends[0], "start"))
        } else if index == last {
            Some((ends[1], "end"))
        } else {
            None
        };
        if let Some((vertex, which)) = end {
            let distance = cadmpeg_ir::math::Point3::distance(mapped, vertex);
            if !distance.is_finite() || distance > tolerance {
                return Ok(Some(format!(
                    "pcurve {} misses the {which} vertex of its coedge by {distance}",
                    pcurve.id.as_str()
                )));
            }
        }
    }
    Ok(None)
}

/// Whether a point `(u, v)` lies in the parameter domain of `surface`.
fn surface_domain_test(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> Result<impl Fn(f64, f64) -> bool, CodecError> {
    let degree = |degree: u32| {
        usize::try_from(degree)
            .map_err(|_| CodecError::Malformed("Rhino count exceeds address space".into()))
    };
    let u_domain = [
        surface.u_knots()[degree(surface.u_degree())?],
        surface.u_knots()[surface.u_count()],
    ];
    let v_domain = [
        surface.v_knots()[degree(surface.v_degree())?],
        surface.v_knots()[surface.v_count()],
    ];
    Ok(move |u: f64, v: f64| {
        cadmpeg_ir::math::parameter_in_domain(u, u_domain, EPS_WRITE_DEGENERATE)
            && cadmpeg_ir::math::parameter_in_domain(v, v_domain, EPS_WRITE_DEGENERATE)
    })
}

/// The tolerance a trim along `edge` is checked with: the largest of the face
/// tolerance, the edge tolerance and the fit tolerance of `pcurve`.
fn trim_tolerance(
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
) -> f64 {
    face_tolerance
        .max(
            edge.source
                .tolerance
                .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
        )
        .max(
            pcurve
                .fit_tolerance()
                .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        )
}

/// Whether `explicit`, mapped to model space through the plane
/// `(origin, normal, u_axis)`, runs along `edge` ([`trim_within`]).
fn planar_trim_within(
    ctx: &DecodeContext<'_>,
    (origin, normal, u_axis): (
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Vector3,
        cadmpeg_ir::math::Vector3,
    ),
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    edge_samples: &std::cell::OnceCell<Option<EdgeSamples>>,
    ends: [cadmpeg_ir::math::Point3; 2],
    explicit: &WritablePcurve<'_>,
) -> Result<bool, CodecError> {
    let v_axis = normal.cross(u_axis);
    trim_within(
        ctx,
        face_tolerance,
        edge,
        edge_samples,
        ends,
        explicit,
        |u, v| Ok(Some(origin.translated(u_axis, u).translated(v_axis, v))),
    )
}

/// Whether each sample of `explicit`, mapped to model space through `map`,
/// lies within the trim tolerance ([`trim_tolerance`]) of `edge`'s curve, and
/// its first and last samples within it of the coedge's start and end
/// vertices `ends`. Not where a sample cannot be evaluated or mapped.
fn trim_within(
    ctx: &DecodeContext<'_>,
    face_tolerance: f64,
    edge: &WritableEdge<'_>,
    edge_samples: &std::cell::OnceCell<Option<EdgeSamples>>,
    ends: [cadmpeg_ir::math::Point3; 2],
    explicit: &WritablePcurve<'_>,
    map: impl Fn(f64, f64) -> Result<Option<cadmpeg_ir::math::Point3>, CodecError>,
) -> Result<bool, CodecError> {
    let pcurve = explicit.source;
    let ends = if explicit.reversed {
        [ends[1], ends[0]]
    } else {
        ends
    };
    let edge_samples = match edge_samples.get() {
        Some(samples) => samples,
        None => {
            let samples = EdgeSamples::of(ctx, edge)?;
            edge_samples.get_or_init(|| samples)
        }
    };
    let Some(edge_samples) = edge_samples else {
        return Ok(false);
    };
    let reach = trim_tolerance(face_tolerance, edge, pcurve);
    let pcurve_knots = match &pcurve.geometry {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => nurbs.knots().to_vec(),
        _ => Vec::new(),
    };
    let mut closest_sample = 0;
    let mut sample_distances = Vec::new();
    let samples = span_samples(explicit.domain, pcurve_knots);
    let last = samples.len() - 1;
    for (index, parameter) in samples.into_iter().enumerate() {
        let uv = match cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            &pcurve.geometry,
            parameter,
        ) {
            Ok(uv) => uv.get(),
            Err(failure) => {
                failure.non_finite()?;
                return Ok(false);
            }
        };
        let Some(mapped) = map(uv.u, uv.v)? else {
            return Ok(false);
        };
        let distance = closest_edge_distance(
            ctx,
            edge,
            edge_samples,
            mapped,
            reach,
            &mut closest_sample,
            &mut sample_distances,
        )?;
        if distance.is_nan() || distance > reach {
            return Ok(false);
        }
        let end = if index == 0 {
            Some(ends[0])
        } else if index == last {
            Some(ends[1])
        } else {
            None
        };
        if end.is_some_and(|vertex| {
            let distance = cadmpeg_ir::math::Point3::distance(mapped, vertex);
            distance.is_nan() || distance > reach
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Checks that the image of a singular trim's pcurve through its face's
/// surface stays at the trim's vertex, and returns the finding where it does
/// not. `tolerance` is the larger of the face and edge tolerances.
fn validate_singular_trim(
    ctx: &DecodeContext<'_>,
    surface: WritableFaceSurface<'_>,
    tolerance: f64,
    vertex: cadmpeg_ir::math::Point3,
    explicit: &WritablePcurve<'_>,
) -> Result<Option<String>, CodecError> {
    let pcurve = explicit.source;
    let tolerance = tolerance.max(
        pcurve
            .fit_tolerance()
            .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
    );
    let knots = match &pcurve.geometry {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => nurbs.knots().to_vec(),
        _ => Vec::new(),
    };
    for parameter in span_samples(explicit.domain, knots) {
        let uv = match cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            &pcurve.geometry,
            parameter,
        ) {
            Ok(uv) => uv.get(),
            Err(failure) => match failure.non_finite()? {
                Some(point) => point,
                None => {
                    return Ok(Some(format!(
                        "pcurve {} cannot be evaluated over its parameter interval",
                        pcurve.id.as_str()
                    )))
                }
            },
        };
        let mapped = match surface {
            WritableFaceSurface::Plane {
                origin,
                normal,
                u_axis,
            } => {
                let v_axis = normal.cross(u_axis);
                cadmpeg_ir::math::Point3::new(
                    origin.x + u_axis.x * uv.u + v_axis.x * uv.v,
                    origin.y + u_axis.y * uv.u + v_axis.y * uv.v,
                    origin.z + u_axis.z * uv.u + v_axis.z * uv.v,
                )
            }
            WritableFaceSurface::Nurbs { surface, .. } => {
                match cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                    surface,
                    uv.u,
                    uv.v,
                ) {
                    Ok(point) => point.get(),
                    Err(failure) => match failure.non_finite()? {
                        Some(point) => point,
                        None => {
                            return Ok(Some(format!(
                                "pcurve {} cannot be evaluated through its NURBS surface",
                                pcurve.id.as_str()
                            )))
                        }
                    },
                }
            }
        };
        let distance = cadmpeg_ir::math::Point3::distance(mapped, vertex);
        if !distance.is_finite() || distance > tolerance {
            return Ok(Some(format!(
                "pcurve {} of a singular trim leaves its vertex by {distance}",
                pcurve.id.as_str()
            )));
        }
    }
    Ok(None)
}

/// The 3DM iso value of a singular trim: west 3, south 4, east 5, or north
/// 6 where its pcurve lies on that side of its NURBS surface's parameter
/// domain, else 0.
fn singular_trim_iso(surface: WritableFaceSurface<'_>, pcurve: &WritablePcurve<'_>) -> i32 {
    let WritableFaceSurface::Nurbs { surface, .. } = surface else {
        return 0;
    };
    let Some((u, v)) = convert::nurbs_surface_domain(surface) else {
        return 0;
    };
    let points = &pcurve.domain_extent_points;
    let on = |lane: fn(&cadmpeg_ir::math::Point2) -> f64, bound: f64| {
        points
            .iter()
            .all(|point| (lane(point) - bound).abs() <= EPS_WRITE_DEGENERATE)
    };
    let u_of = |point: &cadmpeg_ir::math::Point2| point.u;
    let v_of = |point: &cadmpeg_ir::math::Point2| point.v;
    if on(u_of, u[0]) {
        3
    } else if on(v_of, v[0]) {
        4
    } else if on(u_of, u[1]) {
        5
    } else if on(v_of, v[1]) {
        6
    } else {
        0
    }
}

/// An edge curve sampled at `parameters`, and whether every point is
/// finite.
struct EdgeSamples {
    parameters: Vec<f64>,
    points: Vec<cadmpeg_ir::math::Point3>,
    finite: bool,
}

impl EdgeSamples {
    /// The samples of `edge`'s curve over the knot spans of its edge domain,
    /// `None` where the curve has no point at one of them.
    fn of(ctx: &DecodeContext<'_>, edge: &WritableEdge<'_>) -> Result<Option<Self>, CodecError> {
        let knots = match edge.curve {
            WritableEdgeCurve::Nurbs(nurbs) => nurbs.knots().to_vec(),
            WritableEdgeCurve::Line(_) => Vec::new(),
        };
        let parameters = span_samples(FiniteReal::raw_array(edge.domain), knots);
        let mut points = Vec::with_capacity(parameters.len());
        for parameter in &parameters {
            match edge_curve_point(ctx, edge, *parameter)? {
                Some(point) => points.push(point),
                None => return Ok(None),
            }
        }
        Ok(Some(Self {
            finite: points.iter().all(cadmpeg_ir::math::Point3::is_finite),
            parameters,
            points,
        }))
    }
}

/// The distance from `point` to the edge curve: the closest of the edge's
/// samples, refined by golden-section search over the sample spans on
/// either side of it. A distance within `tolerance` is returned as soon as
/// one is found, since refinement only lowers it. The scan runs outward
/// from sample `hint` and stores in `hint` the sample it found closest.
/// `distances` is scratch space for the sample distances.
fn closest_edge_distance(
    ctx: &DecodeContext<'_>,
    edge: &WritableEdge<'_>,
    samples: &EdgeSamples,
    point: cadmpeg_ir::math::Point3,
    tolerance: f64,
    hint: &mut usize,
    distances: &mut Vec<f64>,
) -> Result<f64, CodecError> {
    let count = samples.points.len();
    distances.resize(count, f64::NAN);
    // A NaN distance can order first under `total_cmp`, so only finite
    // distances end the scan early.
    let early = samples.finite && point.is_finite() && tolerance.is_finite();
    let start = *hint;
    let outward = (0..count)
        .flat_map(|step| {
            [
                start.checked_add(step).filter(|index| *index < count),
                start.checked_sub(step).filter(|_| step > 0),
            ]
        })
        .flatten();
    for index in outward {
        let distance = cadmpeg_ir::math::Point3::distance(samples.points[index], point);
        if early && distance <= tolerance {
            *hint = index;
            return Ok(distance);
        }
        distances[index] = distance;
    }
    if let Some((closest, least)) = distances
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    {
        *hint = closest;
        if least <= tolerance {
            return Ok(least);
        }
    }
    let closest = refine_closest(&samples.parameters, distances, tolerance, |parameter| {
        Ok::<_, CodecError>(
            edge_curve_point(ctx, edge, parameter)?.map_or(f64::INFINITY, |sample| {
                cadmpeg_ir::math::Point3::distance(sample, point)
            }),
        )
    })?;
    Ok(closest.map_or(f64::INFINITY, |(_, distance)| distance))
}

/// The parameter where `distance` is least and that distance: the sample of
/// `parameters` with the least of `distances`, refined by golden-section
/// search over the sample spans on either side of it. The search stops at
/// the first distance within `enough`. `None` where there are no samples.
fn refine_closest<E>(
    parameters: &[f64],
    distances: &[f64],
    enough: f64,
    mut distance: impl FnMut(f64) -> Result<f64, E>,
) -> Result<Option<(f64, f64)>, E> {
    let Some((closest, least)) = distances
        .iter()
        .copied()
        .enumerate()
        .min_by(|left, right| left.1.total_cmp(&right.1))
    else {
        return Ok(None);
    };
    let mut best = (parameters[closest], least);
    let mut measure = |parameter: Option<cadmpeg_ir::scalar::FiniteReal>| -> Result<f64, E> {
        let Some(parameter) = parameter else {
            return Ok(f64::INFINITY);
        };
        let measured = distance(parameter.get())?;
        if measured < best.1 {
            best = (parameter.get(), measured);
        }
        Ok(measured)
    };
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    let at = |a: f64, b: f64, fraction: f64| cadmpeg_ir::math::interpolate(a, b, fraction);
    let mut a = closest
        .checked_sub(1)
        .map_or(parameters[closest], |index| parameters[index]);
    let mut b = parameters
        .get(closest + 1)
        .copied()
        .unwrap_or(parameters[closest]);
    let mut fc = measure(at(a, b, 1.0 - ratio))?;
    let mut fd = measure(at(a, b, ratio))?;
    for _ in 0..CLOSEST_POINT_STEPS {
        if fc.min(fd) <= enough {
            break;
        }
        if fc < fd {
            b = at(a, b, ratio).map_or(b, cadmpeg_ir::scalar::FiniteReal::get);
            fd = fc;
            fc = measure(at(a, b, 1.0 - ratio))?;
        } else {
            a = at(a, b, 1.0 - ratio).map_or(a, cadmpeg_ir::scalar::FiniteReal::get);
            fc = fd;
            fd = measure(at(a, b, ratio))?;
        }
    }
    Ok(Some(best))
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

/// A bounded line from its endpoints, which callers compute, and its domain.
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

/// Admit a number the writer computed for `field`. A 3DM archive states no
/// non-finite number.
fn computed(value: f64, field: &str) -> Result<FiniteReal, CodecError> {
    FiniteReal::new(value).ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "Rhino writer computed the non-finite {field} {value}, which 3DM cannot state"
        ))
    })
}

/// A count the native field cannot store.
fn native_count_limit(limit: u64, count: u64) -> CodecError {
    CodecError::NotImplemented(format!(
        "Rhino native count {count} exceeds the format limit {limit}"
    ))
}

fn polymorphic_array<'a>(
    children: impl ExactSizeIterator<Item = &'a ([u8; 16], Vec<u8>)>,
) -> Result<Vec<u8>, CodecError> {
    let mut body = vec![0x10];
    body.extend(
        (i32::try_from(children.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(children.len()),
            )
        })?)
        .to_le_bytes(),
    );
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
    body.extend(
        (i32::try_from(records.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(records.len()),
            )
        })?)
        .to_le_bytes(),
    );
    body.extend(records.concat());
    crc_chunk(0x4000_8000, &body)
}

fn face_array(
    records: &[Vec<u8>],
    faces: &[&cadmpeg_ir::topology::Face],
    face_styles: &HashMap<String, materials::FaceStyle>,
    archive_version: RhinoArchiveVersion,
) -> Result<Vec<u8>, CodecError> {
    let version_two = archive_version.uses_face_array_v2();
    let minor = if version_two { 2 } else { 1 };
    let mut body = vec![0x10 | minor];
    body.extend(
        (i32::try_from(records.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(records.len()),
            )
        })?)
        .to_le_bytes(),
    );
    body.extend(records.concat());
    for face in faces {
        body.extend(&Sha256::digest(face.id.as_str().as_bytes())[..16]);
    }
    if version_two {
        if let Some(color_bytes) = materials::encode_face_colors(faces, face_styles)? {
            body.push(1);
            body.extend(color_bytes);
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

/// Converts one arena position into the native index the Brep records store.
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

/// Converts a list of arena positions into the native indexes they store as.
fn wire_indexes(positions: impl IntoIterator<Item = usize>) -> Result<Vec<i32>, CodecError> {
    positions.into_iter().map(wire_index).collect()
}

fn indexes(values: &[i32]) -> Result<Vec<u8>, CodecError> {
    let mut bytes = wire_index(values.len())?.to_le_bytes().to_vec();
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    Ok(bytes)
}

fn class_wrapper(class_uuid: [u8; 16], payload: &[u8]) -> Result<Vec<u8>, CodecError> {
    let mut uuid_body = class_uuid.to_vec();
    uuid_body.extend(crc32fast::hash(&class_uuid).to_le_bytes());
    let uuid = long_chunk(TCODE_CLASS_UUID, &uuid_body)?;
    let data = crc_chunk(TCODE_CLASS_DATA, payload)?;
    let end = short_chunk(TCODE_CLASS_END, 0);
    long_chunk(TCODE_CLASS_WRAPPER, &[uuid, data, end].concat())
}

/// What a mesh is written with: its admitted channel kinds, and the mesh
/// values a 3DM mesh does not hold.
struct MeshAdmission {
    channels: BTreeSet<String>,
    vertex_colors: Vec<u8>,
    omitted: Vec<String>,
}

/// Admits a mesh whose counts and values 3DM holds. A channel the archive
/// cannot state, and the strips, feature edges, corner normals, triangle
/// groups, and texture assignments, are written without and named.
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
    let mut omitted = [
        (!mesh.strip_lengths().is_empty(), "strips"),
        (!mesh.feature_edges().is_empty(), "feature edges"),
        (!mesh.per_corner_normals().is_empty(), "corner normals"),
        (!mesh.triangle_groups().is_empty(), "triangle groups"),
        (
            !mesh.texture_assignments().is_empty(),
            "texture assignments",
        ),
    ]
    .into_iter()
    .filter(|(present, _)| *present)
    .map(|(_, values)| values.to_owned())
    .collect::<Vec<_>>();
    let mut channels = BTreeSet::new();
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
            omitted.push(format!("channel {}", channel.kind()));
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
                vertex_colors.extend([
                    unit_color_channel(color.r())?,
                    unit_color_channel(color.g())?,
                    unit_color_channel(color.b())?,
                    unit_color_channel(1.0 - color.a())?,
                ]);
            }
        } else {
            omitted.push("colors".to_owned());
        }
    }
    Ok(MeshAdmission {
        channels,
        vertex_colors,
        omitted,
    })
}

/// The records a General body holds, which the writer writes as one point
/// object of its free vertices.
struct GeneralScope<'a> {
    /// Each topology record of the body.
    held: BTreeSet<&'a str>,
    /// Each point its vertices use.
    points: BTreeSet<&'a str>,
    vertices: Vec<&'a cadmpeg_ir::topology::Vertex>,
}

/// The regions, shells, and free vertices of the General body `body`.
fn general_scope<'a>(ir: &'a CadIr, body: &'a cadmpeg_ir::topology::Body) -> GeneralScope<'a> {
    let geometry = &ir.geometry;
    let mut held = BTreeSet::from([body.id.as_str()]);
    let regions = geometry
        .regions
        .iter()
        .filter(|region| region.body == body.id)
        .collect::<Vec<_>>();
    held.extend(regions.iter().map(|region| region.id.as_str()));
    let shells = geometry
        .shells
        .iter()
        .filter(|shell| {
            regions.iter().any(|region| {
                shell.region == region.id && region.stated_shells().any(|id| *id == shell.id)
            })
        })
        .collect::<Vec<_>>();
    held.extend(shells.iter().map(|shell| shell.id.as_str()));
    let free = shells
        .iter()
        .flat_map(|shell| shell.free_vertices().map(cadmpeg_ir::ids::VertexId::as_str))
        .collect::<BTreeSet<_>>();
    let vertices = geometry
        .vertices
        .iter()
        .filter(|vertex| free.contains(vertex.id.as_str()))
        .collect::<Vec<_>>();
    held.extend(vertices.iter().map(|vertex| vertex.id.as_str()));
    GeneralScope {
        held,
        points: vertices
            .iter()
            .map(|vertex| vertex.point.as_str())
            .collect(),
        vertices,
    }
}

/// The points of a General body's free vertices, placed by the body
/// placement, and the vertices whose tolerance 3DM does not hold.
struct PointGroup {
    points: Vec<cadmpeg_ir::math::Point3>,
    tolerant_vertices: Vec<String>,
}

fn point_group(
    ir: &CadIr,
    body: &cadmpeg_ir::topology::Body,
    scope: &GeneralScope<'_>,
) -> Result<PointGroup, CodecError> {
    let geometry = &ir.geometry;
    let mut points = Vec::new();
    for vertex in &scope.vertices {
        let point = geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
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
    frame: cadmpeg_ir::units::OrthonormalFrame3,
    family: &str,
) -> Result<(), CodecError> {
    let normal = frame.axis().as_raw();
    let x = frame.reference().as_raw();
    let dot = normal.x * x.x + normal.y * x.y + normal.z * x.z;
    if (normal.norm() - 1.0).abs() > EPS_WRITE_DEGENERATE
        || (x.norm() - 1.0).abs() > EPS_WRITE_DEGENERATE
        || dot.abs() > EPS_WRITE_DEGENERATE
    {
        return Err(CodecError::NotImplemented(format!(
            "{family} {id} frame is not orthonormal to Rhino's tighter bound {EPS_WRITE_DEGENERATE}"
        )));
    }
    Ok(())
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

/// Admits a knot vector whose stored knots state an increasing native
/// domain. The archive stores no end knot, so the reader derives canonical
/// end knots, which leave the curve on its domain unchanged.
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
    crate::surfaces::reconstruct_knots(stored, order, count).map_err(|error| match error {
        crate::curves::GeometryError::Codec(CodecError::ResourceLimit(limit)) => {
            CodecError::ResourceLimit(limit)
        }
        error => CodecError::NotImplemented(format!("{direction} {id}: {error}")),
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
    bytes.extend(
        (i64::try_from(body.len()).map_err(|_| {
            native_count_limit(
                9_223_372_036_854_775_807,
                cadmpeg_core::decode::u64_from_index(body.len()),
            )
        })?)
        .to_le_bytes(),
    );
    bytes.extend(body);
    Ok(bytes)
}

fn crc_chunk(typecode: u32, body: &[u8]) -> Result<Vec<u8>, CodecError> {
    crc_chunk_with_direct(typecode, body, body)
}

fn crc_chunk_with_direct(typecode: u32, body: &[u8], direct: &[u8]) -> Result<Vec<u8>, CodecError> {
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

fn units_record(linear: f64, angular: f64) -> Result<Vec<u8>, CodecError> {
    let mut body = 100_i32.to_le_bytes().to_vec();
    body.extend(2_i32.to_le_bytes()); // millimeters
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
    payload.extend(
        (i32::try_from(points.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(points.len()),
            )
        })?)
        .to_le_bytes(),
    );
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
    let min = points.iter().fold([f64::INFINITY; 3], |a, p| {
        [a[0].min(p.x), a[1].min(p.y), a[2].min(p.z)]
    });
    let max = points.iter().fold([f64::NEG_INFINITY; 3], |a, p| {
        [a[0].max(p.x), a[1].max(p.y), a[2].max(p.z)]
    });
    for value in min.into_iter().chain(max) {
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

fn nurbs_curve_payload_dimension(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    dimension: i32,
) -> Result<Vec<u8>, CodecError> {
    let rational = i32::from(curve.weights().is_some());
    let order = i32::try_from(curve.degree() + 1)
        .map_err(|_| native_count_limit(2_147_483_647, u64::from(curve.degree() + 1)))?;
    let count = i32::try_from(curve.control_points().len()).map_err(|_| {
        native_count_limit(
            2_147_483_647,
            cadmpeg_core::decode::u64_from_index(curve.control_points().len()),
        )
    })?;
    let mut payload = vec![0x10];
    for value in [dimension, rational, order, count, 0, 0] {
        payload.extend(value.to_le_bytes());
    }
    let min = curve
        .control_points()
        .iter()
        .fold([f64::INFINITY; 3], |a, p| {
            [a[0].min(p.x), a[1].min(p.y), a[2].min(p.z)]
        });
    let max = curve
        .control_points()
        .iter()
        .fold([f64::NEG_INFINITY; 3], |a, p| {
            [a[0].max(p.x), a[1].max(p.y), a[2].max(p.z)]
        });
    for value in min.into_iter().chain(max) {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(
        (i32::try_from(curve.knots().len() - 2).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(curve.knots().len() - 2),
            )
        })?)
        .to_le_bytes(),
    );
    for knot in &curve.knots()[1..curve.knots().len() - 1] {
        payload.extend(knot.to_le_bytes());
    }
    payload.extend(count.to_le_bytes());
    let homogeneous = |value: f64| computed(value, "NURBS curve homogeneous pole coordinate");
    for (index, point) in curve.control_points().iter().enumerate() {
        let weight = curve.weights().map_or(1.0, |weights| weights[index].get());
        payload.extend(homogeneous(point.x * weight)?.get().to_le_bytes());
        payload.extend(homogeneous(point.y * weight)?.get().to_le_bytes());
        if dimension == 3 {
            payload.extend(homogeneous(point.z * weight)?.get().to_le_bytes());
        }
        if rational != 0 {
            payload.extend(weight.to_le_bytes());
        }
    }
    Ok(payload)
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

/// Serializes a NURBS surface.
///
/// `pole_count` is the figure `check_nurbs_surface` proved when the surface
/// was admitted; the population is never narrowed again here.
fn nurbs_surface_payload(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pole_count: i32,
) -> Result<Vec<u8>, CodecError> {
    let rational = i32::from(surface.weights().is_some());
    let mut payload = vec![0x10];
    for value in [
        3,
        rational,
        i32::try_from(surface.u_degree() + 1)
            .map_err(|_| native_count_limit(2_147_483_647, u64::from(surface.u_degree() + 1)))?,
        i32::try_from(surface.v_degree() + 1)
            .map_err(|_| native_count_limit(2_147_483_647, u64::from(surface.v_degree() + 1)))?,
        i32::try_from(surface.u_count()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(surface.u_count()),
            )
        })?,
        i32::try_from(surface.v_count()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(surface.v_count()),
            )
        })?,
        0,
        0,
    ] {
        payload.extend(value.to_le_bytes());
    }
    let poles = surface.poles();
    let min = poles.iter().fold([f64::INFINITY; 3], |a, p| {
        [a[0].min(p.x), a[1].min(p.y), a[2].min(p.z)]
    });
    let max = poles.iter().fold([f64::NEG_INFINITY; 3], |a, p| {
        [a[0].max(p.x), a[1].max(p.y), a[2].max(p.z)]
    });
    for value in min.into_iter().chain(max) {
        payload.extend(value.to_le_bytes());
    }
    for knots in [surface.u_knots(), surface.v_knots()] {
        payload.extend(
            (i32::try_from(knots.len() - 2).map_err(|_| {
                native_count_limit(
                    2_147_483_647,
                    cadmpeg_core::decode::u64_from_index(knots.len() - 2),
                )
            })?)
            .to_le_bytes(),
        );
        for knot in &knots[1..knots.len() - 1] {
            payload.extend(knot.to_le_bytes());
        }
    }
    payload.extend(pole_count.to_le_bytes());
    let pole_weights = surface.pole_weights();
    let homogeneous = |value: f64| computed(value, "NURBS surface homogeneous pole coordinate");
    for (index, point) in poles.iter().enumerate() {
        let weight = pole_weights
            .as_ref()
            .map_or(1.0, |weights| weights[index].get());
        payload.extend(homogeneous(point.x * weight)?.get().to_le_bytes());
        payload.extend(homogeneous(point.y * weight)?.get().to_le_bytes());
        payload.extend(homogeneous(point.z * weight)?.get().to_le_bytes());
        if rational != 0 {
            payload.extend(weight.to_le_bytes());
        }
    }
    Ok(payload)
}

struct MeshPayload {
    body: Vec<u8>,
    direct: Vec<u8>,
}

/// The rows of a 3DM mesh: its vertices, its faces as four vertex indices
/// (a triangle repeats its third), its vertex normals, and the bytes of its
/// texture, curvature, colour, and surface-parameter channels.
struct MeshRows<'a> {
    vertices: Vec<cadmpeg_ir::units::FinitePoint3>,
    faces: Vec<[u32; 4]>,
    normals: Vec<cadmpeg_ir::units::FiniteVector3>,
    channels: [&'a [u8]; 4],
}

impl<'a> MeshRows<'a> {
    /// The rows of `mesh`, with the channels in `channels`.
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

/// Whether a 3DM `f32` vertex changes a coordinate of `vertices`.
fn quantizes(vertices: &[cadmpeg_ir::units::FinitePoint3]) -> bool {
    vertices.iter().any(|point| {
        [point.x, point.y, point.z]
            .into_iter()
            .any(|value| cadmpeg_core::convert::f32_from_f64(value).map(f64::from) != Some(value))
    })
}

fn mesh_payload(
    mesh: &MeshRows<'_>,
    archive_version: RhinoArchiveVersion,
) -> Result<MeshPayload, CodecError> {
    let [uv, curvature, color, surface_parameters] = mesh.channels;
    let writes_double_vertices = archive_version.stores_mesh_vertices_as_f64();
    let payload_version = if writes_double_vertices { 0x38 } else { 0x35 };
    let mut payload = vec![payload_version];
    payload.extend(
        (i32::try_from(mesh.vertices.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(mesh.vertices.len()),
            )
        })?)
        .to_le_bytes(),
    );
    payload.extend(
        (i32::try_from(mesh.faces.len()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(mesh.faces.len()),
            )
        })?)
        .to_le_bytes(),
    );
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
    payload.extend(
        (i32::try_from(width.bytes()).map_err(|_| {
            native_count_limit(
                2_147_483_647,
                cadmpeg_core::decode::u64_from_index(width.bytes()),
            )
        })?)
        .to_le_bytes(),
    );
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
        body.extend(
            (u32::try_from(mesh.vertices.len()).map_err(|_| {
                native_count_limit(
                    4_294_967_295,
                    cadmpeg_core::decode::u64_from_index(mesh.vertices.len()),
                )
            })?)
            .to_le_bytes(),
        );
        body.extend(mesh_buffer(&doubles)?);
        payload.extend(crc_chunk(0x4000_8000, &body)?);
        let min = mesh.vertices.iter().fold([f64::INFINITY; 3], |a, point| {
            [a[0].min(point.x), a[1].min(point.y), a[2].min(point.z)]
        });
        let max = mesh
            .vertices
            .iter()
            .fold([f64::NEG_INFINITY; 3], |a, point| {
                [a[0].max(point.x), a[1].max(point.y), a[2].max(point.z)]
            });
        let bounding_box = min
            .into_iter()
            .chain(max)
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        payload.extend(&bounding_box);
        direct.extend(bounding_box);
    }
    Ok(MeshPayload {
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

/// The data of the first channel of `kind`, empty where `channels` does not
/// admit the kind.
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
    let mut result = (u32::try_from(data.len()).map_err(|_| {
        native_count_limit(
            4_294_967_295,
            cadmpeg_core::decode::u64_from_index(data.len()),
        )
    })?)
    .to_le_bytes()
    .to_vec();
    if !data.is_empty() {
        result.extend(crc32fast::hash(data).to_le_bytes());
        result.push(0);
        result.extend(data);
    }
    Ok(result)
}

fn attributed_object_record_styled(
    object_type: i64,
    class_uuid: [u8; 16],
    payload: &[u8],
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    framed_object_record(
        object_type,
        class_uuid,
        payload,
        None,
        &[],
        Some(object_attributes_payload_styled(identity, name, style)?),
    )
}

fn mesh_object_record(
    payload: &MeshPayload,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    framed_object_record(
        0x20,
        MESH_CLASS,
        &payload.body,
        Some(&payload.direct),
        &[],
        Some(object_attributes_payload_styled(identity, name, style)?),
    )
}

fn brep_object_record(
    payload: &BrepPayload,
    identity: &str,
    name: Option<&str>,
    style: materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    framed_object_record(
        0x10,
        BREP_CLASS,
        &payload.body,
        Some(&payload.direct),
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
        payload.extend([
            unit_color_channel(color.r())?,
            unit_color_channel(color.g())?,
            unit_color_channel(color.b())?,
            unit_color_channel(1.0 - color.a())?,
        ]);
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

/// Whether `edge` is singular: it has no curve and both its ends are one
/// vertex. A 3DM Brep holds it as a singular trim, which has no edge.
fn is_singular_edge(edge: &cadmpeg_ir::topology::Edge) -> bool {
    edge.curve().is_none()
        && edge
            .ends
            .as_ref()
            .is_some_and(|ends| ends.start == ends.end)
}

/// The two vertices that bound an edge. A Rhino Brep edge names both.
fn edge_ends(
    edge: &cadmpeg_ir::topology::Edge,
) -> Result<&cadmpeg_ir::topology::EdgeEnds, CodecError> {
    edge.ends.as_ref().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "Rhino writer does not encode edge {} with no vertex",
            edge.id
        ))
    })
}

fn unit_color_channel(value: f64) -> Result<u8, CodecError> {
    cadmpeg_core::convert::truncate_f64_to_u8((value * 255.0).round())
        .ok_or_else(|| CodecError::Malformed("color channel is outside byte range".into()))
}

fn utf16(value: &str) -> Result<Vec<u8>, CodecError> {
    let mut units = value.encode_utf16().collect::<Vec<_>>();
    if !units.is_empty() {
        units.push(0);
    }
    let mut bytes = (u32::try_from(units.len()).map_err(|_| {
        native_count_limit(
            4_294_967_295,
            cadmpeg_core::decode::u64_from_index(units.len()),
        )
    })?)
    .to_le_bytes()
    .to_vec();
    for unit in units {
        bytes.extend(unit.to_le_bytes());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
