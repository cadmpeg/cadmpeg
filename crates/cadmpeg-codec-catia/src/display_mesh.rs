// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a standard face run's trim packets.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};

use crate::face_family::{FaceFamilies, FaceFamily, FaceGroup};
use crate::families::standard::fbb::{parse_edge_tables, parse_trim_chain, parse_vertex_table};
use crate::families::standard::point_run::{self, parse_count, Plane};
use crate::families::standard::topology::{EdgeRow, TrimRecord};
use crate::families::standard::trim_packet::{handle_width, read_handle};
use crate::layout::fbb_face_row;
use crate::loss::CatiaLossCode;
use crate::visualization_table::{CoordinateTables, VisualizationTable, VisualizationTables};

/// The trim triangles and edge rows of one face run.
struct FaceRun {
    /// Start of the face rows.
    face_start: usize,
    /// Triangles of each trim packet, in face order.
    packets: Vec<Vec<[u32; 3]>>,
    edges: Vec<EdgeRow>,
    delimiter: bool,
    sag: Option<f32>,
}

/// A face run whose edge and vertex tables close.
struct ParsedRun {
    run: FaceRun,
    vertices: Vec<[f64; 3]>,
    vertex_at: usize,
}

/// A face run with the coordinate table its handles select.
type PairedRun<'a> = (&'a FaceRun, Option<&'a [[f32; 3]]>);

struct EmittedFace {
    ordinal: usize,
    triangles: Vec<[u32; 3]>,
    face: Option<FaceId>,
    body: Option<BodyId>,
}

struct FaceOwner {
    face: FaceId,
    body: BodyId,
    plane: Option<Plane>,
    surface: Option<SurfaceGeometry>,
    aabb: Option<([f64; 3], [f64; 3])>,
}

struct Coordinates<'a> {
    table: &'a [[f32; 3]],
}

/// Emit one display tessellation per addressed body of each complete face run.
///
/// `main` is the reconstructed main data stream that holds the face runs.
/// Returns whether several tables store different points and the face runs
/// select none.
pub(crate) fn attach(
    tables: &VisualizationTables,
    main: &[u8],
    ir: &mut CadIr,
    report: &mut DecodeBody,
    families: &FaceFamilies,
) -> bool {
    let admitted = tables.coordinates();
    if matches!(admitted, CoordinateTables::Absent) {
        return false;
    }
    let runs = parse_runs(main);
    let mut unselected = false;
    let mut paired: Vec<PairedRun<'_>> = Vec::new();
    match &admitted {
        CoordinateTables::Absent => {}
        CoordinateTables::One(table) => {
            let rows = table.rows.as_slice();
            if let [run] = runs.as_slice() {
                paired.push((&run.run, Some(rows)));
            } else {
                let stored = row_bits(rows);
                paired.extend(runs.iter().map(|run| {
                    let reads_table = holds_most_vertices(&stored, run);
                    (&run.run, reads_table.then_some(rows))
                }));
            }
            let foreign: usize = paired
                .iter()
                .filter(|(_, table)| table.is_none())
                .map(|(run, _)| run.packets.len())
                .sum();
            if foreign > 0 {
                report.losses.push(
                    CatiaLossCode::GeometryDisplayMeshFacesUnmapped
                        .note(format!(
                            "{foreign} trim faces belong to a face run whose vertices are mostly absent from the admitted visualization coordinate table"
                        ))
                        .with_count(u64_from_index(foreign)),
                );
            }
        }
        CoordinateTables::Several(several) => {
            if runs.is_empty() || !tables.is_from_main() {
                return true;
            }
            paired.extend(runs.iter().map(|run| {
                let table = select_table(run, several).map(|index| several[index].rows.as_slice());
                (&run.run, table)
            }));
            unselected = paired.iter().any(|(_, table)| table.is_none());
        }
    }
    if let Some(spine) = point_run::display_spine(main) {
        // A point-run store that transfers no solid leaves its run unread here.
        if !has_point_run(ir, families) {
            for (run, table) in &mut paired {
                if run.packets.len() == spine.face_count {
                    *table = None;
                }
            }
        }
    }
    if emit_runs(ir, report, families, &paired) {
        charge_delimiter(report);
    }
    unselected
}

/// Emit each face run whose trim chain a `00 <form> 02 0a` marker declares.
///
/// The chain has as many packets as the face run has rows and ends on the
/// first row. Its coordinate table is the closed table before the marker. A
/// part that already holds a display tessellation keeps that mesh. `source`
/// supplied `tables`. Returns whether every table belongs to such a run.
pub(crate) fn attach_declared(
    tables: &VisualizationTables,
    source: &[u8],
    ir: &mut CadIr,
    report: &mut DecodeBody,
    families: &FaceFamilies,
) -> bool {
    if !ir.model.tessellations.is_empty() {
        return false;
    }
    let faces: BTreeMap<usize, Range<usize>> = crate::container::fbb_run_ranges(source)
        .into_iter()
        .map(|range| (range.start, range))
        .collect();
    if faces.is_empty() {
        return false;
    }
    let mut runs = Vec::new();
    let mut complete = true;
    for table in tables.tables() {
        let declared = table.chains.iter().find_map(|chain| {
            let range = faces.get(&chain.end)?;
            (range.len() / fbb_face_row::LEN == chain.packets.len()).then_some((chain, range))
        });
        let Some((chain, range)) = declared else {
            complete = false;
            continue;
        };
        let edges = match edge_walk(source, range.end) {
            Some((rows, _, width, false)) if width == handle_width(table.rows.len()) => rows,
            _ => Vec::new(),
        };
        let run = FaceRun {
            face_start: range.start,
            packets: chain.packets.clone(),
            edges,
            delimiter: false,
            sag: chain.sag,
        };
        runs.push((run, table.rows.as_slice()));
    }
    let paired: Vec<PairedRun<'_>> = runs.iter().map(|(run, rows)| (run, Some(*rows))).collect();
    emit_runs(ir, report, families, &paired);
    complete
}

fn has_point_run(ir: &CadIr, families: &FaceFamilies) -> bool {
    ir.geometry.faces.iter().any(|face| {
        matches!(
            families.get(&face.id),
            Some(FaceFamily::PointRun { .. } | FaceFamily::MeshBound { .. })
        )
    })
}

pub(crate) fn charge_unreadable(report: &mut DecodeBody) {
    report
        .losses
        .push(CatiaLossCode::GeometryDisplayMeshTableUnreadable.note(
            "several indexed visualization-point tables store different points and the face runs select no table",
        ));
}

pub(crate) fn charge_exhausted(report: &mut DecodeBody) {
    report
        .losses
        .push(CatiaLossCode::GeometryDisplayMeshTableUnreadable.note(
        "the search for visualization-point tables and their trim chains exceeded its work limit",
    ));
}

fn charge_delimiter(report: &mut DecodeBody) {
    report.losses.push(
        CatiaLossCode::GeometryDisplayMeshDelimiterAssumed.note(
            "a display face run closed on delimiter 10 14 04 ff ff 00 00 00 outside the standard and FBB walks",
        ),
    );
}

/// Emit the paired runs, and state whether a delimiter-assumed run emitted.
fn emit_runs(
    ir: &mut CadIr,
    report: &mut DecodeBody,
    families: &FaceFamilies,
    runs: &[PairedRun<'_>],
) -> bool {
    if runs.is_empty() {
        return false;
    }
    let owners = face_owners(ir, families);
    let mut skipped = 0u64;
    let mut delimiter_emitted = false;
    for (run_index, (run, table)) in runs.iter().enumerate() {
        let Some(table) = table else {
            continue;
        };
        let coordinates = Coordinates { table };
        let mut faces = addressed_faces(run, &coordinates, &mut skipped);
        if faces.is_empty() {
            continue;
        }
        let face_count = run.packets.len();
        let runs_of_count = runs
            .iter()
            .filter(|(other, _)| other.packets.len() == face_count)
            .count();
        let mesh_bound = owners
            .get(&FaceGroup::MeshBound(run.face_start))
            .filter(|group| group.len() == face_count);
        if let Some(group) =
            mesh_bound.or_else(|| matching_group(&owners, face_count, runs_of_count))
        {
            if group.values().any(|owner| owner.surface.is_some()) {
                assign_point_run_owners(&mut faces, group, &coordinates);
            } else {
                assign_owners(&mut faces, group);
            }
        }
        let pieces = partition(faces);
        let multiple = pieces.len() > 1;
        for (piece_index, piece) in pieces.into_iter().enumerate() {
            if piece.is_empty() {
                continue;
            }
            let label = if multiple {
                format!("{run_index}:{piece_index}")
            } else {
                run_index.to_string()
            };
            if let Some(tessellation) = tessellation_from_faces(&label, &piece, run, &coordinates) {
                ir.model.tessellations.push(tessellation);
                delimiter_emitted |= run.delimiter;
            }
        }
    }
    if skipped > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshFacesUnmapped
                .note(format!(
                    "{skipped} trim faces use handles outside the admitted visualization coordinate table"
                ))
                .with_count(skipped),
        );
    }
    delimiter_emitted
}

fn parse_runs(bytes: &[u8]) -> Vec<ParsedRun> {
    let mut runs = Vec::new();
    for range in crate::container::fbb_run_ranges(bytes) {
        let face_count = range.len() / fbb_face_row::LEN;
        if face_count == 0 {
            continue;
        }
        if let Some((edges, header, width, fallback)) = edge_walk(bytes, range.end) {
            let Some(vertices) = vertex_coordinates(bytes, header) else {
                continue;
            };
            let Some(trims) = parse_trim_chain(bytes, range.start, face_count, width) else {
                continue;
            };
            if trims.len() != face_count {
                continue;
            }
            runs.push(ParsedRun {
                run: FaceRun {
                    face_start: range.start,
                    packets: trim_triangles(&trims),
                    edges,
                    delimiter: fallback,
                    sag: None,
                },
                vertices,
                vertex_at: header,
            });
            continue;
        }
        let Some(spine) = point_run::display_spine(bytes) else {
            continue;
        };
        if range.start != spine.face_start || face_count != spine.face_count {
            continue;
        }
        let Some(trims) = parse_trim_chain(bytes, range.start, face_count, 1) else {
            continue;
        };
        if trims.len() != face_count {
            continue;
        }
        let vertex_at = vertex_table_at(bytes, range.end, &spine.vertices)
            .or_else(|| vertex_table_at(bytes, 0, &spine.vertices))
            .unwrap_or(range.end);
        runs.push(ParsedRun {
            run: FaceRun {
                face_start: range.start,
                packets: trim_triangles(&trims),
                edges: Vec::new(),
                delimiter: false,
                sag: None,
            },
            vertices: spine.vertices,
            vertex_at,
        });
    }
    runs
}

fn vertex_coordinates(bytes: &[u8], position: usize) -> Option<Vec<[f64; 3]>> {
    let points = parse_vertex_table(bytes, position)?;
    Some(points.into_iter().map(|point| point.get().into()).collect())
}

fn trim_triangles(trims: &[TrimRecord]) -> Vec<Vec<[u32; 3]>> {
    trims
        .iter()
        .map(|trim| trim.packet.triangles().to_vec())
        .collect()
}

fn edge_walk(bytes: &[u8], position: usize) -> Option<(Vec<EdgeRow>, usize, usize, bool)> {
    if let Some(tables) = parse_edge_tables(bytes, position) {
        return Some((tables.rows, tables.vertex_table, tables.handle_width, false));
    }
    parse_display_family_one_tables(bytes, position)
        .map(|(rows, header, width)| (rows, header, width, true))
}

const FAMILY_ONE_DELIMITER: [u8; 8] = [0x10, 0x14, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00];

fn parse_display_family_one_tables(
    bytes: &[u8],
    position: usize,
) -> Option<(Vec<EdgeRow>, usize, usize)> {
    let width_two = parse_display_tables(bytes, position, 2, 1);
    let width_one = parse_display_tables(bytes, position, 1, 2);
    match (width_two, width_one) {
        (Some(parsed), None) | (None, Some(parsed)) => Some(parsed),
        _ => None,
    }
}

fn parse_display_tables(
    bytes: &[u8],
    mut position: usize,
    handle_width: usize,
    table_count: usize,
) -> Option<(Vec<EdgeRow>, usize, usize)> {
    let mut rows = Vec::new();
    for table in 0..table_count {
        if bytes.get(position) != Some(&0x01) {
            return None;
        }
        let kind = *bytes.get(position.checked_add(1)?)?;
        if table_count == 1 {
            if !matches!(kind, 0x01 | 0x02) {
                return None;
            }
        } else if kind != u8::try_from(table.checked_add(1)?).ok()? {
            return None;
        }
        position = position.checked_add(2)?;
        let count = parse_count(bytes, &mut position)?;
        let remain = bytes.len().checked_sub(position)?;
        if count > remain {
            return None;
        }
        for _ in 0..count {
            if bytes.get(position) != Some(&0x02) {
                return None;
            }
            position = position.checked_add(1)?;
            let arity = parse_count(bytes, &mut position)?;
            let remain = bytes.len().checked_sub(position)?;
            if arity < 2 || arity > remain / handle_width {
                return None;
            }
            let mut handles = Vec::new();
            for _ in 0..arity {
                handles.push(read_handle(bytes, position, handle_width)?);
                position = position.checked_add(handle_width)?;
            }
            rows.push(handles);
        }
        let delimiter_end = position.checked_add(FAMILY_ONE_DELIMITER.len())?;
        if bytes.get(position..delimiter_end) != Some(&FAMILY_ONE_DELIMITER[..]) {
            return None;
        }
        position = delimiter_end;
    }
    parse_vertex_table(bytes, position)?;
    Some((rows, position, handle_width))
}

fn addressed_faces(
    run: &FaceRun,
    coordinates: &Coordinates<'_>,
    skipped: &mut u64,
) -> Vec<EmittedFace> {
    let mut faces = Vec::new();
    for (ordinal, triangles) in run.packets.iter().enumerate() {
        if triangles.is_empty() {
            continue;
        }
        let addressed = triangles.iter().all(|triangle| {
            triangle
                .iter()
                .all(|handle| coordinates.lookup(*handle).is_some())
        });
        if !addressed {
            let Some(next) = skipped.checked_add(1) else {
                return faces;
            };
            *skipped = next;
            continue;
        }
        faces.push(EmittedFace {
            ordinal,
            triangles: triangles.clone(),
            face: None,
            body: None,
        });
    }
    faces
}

impl Coordinates<'_> {
    fn lookup(&self, handle: u32) -> Option<[f64; 3]> {
        let Ok(index) = usize::try_from(handle) else {
            return None;
        };
        self.table.get(index).map(|point| point.map(f64::from))
    }
}

pub(crate) struct TopologyIndex<'a> {
    loops: HashMap<&'a cadmpeg_ir::ids::LoopId, &'a cadmpeg_ir::topology::Loop>,
    coedges: HashMap<&'a cadmpeg_ir::ids::CoedgeId, &'a cadmpeg_ir::topology::Coedge>,
    edges: HashMap<&'a cadmpeg_ir::ids::EdgeId, &'a cadmpeg_ir::topology::Edge>,
    vertices: HashMap<&'a cadmpeg_ir::ids::VertexId, &'a cadmpeg_ir::topology::Vertex>,
    points: HashMap<&'a cadmpeg_ir::ids::PointId, &'a cadmpeg_ir::topology::Point>,
    curves: HashMap<&'a cadmpeg_ir::ids::CurveId, &'a cadmpeg_ir::geometry::Curve>,
    constructions: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        &'a cadmpeg_ir::geometry::ProceduralSurface,
    >,
    surfaces: HashMap<&'a cadmpeg_ir::ids::SurfaceId, &'a cadmpeg_ir::geometry::Surface>,
    shells: HashMap<&'a cadmpeg_ir::ids::ShellId, &'a cadmpeg_ir::topology::Shell>,
    regions: HashMap<&'a cadmpeg_ir::ids::RegionId, &'a cadmpeg_ir::topology::Region>,
}

impl<'a> TopologyIndex<'a> {
    pub(crate) fn new(ir: &'a CadIr) -> Self {
        Self {
            loops: first_by_id(ir.geometry.loops.iter().map(|item| (&item.id, item))),
            coedges: first_by_id(ir.geometry.coedges.iter().map(|item| (&item.id, item))),
            edges: first_by_id(ir.geometry.edges.iter().map(|item| (&item.id, item))),
            vertices: first_by_id(ir.geometry.vertices.iter().map(|item| (&item.id, item))),
            points: first_by_id(ir.geometry.points.iter().map(|item| (&item.id, item))),
            curves: first_by_id(ir.geometry.curves.iter().map(|item| (&item.id, item))),
            constructions: first_by_id(
                ir.geometry
                    .procedural_surfaces
                    .iter()
                    .map(|item| (&item.id, item)),
            ),
            surfaces: first_by_id(ir.geometry.surfaces.iter().map(|item| (&item.id, item))),
            shells: first_by_id(ir.geometry.shells.iter().map(|item| (&item.id, item))),
            regions: first_by_id(ir.geometry.regions.iter().map(|item| (&item.id, item))),
        }
    }

    /// The body that owns the shell of `face`.
    pub(crate) fn body(&self, face: &cadmpeg_ir::topology::Face) -> Option<&'a BodyId> {
        let region = &self.shells.get(&face.shell)?.region;
        self.regions.get(region).map(|region| &region.body)
    }

    pub(crate) fn position(&self, vertex: &cadmpeg_ir::ids::VertexId) -> Option<Point3> {
        let point = &self.vertices.get(vertex)?.point;
        self.points.get(point).map(|point| point.position().get())
    }

    pub(crate) fn surface(&self, face: &cadmpeg_ir::topology::Face) -> Option<&'a SurfaceGeometry> {
        self.surface_by_id(&face.surface)
    }

    pub(crate) fn surface_by_id(
        &self,
        id: &cadmpeg_ir::ids::SurfaceId,
    ) -> Option<&'a SurfaceGeometry> {
        self.surfaces.get(id).map(|surface| &surface.geometry)
    }

    pub(crate) fn curve(&self, id: &cadmpeg_ir::ids::CurveId) -> Option<&'a CurveGeometry> {
        self.curves.get(id).map(|curve| &curve.geometry)
    }

    pub(crate) fn construction(
        &self,
        id: &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<&'a cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition> {
        self.constructions
            .get(id)
            .map(|construction| construction.definition())
    }

    /// Edge end points of every ring of `face`, or `None` when one is absent.
    pub(crate) fn loop_vertices(&self, face: &cadmpeg_ir::topology::Face) -> Option<Vec<Point3>> {
        let found = self.toleranced_loop_vertices(face)?;
        Some(found.into_iter().map(|(point, _)| point).collect())
    }

    /// Edge end points of every ring of `face` with the tolerance that each
    /// vertex states, or `None` when one is absent.
    pub(crate) fn toleranced_loop_vertices(
        &self,
        face: &cadmpeg_ir::topology::Face,
    ) -> Option<Vec<(Point3, Option<PositiveLength>)>> {
        let mut found = Vec::new();
        for loop_id in face.loops.stated() {
            let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &self.loops.get(loop_id)?.boundary
            else {
                continue;
            };
            for coedge_id in ring.coedges() {
                let edge = self.edges.get(&self.coedges.get(coedge_id)?.edge)?;
                let ends = edge.ends.as_ref()?;
                for vertex_id in [&ends.start, &ends.end] {
                    let tolerance = self.vertices.get(vertex_id)?.tolerance;
                    found.push((self.position(vertex_id)?, tolerance));
                }
            }
        }
        Some(found)
    }
}

fn first_by_id<'a, K, V>(items: impl Iterator<Item = (&'a K, &'a V)>) -> HashMap<&'a K, &'a V>
where
    K: Eq + std::hash::Hash,
{
    let mut index = HashMap::new();
    for (id, item) in items {
        index.entry(id).or_insert(item);
    }
    index
}

fn face_owners(
    ir: &CadIr,
    families: &FaceFamilies,
) -> BTreeMap<FaceGroup, BTreeMap<u32, FaceOwner>> {
    let index = TopologyIndex::new(ir);
    let mut groups: BTreeMap<FaceGroup, BTreeMap<u32, FaceOwner>> = BTreeMap::new();
    let mut broken = BTreeSet::new();
    for face in &ir.geometry.faces {
        let Some(family) = families.get(&face.id) else {
            continue;
        };
        let group_key = family.group();
        let ordinal = family.ordinal();
        let Some(body) = index.body(face) else {
            broken.insert(group_key);
            continue;
        };
        let group = groups.entry(group_key).or_default();
        if group
            .insert(
                ordinal,
                FaceOwner {
                    face: face.id.clone(),
                    body: body.clone(),
                    plane: face_plane(&index, families, face),
                    surface: face_surface(&index, families, face),
                    aabb: face_loop_aabb(&index, families, face),
                },
            )
            .is_some()
        {
            broken.insert(group_key);
        }
    }
    for group_key in broken {
        groups.remove(&group_key);
    }
    groups
}

fn matching_group(
    groups: &BTreeMap<FaceGroup, BTreeMap<u32, FaceOwner>>,
    face_count: usize,
    runs_of_count: usize,
) -> Option<&BTreeMap<u32, FaceOwner>> {
    if runs_of_count != 1 {
        return None;
    }
    let Ok(count) = u32::try_from(face_count) else {
        return None;
    };
    let mut found = None;
    for group in groups.values() {
        let exact = group.len() == face_count && group.keys().copied().eq(0..count);
        if !exact {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(group);
    }
    found
}

fn assign_owners(faces: &mut [EmittedFace], group: &BTreeMap<u32, FaceOwner>) {
    for face in faces {
        let Ok(ordinal) = u32::try_from(face.ordinal) else {
            continue;
        };
        let Some(owner) = group.get(&ordinal) else {
            continue;
        };
        face.face = Some(owner.face.clone());
        face.body = Some(owner.body.clone());
    }
}

fn assign_point_run_owners(
    faces: &mut [EmittedFace],
    group: &BTreeMap<u32, FaceOwner>,
    coordinates: &Coordinates<'_>,
) {
    let in_face_order = faces.iter().all(|face| {
        u32::try_from(face.ordinal)
            .ok()
            .and_then(|ordinal| group.get(&ordinal))
            .is_some_and(|owner| triangles_on_carrier(&face.triangles, owner, coordinates))
    });
    if in_face_order {
        assign_owners(faces, group);
        return;
    }
    let mut used = BTreeSet::new();
    for face in faces {
        let Some(ordinal) = unique_plane_face(face, group, coordinates) else {
            continue;
        };
        if !used.insert(ordinal) {
            continue;
        }
        let Ok(key) = u32::try_from(ordinal) else {
            continue;
        };
        let Some(owner) = group.get(&key) else {
            continue;
        };
        face.ordinal = ordinal;
        face.face = Some(owner.face.clone());
        face.body = Some(owner.body.clone());
    }
}

fn unique_plane_face(
    face: &EmittedFace,
    group: &BTreeMap<u32, FaceOwner>,
    coordinates: &Coordinates<'_>,
) -> Option<usize> {
    match matching_owners(face, group, coordinates, true) {
        OwnerMatch::One(ordinal) => Some(ordinal),
        OwnerMatch::Several => None,
        OwnerMatch::None => match matching_owners(face, group, coordinates, false) {
            OwnerMatch::One(ordinal) => Some(ordinal),
            OwnerMatch::Several | OwnerMatch::None => None,
        },
    }
}

enum OwnerMatch {
    None,
    One(usize),
    Several,
}

fn matching_owners(
    face: &EmittedFace,
    group: &BTreeMap<u32, FaceOwner>,
    coordinates: &Coordinates<'_>,
    planes: bool,
) -> OwnerMatch {
    let mut found = None;
    for (ordinal, owner) in group {
        let matched = if planes {
            owner
                .plane
                .as_ref()
                .is_some_and(|plane| triangles_on_plane(&face.triangles, plane, coordinates))
        } else {
            owner.plane.is_none() && triangles_on_owner(&face.triangles, owner, coordinates)
        };
        if !matched {
            continue;
        }
        if found.is_some() {
            return OwnerMatch::Several;
        }
        found = usize::try_from(*ordinal).ok();
    }
    found.map_or(OwnerMatch::None, OwnerMatch::One)
}

fn triangles_on_plane(
    triangles: &[[u32; 3]],
    plane: &Plane,
    coordinates: &Coordinates<'_>,
) -> bool {
    if triangles.is_empty() {
        return false;
    }
    triangles.iter().all(|triangle| {
        triangle.iter().all(|handle| {
            coordinates
                .lookup(*handle)
                .is_some_and(|point| point_run::on_plane(point, plane))
        })
    })
}

/// Whether every triangle vertex lies on the carrier of `owner`.
fn triangles_on_carrier(
    triangles: &[[u32; 3]],
    owner: &FaceOwner,
    coordinates: &Coordinates<'_>,
) -> bool {
    if let Some(plane) = owner.plane.as_ref() {
        return triangles_on_plane(triangles, plane, coordinates);
    }
    let Some(surface) = owner.surface.as_ref() else {
        return false;
    };
    !triangles.is_empty()
        && triangles.iter().flatten().all(|handle| {
            coordinates
                .lookup(*handle)
                .is_some_and(|point| point_run::on_surface(point, surface))
        })
}

/// Whether every triangle vertex lies on the carrier and in the loop box of
/// `owner`, which is not a plane.
fn triangles_on_owner(
    triangles: &[[u32; 3]],
    owner: &FaceOwner,
    coordinates: &Coordinates<'_>,
) -> bool {
    triangles_on_carrier(triangles, owner, coordinates)
        && triangles.iter().flatten().all(|handle| {
            coordinates.lookup(*handle).is_some_and(|point| {
                owner
                    .aabb
                    .is_some_and(|(min, max)| point_in_aabb(point, min, max))
            })
        })
}

fn point_in_aabb(point: [f64; 3], min: [f64; 3], max: [f64; 3]) -> bool {
    (0..3).all(|axis| point[axis] + 2.0e-3 >= min[axis] && point[axis] - 2.0e-3 <= max[axis])
}

fn face_surface(
    index: &TopologyIndex<'_>,
    families: &FaceFamilies,
    face: &cadmpeg_ir::topology::Face,
) -> Option<SurfaceGeometry> {
    if !families
        .get(&face.id)
        .is_some_and(crate::face_family::FaceFamily::is_point_run)
    {
        return None;
    }
    index
        .surfaces
        .get(&face.surface)
        .map(|surface| surface.geometry.clone())
}

fn face_loop_aabb(
    index: &TopologyIndex<'_>,
    families: &FaceFamilies,
    face: &cadmpeg_ir::topology::Face,
) -> Option<([f64; 3], [f64; 3])> {
    if !families
        .get(&face.id)
        .is_some_and(crate::face_family::FaceFamily::is_point_run)
    {
        return None;
    }
    let mut minimum = [f64::INFINITY; 3];
    let mut maximum = [f64::NEG_INFINITY; 3];
    let mut any = false;
    for loop_id in face.loops.stated() {
        let loop_ = index.loops.get(loop_id)?;
        let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &loop_.boundary else {
            continue;
        };
        for coedge_id in ring.coedges() {
            let coedge = index.coedges.get(coedge_id)?;
            let edge = index.edges.get(&coedge.edge)?;
            let ends = edge.ends.as_ref()?;
            for vertex_id in [&ends.start, &ends.end] {
                let vertex = index.vertices.get(vertex_id)?;
                let point = index.points.get(&vertex.point)?;
                expand_aabb(&mut minimum, &mut maximum, point.position().get());
                any = true;
            }
            if let (Some(curve_id), Some(range)) = (edge.curve(), edge.param_range()) {
                let curve = index.curves.get(curve_id)?;
                if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry
                {
                    let [start, end] = *range.as_raw();
                    expand_circle_aabb(circle, start, end, &mut minimum, &mut maximum);
                    any = true;
                }
            }
        }
    }
    any.then_some((minimum, maximum))
}

fn expand_aabb(minimum: &mut [f64; 3], maximum: &mut [f64; 3], point: cadmpeg_ir::math::Point3) {
    for (axis, coordinate) in [point.x, point.y, point.z].into_iter().enumerate() {
        minimum[axis] = minimum[axis].min(coordinate);
        maximum[axis] = maximum[axis].max(coordinate);
    }
}

fn circle_point(
    circle: &cadmpeg_ir::geometry::analytic::CircleCurve,
    angle: f64,
) -> cadmpeg_ir::math::Point3 {
    let center = circle.center().get();
    let axis = circle.frame().axis().as_raw();
    let reference = circle.frame().reference().as_raw();
    let binormal = axis.cross(*reference);
    let radius = circle.radius().get();
    let (sine, cosine) = angle.sin_cos();
    cadmpeg_ir::math::Point3::new(
        center.x + radius * (reference.x * cosine + binormal.x * sine),
        center.y + radius * (reference.y * cosine + binormal.y * sine),
        center.z + radius * (reference.z * cosine + binormal.z * sine),
    )
}

fn expand_circle_aabb(
    circle: &cadmpeg_ir::geometry::analytic::CircleCurve,
    start: f64,
    end: f64,
    minimum: &mut [f64; 3],
    maximum: &mut [f64; 3],
) {
    expand_aabb(minimum, maximum, circle_point(circle, start));
    expand_aabb(minimum, maximum, circle_point(circle, end));
    let axis = circle.frame().axis().as_raw();
    let reference = circle.frame().reference().as_raw();
    let binormal = axis.cross(*reference);
    let reference = [reference.x, reference.y, reference.z];
    let binormal = [binormal.x, binormal.y, binormal.z];
    for axis in 0..3 {
        if reference[axis] == 0.0 && binormal[axis] == 0.0 {
            continue;
        }
        let critical = binormal[axis].atan2(reference[axis]);
        for angle in [critical, critical + std::f64::consts::PI] {
            if angle_in_range(angle, start, end) {
                expand_aabb(minimum, maximum, circle_point(circle, angle));
            }
        }
    }
}

fn angle_in_range(angle: f64, start: f64, end: f64) -> bool {
    let (lo, hi) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let span = hi - lo;
    if span >= std::f64::consts::TAU {
        return true;
    }
    let delta = (angle - lo).rem_euclid(std::f64::consts::TAU);
    delta <= span
}

fn face_plane(
    index: &TopologyIndex<'_>,
    families: &FaceFamilies,
    face: &cadmpeg_ir::topology::Face,
) -> Option<Plane> {
    if !families
        .get(&face.id)
        .is_some_and(crate::face_family::FaceFamily::is_point_run)
    {
        return None;
    }
    let surface = index.surfaces.get(&face.surface)?;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        return None;
    };
    let origin = plane.origin().get();
    let normal = plane.frame().axis().as_raw();
    Some(Plane {
        origin: [origin.x, origin.y, origin.z],
        normal: [normal.x, normal.y, normal.z],
    })
}

fn partition(faces: Vec<EmittedFace>) -> Vec<Vec<EmittedFace>> {
    let mut by_body: BTreeMap<String, Vec<EmittedFace>> = BTreeMap::new();
    let mut bare = Vec::new();
    for face in faces {
        if let Some(body) = face.body.as_ref() {
            by_body
                .entry(body.as_str().to_owned())
                .or_default()
                .push(face);
        } else {
            bare.push(face);
        }
    }
    if by_body.len() == 1 && bare.is_empty() {
        return by_body.into_values().collect();
    }
    if by_body.is_empty() {
        return vec![bare];
    }
    let mut pieces: Vec<_> = by_body.into_values().collect();
    if !bare.is_empty() {
        pieces.push(bare);
    }
    pieces
}

fn tessellation_from_faces(
    label: &str,
    faces: &[EmittedFace],
    run: &FaceRun,
    coordinates: &Coordinates<'_>,
) -> Option<Tessellation> {
    let mut handles = BTreeSet::new();
    for face in faces {
        for triangle in &face.triangles {
            if distinct_handles(triangle) {
                handles.extend(triangle.iter().copied());
            }
        }
    }
    // An edge row that touches this piece keeps its interior samples, which
    // no triangle need use.
    let mut samples = Vec::new();
    for row in &run.edges {
        if row.iter().any(|handle| handles.contains(handle)) {
            samples.extend(
                row.iter()
                    .copied()
                    .filter(|handle| coordinates.lookup(*handle).is_some()),
            );
        }
    }
    handles.extend(samples);
    let mut index_of = BTreeMap::new();
    let mut order = Vec::new();
    for handle in handles {
        let Ok(index) = u32::try_from(order.len()) else {
            return None;
        };
        index_of.insert(handle, index);
        order.push(handle);
    }
    if order.is_empty() {
        return None;
    }
    let mut positions = Vec::new();
    for handle in &order {
        let point = coordinates.lookup(*handle)?;
        if !point.iter().copied().all(f64::is_finite) {
            return None;
        }
        positions.push(Point3::new(point[0], point[1], point[2]));
    }
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    for face in faces {
        let start = triangles.len();
        for triple in &face.triangles {
            if !distinct_handles(triple) {
                continue;
            }
            triangles.push([
                *index_of.get(&triple[0])?,
                *index_of.get(&triple[1])?,
                *index_of.get(&triple[2])?,
            ]);
        }
        if triangles.len() == start {
            continue;
        }
        let mut ordinals = Vec::new();
        for index in start..triangles.len() {
            let Ok(ordinal) = u32::try_from(index) else {
                return None;
            };
            ordinals.push(ordinal);
        }
        let mut group = TessellationTriangleGroup::new(Some(face.ordinal.to_string()), ordinals);
        if let Some(face_id) = &face.face {
            group = group.with_face(face_id.clone());
        }
        groups.push(group);
    }
    if triangles.is_empty() {
        return None;
    }
    let body = shared_body(faces);
    let keyed = body.is_some() && groups.iter().all(|group| group.face.is_some());
    if !keyed {
        for group in &mut groups {
            group.face = None;
        }
    }
    let of = if keyed {
        let body = body?;
        let covered = groups
            .iter()
            .filter_map(|group| group.face.clone())
            .collect();
        Meshed::Body {
            body,
            faces: covered,
        }
    } else {
        Meshed::Unresolved
    };
    let feature = feature_edges(&run.edges, &index_of);
    let Ok(mesh) = TessellationMesh::from_list_lanes(positions, triangles, None) else {
        return None;
    };
    let Ok(id) = TessellationId::mint(format!("catia:standard:tessellation#{label}")) else {
        return None;
    };
    let Ok(tessellation) = Tessellation::new(id, mesh, Vec::new()) else {
        return None;
    };
    let Ok(tessellation) = tessellation.with_of(of).with_triangle_groups(groups) else {
        return None;
    };
    let Ok(tessellation) = tessellation.with_feature_edges(feature) else {
        return None;
    };
    tessellation
        .with_chordal_deflection(run.sag.map(f64::from))
        .ok()
}

const fn distinct_handles(triangle: &[u32; 3]) -> bool {
    triangle[0] != triangle[1] && triangle[1] != triangle[2] && triangle[0] != triangle[2]
}

fn shared_body(faces: &[EmittedFace]) -> Option<BodyId> {
    let mut shared = None;
    for face in faces {
        let candidate = face.body.as_ref()?;
        match &shared {
            Some(existing) if existing != candidate => return None,
            None => shared = Some(candidate.clone()),
            Some(_) => {}
        }
    }
    shared
}

fn feature_edges(edges: &[EdgeRow], index_of: &BTreeMap<u32, u32>) -> Vec<[u32; 2]> {
    let mut feature = BTreeSet::new();
    for row in edges {
        for pair in row.windows(2) {
            let (Some(&start), Some(&end)) = (index_of.get(&pair[0]), index_of.get(&pair[1]))
            else {
                continue;
            };
            if start == end {
                continue;
            }
            let edge = if start < end {
                [start, end]
            } else {
                [end, start]
            };
            feature.insert(edge);
        }
    }
    feature.into_iter().collect()
}

fn row_bits(rows: &[[f32; 3]]) -> BTreeSet<[u64; 3]> {
    rows.iter()
        .map(|point| point.map(|coordinate| f64::from(coordinate).to_bits()))
        .collect()
}

fn holds_most_vertices(rows: &BTreeSet<[u64; 3]>, run: &ParsedRun) -> bool {
    let held = run
        .vertices
        .iter()
        .filter(|point| rows.contains(&point.map(f64::to_bits)))
        .count();
    2 * held > run.vertices.len()
}

fn select_table(run: &ParsedRun, tables: &[VisualizationTable]) -> Option<usize> {
    let want: BTreeSet<[u64; 3]> = run
        .vertices
        .iter()
        .map(|point| point.map(f64::to_bits))
        .collect();
    if want.is_empty() {
        return None;
    }
    let containing: Vec<usize> = tables
        .iter()
        .enumerate()
        .filter(|(_, table)| want.is_subset(&row_bits(&table.rows)))
        .map(|(index, _)| index)
        .collect();
    if containing.len() == 1 {
        return containing.first().copied();
    }
    if containing.is_empty() {
        return None;
    }
    containing
        .into_iter()
        .filter(|&index| tables[index].at < run.vertex_at)
        .max_by_key(|&index| tables[index].at)
}

fn vertex_table_at(bytes: &[u8], from: usize, vertices: &[[f64; 3]]) -> Option<usize> {
    let mut start = from;
    while start.checked_add(2)? <= bytes.len() {
        let relative = bytes[start..]
            .windows(2)
            .position(|window| window == [0x01, 0x06])?;
        let at = start.checked_add(relative)?;
        start = at.checked_add(1)?;
        let Some(points) = vertex_coordinates(bytes, at) else {
            continue;
        };
        if points == vertices {
            return Some(at);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{attach, FAMILY_ONE_DELIMITER};
    use crate::visualization_table::{CoordinateTables, VisualizationTables};
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::report::decode::DecodeTransfer;
    use cadmpeg_ir::tessellation::Meshed;

    use crate::loss::CatiaLossCode;

    fn indexed_table(bytes: &[u8]) -> Option<Vec<[f32; 3]>> {
        match VisualizationTables::read(bytes).coordinates() {
            CoordinateTables::One(table) => Some(table.rows.clone()),
            CoordinateTables::Absent | CoordinateTables::Several(_) => None,
        }
    }

    fn report() -> DecodeBody {
        DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ))
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn mode1(points: &[[f32; 3]]) -> Vec<u8> {
        mode1_counts(points, points.len())
    }

    fn mode1_counts(points: &[[f32; 3]], secondary: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 0xff]);
        let count = u32::try_from(points.len()).expect("count");
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&u32::try_from(secondary).expect("secondary").to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    fn triangle(handles: [u16; 3]) -> Vec<u8> {
        let mut bytes = vec![0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
        for handle in handles {
            bytes.extend_from_slice(&handle.to_be_bytes());
        }
        bytes
    }

    fn spine(packets: &[Vec<u8>], edge: Option<&[u16]>, vertices: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for packet in packets {
            bytes.extend_from_slice(packet);
        }
        for _ in packets {
            bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
        }
        match edge {
            Some(handles) => {
                let count = u8::try_from(handles.len()).expect("edge handle count");
                bytes.extend_from_slice(&[0x01, 0x01, 0x01, 0x02, count]);
                for handle in handles {
                    bytes.extend_from_slice(&handle.to_be_bytes());
                }
            }
            None => bytes.extend_from_slice(&[0x01, 0x01, 0x00]),
        }
        bytes.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[0x01, 0x02, 0x00]);
        bytes.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        let count = u8::try_from(vertices.len()).expect("vertex count");
        bytes.extend_from_slice(&[0x01, 0x06, count]);
        for point in vertices {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    #[test]
    fn mode1_table_is_handle_order() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert_eq!(
            indexed_table(&mode1(&points)).as_deref(),
            Some(points.as_slice())
        );
    }

    #[test]
    fn mode0_table_reconstructs_prefix_codes() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 0xff]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        // code 0, then code 1: read XYZ and repeat it.
        bytes.push(0x04);
        bytes.push(0xff);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn a_one_byte_scalar_count_reconstructs_the_same_rows() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x00, 0x00, 0x00, 0x00]);
        // code 0, then code 1. The scalar count is the one-byte form of `count()`.
        bytes.push(0x04);
        bytes.push(3);
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn an_attribute_prefix_is_not_the_coordinate_table() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x01, 0x00, 0x01, 0x02]);
        bytes.extend_from_slice(&f32s(&[9.0, 8.0, 7.0, 6.0]));
        bytes.push(0x00);
        bytes.push(0x04);
        bytes.push(3);
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn identical_counted_tables_admit_one_coordinate_table() {
        let points = [[1.0, 2.0, 3.0]];
        let mut bytes = mode1(&points);
        bytes.extend_from_slice(&mode1(&points));
        assert_eq!(indexed_table(&bytes).as_deref(), Some(points.as_slice()));
    }

    fn spine_width_two_family_one(packets: &[Vec<u8>], vertices: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for packet in packets {
            bytes.extend_from_slice(packet);
        }
        for _ in packets {
            bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
        }
        bytes.extend_from_slice(&[0x01, 0x02, 0x00]);
        bytes.extend_from_slice(&FAMILY_ONE_DELIMITER);
        let count = u8::try_from(vertices.len()).expect("vertex count");
        bytes.extend_from_slice(&[0x01, 0x06, count]);
        for point in vertices {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    #[test]
    fn a_width_two_family_one_delimiter_emits_the_trim_triangles() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine_width_two_family_one(&[triangle([0, 1, 2])], &points);
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 3, 3, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(9);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshDelimiterAssumed.kind()
        }));
    }

    #[test]
    fn a_delimiter_run_that_emits_nothing_does_not_charge_the_standard_mesh() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&spine_width_two_family_one(&[triangle([9, 9, 9])], &points));
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 3, 3, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(9);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(report.losses.iter().all(|loss| {
            loss.code != CatiaLossCode::GeometryDisplayMeshDelimiterAssumed.kind()
        }));
    }

    #[test]
    fn a_one_byte_count_table_emits_the_trim_triangles() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 3, 3, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(9);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn a_token_whose_walk_does_not_close_is_ordinary_data() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(3);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn a_mode1_table_admits_a_secondary_count_below_the_entry_count() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert_eq!(
            indexed_table(&mode1_counts(&points, 1)).as_deref(),
            Some(points.as_slice())
        );
    }

    #[test]
    fn disagreeing_tables_pair_to_the_run_vertex_table() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        bytes.extend_from_slice(&mode1(&[[4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [1.0, 1.0, 1.0]]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn disagreeing_tables_without_a_matching_vertex_table_stay_unread() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&mode1(&[[4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [1.0, 1.0, 1.0]]));
        bytes.extend_from_slice(&mode1(&[[2.0, 2.0, 2.0], [3.0, 3.0, 3.0], [4.0, 4.0, 4.0]]));
        let mut ir = CadIr::empty();
        let mut report = report();
        let unread = attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(ir.model.tessellations.is_empty());
        assert!(unread);
    }

    #[test]
    fn two_containing_tables_select_the_nearest_preceding_table() {
        let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let first = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [9.0, 9.0, 9.0],
        ];
        let second = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [8.0, 8.0, 8.0],
        ];
        let mut bytes = mode1(&first);
        bytes.extend_from_slice(&spine(&[triangle([0, 1, 2])], Some(&[0, 3, 1]), &vertices));
        bytes.extend_from_slice(&mode1(&second));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(ir.model.tessellations[0]
            .vertices()
            .iter()
            .any(|point| point.x == 9.0 && point.y == 9.0 && point.z == 9.0));
    }

    #[test]
    fn pairing_reads_tables_and_the_vertex_table_from_the_main_stream() {
        let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let first = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [9.0, 9.0, 9.0],
        ];
        let second = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [8.0, 8.0, 8.0],
        ];
        let mut main = mode1(&first);
        main.extend_from_slice(&spine(&[triangle([0, 1, 2])], Some(&[0, 3, 1]), &vertices));
        main.extend_from_slice(&mode1(&second));
        let mut file = mode1(&first);
        file.extend_from_slice(&mode1(&second));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&file, Some(&main)),
            &main,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(ir.model.tessellations[0]
            .vertices()
            .iter()
            .any(|point| point.x == 9.0 && point.y == 9.0 && point.z == 9.0));
        assert!(ir.model.tessellations[0]
            .vertices()
            .iter()
            .all(|point| !(point.x == 8.0 && point.y == 8.0 && point.z == 8.0)));
    }

    #[test]
    fn a_repeated_vertex_population_pairs_each_run_to_its_own_table() {
        let vertices = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let first = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [9.0, 9.0, 9.0],
        ];
        let second = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [8.0, 8.0, 8.0],
        ];
        let run = spine(&[triangle([0, 1, 2])], Some(&[0, 3, 1]), &vertices);
        let mut bytes = mode1(&first);
        bytes.extend_from_slice(&run);
        bytes.extend_from_slice(&mode1(&second));
        bytes.extend_from_slice(&run);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 2);
        assert!(ir.model.tessellations[0]
            .vertices()
            .iter()
            .any(|point| point.x == 9.0 && point.y == 9.0 && point.z == 9.0));
        assert!(ir.model.tessellations[1]
            .vertices()
            .iter()
            .any(|point| point.x == 8.0 && point.y == 8.0 && point.z == 8.0));
    }

    #[test]
    fn a_second_marker_refuses_the_table() {
        let mut bytes = mode1(&[[1.0, 2.0, 3.0]]);
        bytes.extend_from_slice(&mode1(&[[4.0, 5.0, 6.0]]));
        assert!(indexed_table(&bytes).is_none());
    }

    #[test]
    fn a_run_without_a_coordinate_table_emits_nothing() {
        let bytes = spine(
            &[triangle([0, 1, 2])],
            None,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn an_indexed_table_emits_the_trim_triangles_and_edge_segments() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine(
            &[triangle([0, 1, 2]), triangle([0, 2, 1])],
            Some(&[0, 1]),
            &points,
        );
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        let mesh = &ir.model.tessellations[0];
        assert_eq!(mesh.id.as_str(), "catia:standard:tessellation#0");
        assert_eq!(mesh.triangles(), vec![[0, 1, 2], [0, 2, 1]]);
        assert_eq!(mesh.feature_edges(), &[[0, 1]]);
        assert!(matches!(mesh.of, Meshed::Unresolved));
        assert_eq!(mesh.triangle_groups().len(), 2);
        assert_eq!(
            mesh.vertices()
                .iter()
                .map(|point| [point.x, point.y, point.z])
                .collect::<Vec<_>>(),
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]
        );
    }

    #[test]
    fn an_edge_sample_absent_from_the_triangles_keeps_its_segments() {
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        let mut bytes = spine(&[triangle([0, 1, 2])], Some(&[0, 3, 1]), &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        let mesh = &ir.model.tessellations[0];
        assert_eq!(mesh.vertices().len(), 4);
        assert_eq!(mesh.feature_edges(), &[[0, 3], [1, 3]]);
    }

    #[test]
    fn an_out_of_range_handle_omits_that_face_and_counts_it() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2]), triangle([0, 1, 9])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangle_count(), 1);
        assert_eq!(report.losses.len(), 1);
        assert_eq!(
            report.losses[0].code,
            CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
        );
        assert!(report.losses[0].message.starts_with('1'));
    }

    #[test]
    fn strip_parity_follows_the_trim_expansion() {
        let mut packet = vec![0x01, 0x42, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
        packet.extend_from_slice(&4u16.to_be_bytes());
        for handle in [0u16, 1, 2, 3] {
            packet.extend_from_slice(&handle.to_be_bytes());
        }
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let mut bytes = spine(&[packet], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert_eq!(
            ir.model.tessellations[0].triangles(),
            vec![[0, 1, 2], [2, 1, 3]]
        );
    }

    #[test]
    fn a_completed_motif_without_an_indexed_table_emits_nothing() {
        let mut packets = Vec::new();
        for handles in [[0u16, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]] {
            let mut packet = vec![0x01, 0x4a, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
            packet.extend_from_slice(&f32s(&[0.0, 0.0, 1.0]));
            packet.extend_from_slice(&4u16.to_be_bytes());
            for handle in handles {
                packet.extend_from_slice(&handle.to_be_bytes());
            }
            packets.push(packet);
        }
        let vertices: Vec<[f32; 3]> = (0..8u8).map(|index| [f32::from(index), 0.0, 0.0]).collect();
        let bytes = spine(&packets, None, &vertices);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(
            &VisualizationTables::select(&bytes, Some(&bytes)),
            &bytes,
            &mut ir,
            &mut report,
            &crate::face_family::FaceFamilies::default(),
        );
        assert!(report.losses.is_empty());
        assert!(ir.model.tessellations.is_empty());
    }

    /// One standard body whose faces are the ordinals below `count`.
    fn standard_faces(count: usize) -> (CadIr, crate::face_family::FaceFamilies) {
        let mut ir = CadIr::empty();
        let body = cadmpeg_ir::ids::BodyId::mint("catia:standard:body#0").expect("id");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:standard:region#0").expect("id");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:standard:shell#0").expect("id");
        let surface = cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("id");
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: body.clone(),
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            region.clone(),
            body,
            Vec::new(),
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        let mut families = crate::face_family::FaceFamilies::default();
        for ordinal in 0..count {
            let face = cadmpeg_ir::ids::FaceId::mint(format!("catia:standard:face#{ordinal}"))
                .expect("id");
            ir.geometry.faces.push(cadmpeg_ir::topology::Face {
                id: face.clone(),
                shell: shell.clone(),
                surface: surface.clone(),
                sense: cadmpeg_ir::topology::Sense::Forward,
                loops: cadmpeg_ir::topology::FaceLoops::Unspecified { loops: Vec::new() },
                name: None,
                color: None,
                tolerance: None,
            });
            families
                .record_standard(face, ordinal)
                .expect("standard face ordinal");
        }
        (ir, families)
    }

    #[test]
    fn a_unique_face_group_keys_the_tessellation_to_its_body() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let (mut ir, families) = standard_faces(1);
        let mut report = report();
        attach(
            &VisualizationTables::read(&bytes),
            &bytes,
            &mut ir,
            &mut report,
            &families,
        );
        let mesh = &ir.model.tessellations[0];
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:standard:body#0")
        );
        assert_eq!(mesh.of.faces().len(), 1);
        assert_eq!(
            mesh.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:standard:face#0")
        );
    }

    /// A table, its declared chain, the face rows, and an inline point-run
    /// edge table that is not a handle row.
    fn declared_run(packets: &[Vec<u8>], face_rows: usize) -> Vec<u8> {
        let points: Vec<[f32; 3]> = (0..256u16)
            .map(|index| match index {
                0 => [0.0, 0.0, 0.0],
                1 => [1.0, 0.0, 0.0],
                2 => [0.0, 1.0, 0.0],
                _ => [f32::from(index), 1.0, 1.0],
            })
            .collect();
        let mut bytes = mode1(&points);
        bytes.extend_from_slice(&0.25f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x04, 0x02, 0x0a]);
        bytes.push(u8::try_from(packets.len()).expect("packet count"));
        for packet in packets {
            bytes.extend_from_slice(packet);
        }
        for _ in 0..face_rows {
            bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
        }
        bytes.extend_from_slice(&[0x01, 0x01, 0x01, 0x03, 0x02, 0x01]);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        bytes
    }

    #[test]
    fn a_declared_chain_that_ends_on_the_face_rows_keys_packet_to_face() {
        let empty = vec![0x01, 0x40, 0xff, 0x00, 0x00, 0x00, 0x00];
        let bytes = declared_run(&[empty, triangle([0, 1, 2])], 2);
        let (mut ir, families) = standard_faces(2);
        let mut report = report();
        attach(
            &VisualizationTables::read(&bytes),
            &bytes,
            &mut ir,
            &mut report,
            &families,
        );
        assert!(ir.model.tessellations.is_empty());
        assert!(super::attach_declared(
            &VisualizationTables::read(&bytes),
            &bytes,
            &mut ir,
            &mut report,
            &families
        ));
        assert!(report.losses.is_empty());
        let mesh = &ir.model.tessellations[0];
        assert_eq!(mesh.triangles(), vec![[0, 1, 2]]);
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:standard:body#0")
        );
        assert_eq!(
            mesh.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:standard:face#1")
        );
        assert_eq!(
            mesh.chordal_deflection()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            Some(0.25)
        );
    }

    #[test]
    fn a_declared_chain_with_another_packet_count_is_not_the_face_run() {
        let bytes = declared_run(&[triangle([0, 1, 2])], 2);
        let (mut ir, families) = standard_faces(2);
        let mut report = report();
        assert!(!super::attach_declared(
            &VisualizationTables::read(&bytes),
            &bytes,
            &mut ir,
            &mut report,
            &families
        ));
        assert!(ir.model.tessellations.is_empty());
    }

    #[test]
    fn the_standard_fixture_gains_no_display_mesh() {
        let part = crate::test_support::test_container::standard_catpart();
        crate::test_support::with_service_context(|ctx| {
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                cadmpeg_core::decode::View::over_retained(&part),
            )
            .expect("decode the standard fixture");
            assert!(decoded.ir.model.tessellations.is_empty());
            assert!(decoded.body.losses.iter().all(|loss| {
                loss.code != CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
            }));
        });
    }

    const CUBE: [[f32; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    const CUBE_FACES: [[u8; 4]; 6] = [
        [0, 1, 2, 3],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [0, 3, 7, 4],
    ];

    const CUBE_FRAMES: [[f32; 3]; 6] = [
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
    ];

    fn cube_frame_handle_trim(normal: [f32; 3], handles: [u8; 4]) -> Vec<u8> {
        let mut record = vec![0x01, 0x4a, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
        record.extend_from_slice(&f32s(&normal));
        record.push(0x04);
        record.extend_from_slice(&handles);
        record
    }

    fn cube_point_run_streams(vis_order: &[usize; 8]) -> (Vec<u8>, Vec<u8>) {
        let mut main = Vec::new();
        for (handles, normal) in CUBE_FACES.into_iter().zip(CUBE_FRAMES) {
            let mapped = handles.map(|handle| {
                vis_order
                    .iter()
                    .position(|&corner| corner == usize::from(handle))
                    .map(|index| u8::try_from(index).expect("handle"))
                    .expect("corner")
            });
            main.extend(cube_frame_handle_trim(normal, mapped));
        }
        for _ in 0..6 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x01, 0x0c]);
        for (start, end) in CUBE_EDGES {
            main.extend_from_slice(&[0x03, 0x02, 0x01]);
            main.extend_from_slice(&f32s(&CUBE[start]));
            main.extend_from_slice(&f32s(&CUBE[end]));
        }
        main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        main.extend_from_slice(&[0x01, 0x06, 0x08]);
        for corner in CUBE {
            main.extend_from_slice(&[0x05, 0x08, 0x01]);
            main.extend_from_slice(&f32s(&corner));
        }
        let centers: [[f32; 3]; 6] = [
            [5.0, 5.0, 0.0],
            [5.0, 5.0, 10.0],
            [5.0, 0.0, 5.0],
            [10.0, 5.0, 5.0],
            [5.0, 10.0, 5.0],
            [0.0, 5.0, 5.0],
        ];
        let mut surfaces = Vec::new();
        for (index, center) in centers.into_iter().enumerate() {
            let tag = u32::try_from(index).unwrap_or(0).saturating_add(1);
            let mut record = vec![0; crate::layout::analytic_surface_plane::LEN];
            record[..4].copy_from_slice(&tag.to_le_bytes());
            record[4] = 0x02;
            record[5] = 0x00;
            record[6] = 0x33;
            record[7] = 0x32;
            record[48] = 0x01;
            let mut cursor = 32;
            for coordinate in center {
                record[cursor..cursor + 4].copy_from_slice(&coordinate.to_le_bytes());
                cursor += 4;
            }
            surfaces.extend(record);
        }
        (main, surfaces)
    }

    fn counted_mode1(points: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
        bytes.push(u8::try_from(points.len()).expect("count"));
        bytes.push(u8::try_from(points.len()).expect("count"));
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    fn decode_point_run_mesh(vis_order: &[usize; 8]) -> cadmpeg_ir::codec::Decoded {
        let (mut main, surfaces) = cube_point_run_streams(vis_order);
        let points: Vec<[f32; 3]> = vis_order.iter().map(|&index| CUBE[index]).collect();
        main.extend_from_slice(&counted_mode1(&points));
        let file =
            crate::test_support::test_container::standard_catpart_from_streams(&main, &surfaces);
        crate::test_support::with_service_context(|ctx| {
            crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                cadmpeg_core::decode::View::over_retained(&file),
            )
            .expect("decode the point-run fixture")
        })
    }

    #[test]
    fn a_table_serves_a_run_when_it_holds_most_vertices_of_that_run() {
        let run = super::ParsedRun {
            run: super::FaceRun {
                face_start: 0,
                packets: Vec::new(),
                edges: Vec::new(),
                delimiter: false,
                sag: None,
            },
            vertices: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]],
            vertex_at: 0,
        };
        let table = [[7.0, 8.0, 9.0], [4.0, 5.0, 6.0]];
        assert!(super::holds_most_vertices(&super::row_bits(&table), &run));
        assert!(!super::holds_most_vertices(
            &super::row_bits(&table[..1]),
            &run
        ));
    }

    fn assert_point_run_mesh_keys(decoded: &cadmpeg_ir::codec::Decoded) {
        assert_eq!(decoded.ir.geometry.faces.len(), 6);
        assert_eq!(decoded.ir.model.tessellations.len(), 1);
        let mesh = &decoded.ir.model.tessellations[0];
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:point_run:body#0")
        );
        assert_eq!(mesh.triangle_groups().len(), 6);
        let mut keyed = mesh
            .triangle_groups()
            .iter()
            .map(|group| {
                group
                    .face
                    .as_ref()
                    .map(cadmpeg_ir::ids::FaceId::as_str)
                    .expect("face")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        keyed.sort();
        assert_eq!(
            keyed,
            [
                "catia:point_run:face#0",
                "catia:point_run:face#1",
                "catia:point_run:face#2",
                "catia:point_run:face#3",
                "catia:point_run:face#4",
                "catia:point_run:face#5",
            ]
        );
        assert!(decoded.body.losses.iter().all(|loss| {
            loss.code != CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
                && loss.code != CatiaLossCode::GeometryDisplayMeshTableUnreadable.kind()
        }));
    }

    #[test]
    fn a_point_run_solid_keys_its_display_mesh_to_its_faces() {
        let decoded = decode_point_run_mesh(&[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_point_run_mesh_keys(&decoded);
    }

    #[test]
    fn a_permuted_visualization_table_still_keys_point_run_faces_by_plane() {
        let decoded = decode_point_run_mesh(&[7, 6, 5, 4, 3, 2, 1, 0]);
        assert_point_run_mesh_keys(&decoded);
    }

    fn be_f32(value: f32, record: &mut [u8], at: usize) {
        record[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn write_bounds(record: &mut [u8], at: usize, center: [f32; 3], half: [f32; 3], radius: f32) {
        let values = [
            center[0], center[1], center[2], half[0], half[1], half[2], center[0], center[1],
            center[2], radius,
        ];
        for (index, value) in values.into_iter().enumerate() {
            let start = at + index * 4;
            record[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn cylinder_record(
        tag: u32,
        origin: [f32; 3],
        radius: f32,
        center: [f32; 3],
        half: [f32; 3],
    ) -> Vec<u8> {
        let mut record = vec![0; crate::layout::analytic_surface_cylinder::LEN];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x1a;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x33;
        be_f32(origin[0], &mut record, 8);
        be_f32(origin[1], &mut record, 12);
        be_f32(origin[2], &mut record, 16);
        be_f32(0.0, &mut record, 20);
        be_f32(0.0, &mut record, 24);
        be_f32(radius, &mut record, 28);
        write_bounds(&mut record, 32, center, half, 20.0);
        record[72] = 0x01;
        record
    }

    fn plane_record_bounded(tag: u32, center: [f32; 3], half: [f32; 3], sign: u8) -> Vec<u8> {
        let mut record = vec![0; crate::layout::analytic_surface_plane::LEN];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x02;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x32;
        write_bounds(&mut record, 8, center, half, 20.0);
        record[48] = sign;
        record
    }

    fn rotate_z(point: [f32; 3], angle: f32) -> [f32; 3] {
        let (sine, cosine) = angle.sin_cos();
        [
            point[0] * cosine - point[1] * sine,
            point[0] * sine + point[1] * cosine,
            point[2],
        ]
    }

    fn sample_rotated_arc(
        z: f32,
        start: f32,
        end: f32,
        first: [f32; 3],
        last: [f32; 3],
        n: u8,
        out: &mut Vec<u8>,
    ) {
        out.extend_from_slice(&[0x03, n, 0x01]);
        let count = usize::from(n);
        for index in 0..count {
            let point = if index == 0 {
                first
            } else if index + 1 == count {
                last
            } else {
                let t = f32::from(u8::try_from(index).expect("sample index"))
                    / f32::from(n.saturating_sub(1));
                let angle = start + (end - start) * t;
                [10.0 * angle.cos(), 10.0 * angle.sin(), z]
            };
            out.extend_from_slice(&f32s(&point));
        }
    }

    fn fan_trim(handles: &[u8]) -> Vec<u8> {
        let count = u8::try_from(handles.len()).expect("fan length");
        let mut record = vec![0x01, 0x44, 0x01, 0xff, count, 0x00, 0x00, 0x00];
        record.push(count);
        record.extend_from_slice(handles);
        record
    }

    fn cylinder_point_run_mesh() -> cadmpeg_ir::codec::Decoded {
        let turn = 5.625f32.to_radians();
        let bottom_a = rotate_z([10.0, 0.0, 0.0], turn);
        let bottom_b = rotate_z([-10.0, 0.0, 0.0], turn);
        let top_a = rotate_z([10.0, 0.0, 4.0], turn);
        let top_b = rotate_z([-10.0, 0.0, 4.0], turn);
        let verts = [bottom_a, bottom_b, top_a, top_b];
        let mesh_points = [
            bottom_a,
            bottom_b,
            top_a,
            top_b,
            [0.0, 10.0, 0.0],
            [0.0, 10.0, 4.0],
            [0.0, -10.0, 0.0],
            [0.0, -10.0, 4.0],
        ];
        let mut main = Vec::new();
        main.extend(fan_trim(&[0, 4, 1]));
        main.extend(fan_trim(&[2, 3, 5]));
        main.extend(fan_trim(&[0, 2, 5, 4]));
        main.extend(fan_trim(&[1, 6, 7, 3]));
        for _ in 0..4 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x01, 0x04]);
        sample_rotated_arc(
            0.0,
            turn,
            turn + std::f32::consts::PI,
            verts[0],
            verts[1],
            5,
            &mut main,
        );
        sample_rotated_arc(
            0.0,
            turn + std::f32::consts::PI,
            turn + std::f32::consts::TAU,
            verts[1],
            verts[0],
            5,
            &mut main,
        );
        sample_rotated_arc(
            4.0,
            turn,
            turn + std::f32::consts::PI,
            verts[2],
            verts[3],
            5,
            &mut main,
        );
        sample_rotated_arc(
            4.0,
            turn + std::f32::consts::PI,
            turn + std::f32::consts::TAU,
            verts[3],
            verts[2],
            5,
            &mut main,
        );
        main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        main.extend_from_slice(&[0x01, 0x02, 0x02]);
        for (start, end) in [(verts[0], verts[2]), (verts[1], verts[3])] {
            main.extend_from_slice(&[0x03, 0x02, 0x01]);
            main.extend_from_slice(&f32s(&start));
            main.extend_from_slice(&f32s(&end));
        }
        main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        main.extend_from_slice(&[0x01, 0x06, 0x04]);
        for corner in verts {
            main.extend_from_slice(&[0x05, 0x08, 0x01]);
            main.extend_from_slice(&f32s(&corner));
        }
        main.extend_from_slice(&counted_mode1(&mesh_points));
        let mut surfaces = Vec::new();
        surfaces.extend(cylinder_record(
            1,
            [0.0, 0.0, 0.0],
            10.0,
            [0.0, 4.0, 2.0],
            [10.1, 6.1, 2.1],
        ));
        surfaces.extend(cylinder_record(
            2,
            [0.0, 0.0, 0.0],
            10.0,
            [0.0, -4.0, 2.0],
            [10.1, 6.1, 2.1],
        ));
        surfaces.extend(plane_record_bounded(
            3,
            [0.0, 0.0, 0.0],
            [10.1, 10.1, 0.0],
            0xff,
        ));
        surfaces.extend(plane_record_bounded(
            4,
            [0.0, 0.0, 4.0],
            [10.1, 10.1, 0.0],
            0x01,
        ));
        let file =
            crate::test_support::test_container::standard_catpart_from_streams(&main, &surfaces);
        crate::test_support::with_service_context(|ctx| {
            crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                cadmpeg_core::decode::View::over_retained(&file),
            )
            .expect("decode the cylinder point-run fixture")
        })
    }

    #[test]
    fn a_cylinder_point_run_solid_keys_its_display_mesh_to_its_faces() {
        let decoded = cylinder_point_run_mesh();
        assert_eq!(decoded.ir.geometry.faces.len(), 4);
        assert_eq!(decoded.ir.model.tessellations.len(), 1);
        let mesh = &decoded.ir.model.tessellations[0];
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:point_run:body#0")
        );
        let mut keyed = mesh
            .triangle_groups()
            .iter()
            .map(|group| {
                group
                    .face
                    .as_ref()
                    .map(cadmpeg_ir::ids::FaceId::as_str)
                    .expect("face")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        keyed.sort();
        assert_eq!(
            keyed,
            [
                "catia:point_run:face#0",
                "catia:point_run:face#1",
                "catia:point_run:face#2",
                "catia:point_run:face#3",
            ]
        );
        assert!(decoded.body.losses.iter().all(|loss| {
            loss.code != CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
                && loss.code != CatiaLossCode::GeometryDisplayMeshTableUnreadable.kind()
        }));
    }

    #[test]
    fn each_mesh_bound_run_keys_its_triangles_and_colors_to_its_own_body() {
        use crate::test_support::test_point_run::{CylinderStore, FACE_COUNT};

        let (main, surfaces) = CylinderStore::streams(&[
            CylinderStore::new([0.0; 3]),
            CylinderStore::new([0.0, 0.0, 100.0]),
        ]);
        let file =
            crate::test_support::test_container::standard_catpart_from_streams(&main, &surfaces);
        let decoded = crate::test_support::with_service_context(|ctx| {
            crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                cadmpeg_core::decode::View::over_retained(&file),
            )
            .expect("decode two point-run stores")
        });
        let keyed: Vec<(Option<&str>, Vec<Option<&str>>)> = decoded
            .ir
            .model
            .tessellations
            .iter()
            .map(|mesh| {
                (
                    mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
                    mesh.triangle_groups()
                        .iter()
                        .map(|group| group.face.as_ref().map(cadmpeg_ir::ids::FaceId::as_str))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            keyed,
            [
                (
                    Some("catia:point_run:body#0"),
                    vec![
                        Some("catia:point_run:face#0"),
                        Some("catia:point_run:face#1"),
                        Some("catia:point_run:face#2"),
                        Some("catia:point_run:face#3"),
                    ]
                ),
                (
                    Some("catia:point_run:body#1"),
                    vec![
                        Some("catia:point_run:face#4"),
                        Some("catia:point_run:face#5"),
                        Some("catia:point_run:face#6"),
                        Some("catia:point_run:face#7"),
                    ]
                ),
            ]
        );
        assert_eq!(decoded.ir.model.appearance_bindings.len(), 2 * FACE_COUNT);
    }
}
