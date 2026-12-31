// SPDX-License-Identifier: Apache-2.0
//! Triangle mesh to faceted B-rep.
//!
//! [`add_mesh_body`] turns one closed (or nearly closed) triangle mesh into
//! one [`Body`](cadmpeg_ir::topology::Body) of a [`CadIr`]: planar faces with
//! straight edges, built as follows.
//!
//! 1. Vertices within the weld tolerance weld through a deterministic grid
//!    (neighbour cells included). The tolerance is
//!    [`MeshBrepOptions::weld_tolerance_mm`], raised to a few single-precision
//!    steps of the largest coordinate when that is larger.
//! 2. Triangles with a repeated vertex or an area below
//!    `MIN_TRIANGLE_AREA_MM2` are dropped and counted.
//! 3. T-junctions close: a vertex of an unpaired edge that lies within
//!    `T_JUNCTION_TOLERANCE_MM` of another unpaired edge, strictly between its
//!    end points, splits that edge and its triangle. Work is bounded by
//!    `MAX_REPAIR_ROUNDS` and a probe budget.
//! 4. Cracks close: end points of unpaired edges within `CRACK_TOLERANCE_MM`
//!    of each other merge, and step 3 runs again.
//! 5. Half-edges pair up. Edges used once are open. At an edge used more than
//!    twice, the triangles pair up around the edge when they alternate in
//!    direction (solids that touch along an edge). Edges used more than twice
//!    otherwise, or twice in the same direction, are non-manifold. Open and
//!    non-manifold half-edges stay unpaired, so each becomes an edge of its
//!    own with a single coedge, and the body is a sheet.
//! 6. Triangles join into components through paired edges. A closed component
//!    inside no other closed component bounds a solid and has a positive
//!    signed volume; one inside another bounds a void and has a negative
//!    volume. Components of the wrong sign are reversed, except that a void
//!    thinner than `THIN_COMPONENT_FACTOR` plane tolerances keeps its winding
//!    and its geometry without reversal. In a closed component with no usable
//!    volume, exact opposite-winding triangle pairs reduce to a single side so
//!    double-sided surfaces survive once as open sheets; any remaining
//!    zero-volume closed component is kept and makes the body a sheet. Every
//!    open component is kept regardless of area.
//! 7. Triangles grow into planar regions against the region's own plane
//!    (`PLANE_DISTANCE_TOLERANCE_MM`, `PLANE_ANGLE_TOLERANCE_RAD`).
//! 8. Region boundaries chain into loops by walking triangle fans, which keeps
//!    loops of a pinched region apart. The only counter-clockwise loop is the
//!    outer loop; a region with no such unique loop lists its loops
//!    unclassified. A region with several or no counter-clockwise loops (a
//!    planar triangulation that covers part of its plane twice) splits into
//!    one region per triangle.
//! 9. Boundary vertices where exactly two edges meet are dropped when they lie
//!    within `COLLINEAR_TOLERANCE_MM` of the merged straight edge. If that
//!    produces an inconsistent pairing the module falls back to keeping every
//!    boundary vertex.
//! 10. The faces of one component form one shell. Each outer component bounds
//!     its own region, and a void component is a further shell of the region
//!     of the component that contains it. Disjoint solids are therefore
//!     several regions of a body, or bodies of their own with
//!     [`MeshBrepOptions::separate_bodies`].
//! 11. A face whose only loop shrank to two coedges has no area and is
//!     removed, its two neighbours sharing the edge instead. Importers that
//!     triangulate a face from its loop mis-measure a two-coedge face, so none
//!     is emitted. A closed shell of fewer than four faces is kept and marks
//!     the body a sheet.
//!
//! Faces whose triangles are not planar (curved surfaces) come out as many
//! small planar faces. With [`MeshBrepOptions::recognize_curved`], a patch of
//! such faces whose vertices lie on a cylinder, cone, sphere or torus becomes
//! one face, or two where it closes around its axis. Its edges are lines, arcs
//! and splines that lie on both of their faces, or that are near them and
//! state the distance as their tolerance. A patch with an edge that has no
//! such curve, or with edges that cross, stays planar.
//!
//! Ids are `<namespace>:<kind>#<scope>:<n>`, with [`MeshInput::namespace`],
//! `scope` the encoded [`MeshInput::scope`], and `<n>` a deterministic counter. Distinct bodies of
//! one model need distinct scopes. Entities are appended to the arenas in
//! creation order; the caller runs [`CadIr::finalize`] afterwards.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) use shape::perpendicular;

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey};
use cadmpeg_ir::math::array::{cross, sub};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::unknown::part::Cause;

mod adjacency;
mod clash;
mod curved;
mod edges;
mod emit;
mod geom;
mod loops;
mod mesh;
mod nesting;
mod regions;
mod repair;
mod runs;
mod shape;
mod simplify;
#[cfg(test)]
mod tests;
mod weld;

/// The weld distance of the default options.
pub const WELD_TOLERANCE_MM: f64 = 0.001;

/// The weld distance of the second try on a mesh that does not close.
pub const FINE_WELD_TOLERANCE_MM: f64 = 1.0e-6;

/// Most triangles of one mesh.
// resource-cap: MAX_TRIANGLES = 2
pub const MAX_TRIANGLES: usize = 5_000_000;

// resource-cap: MAX_COORDINATE_MM = 2
const MAX_COORDINATE_MM: f64 = 1.0e9;

/// Most points of one mesh.
// resource-cap: MAX_POSITIONS = 2
pub const MAX_POSITIONS: usize = 15_000_000;

/// Most triangles of a mesh whose curved faces are searched. A larger one is
/// often a scan and keeps its plane faces.
// resource-cap: MAX_RECOGNIZED_TRIANGLES = 4
pub(crate) const MAX_RECOGNIZED_TRIANGLES: usize = 200_000;

const PLANE_DISTANCE_TOLERANCE_MM: f64 = 0.001;

const PLANE_ANGLE_TOLERANCE_RAD: f64 = 2.0e-3;

const SLIVER_ANGLE_LIMIT_RAD: f64 = 0.35;

const MIN_TRIANGLE_AREA_MM2: f64 = 1.0e-10;

const COLLINEAR_TOLERANCE_MM: f64 = 0.001;

const T_JUNCTION_TOLERANCE_MM: f64 = 0.01;

const WELD_ULP_FACTOR: f64 = 8.0;

// resource-cap: MAX_REPAIR_ROUNDS = 4
const MAX_REPAIR_ROUNDS: usize = 8;

const REPAIR_PROBES_PER_TRIANGLE: usize = 64;

// resource-cap: MAX_REPAIR_PROBES = 4
const MAX_REPAIR_PROBES: usize = 1 << 16;

const REPAIR_SAMPLE_CELL_FACTOR: f64 = 4.0;

const MIN_REVERSAL_VOLUME_MM3: f64 = 1.0e-9;

const THIN_COMPONENT_FACTOR: f64 = 2.0;

const NESTING_BBOX_SLACK_MM: f64 = 0.001;

// resource-cap: MAX_NESTING_RAY_TESTS = 4
const MAX_NESTING_RAY_TESTS: usize = 1 << 27;

const CRACK_TOLERANCE_MM: f64 = 0.025;

const MIN_WEDGE_ANGLE_RAD: f64 = 1.0e-6;

/// Why a mesh gives no body.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeshBrepError {
    /// The mesh has no triangle.
    Empty,
    /// No triangle has an area.
    AllDegenerate,
    /// No triangle is left after the weld and the repairs.
    Collapsed,
    /// The mesh exceeds a limit.
    TooLarge,
    /// The weld distance is not positive and finite.
    InvalidTolerance,
    /// A triangle names an absent point.
    IndexOutOfRange {
        /// The triangle.
        triangle: usize,
        /// The point that it names.
        index: u32,
    },
    /// A point has a coordinate that is not finite.
    NonFinitePosition {
        /// The point.
        index: usize,
    },
    /// The placement of the body is not finite.
    NonFinitePlacement,
    /// A coordinate exceeds the limit.
    CoordinateTooLarge,
    /// An entity is not valid.
    Model(String),
    /// The conversion broke a rule of its own.
    Internal(&'static str),
}

impl std::fmt::Display for MeshBrepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("mesh has no triangles"),
            Self::AllDegenerate => f.write_str("every triangle of the mesh is degenerate"),
            Self::Collapsed => {
                f.write_str("no triangle of the mesh is left after the weld and the repairs")
            }
            Self::TooLarge => write!(
                f,
                "mesh exceeds {MAX_TRIANGLES} triangles or {MAX_POSITIONS} points"
            ),
            Self::InvalidTolerance => f.write_str("weld tolerance must be positive and finite"),
            Self::IndexOutOfRange { triangle, index } => {
                write!(f, "triangle {triangle} references missing point {index}")
            }
            Self::NonFinitePosition { index } => {
                write!(f, "point {index} has a non-finite coordinate")
            }
            Self::NonFinitePlacement => f.write_str("the placement of the body is not finite"),
            Self::CoordinateTooLarge => f.write_str("coordinate too large to weld"),
            Self::Model(message) => write!(f, "invalid B-rep entity: {message}"),
            Self::Internal(message) => write!(f, "internal mesh B-rep error: {message}"),
        }
    }
}

impl std::error::Error for MeshBrepError {}

impl MeshBrepError {
    /// Whether the source or the conversion is the cause.
    pub const fn cause(&self) -> Cause {
        match self {
            Self::AllDegenerate
            | Self::IndexOutOfRange { .. }
            | Self::NonFinitePosition { .. }
            | Self::NonFinitePlacement => Cause::Unreadable,
            Self::Empty
            | Self::Collapsed
            | Self::TooLarge
            | Self::CoordinateTooLarge
            | Self::InvalidTolerance
            | Self::Model(_)
            | Self::Internal(_) => Cause::Undecoded,
        }
    }
}

impl From<MeshBrepError> for CodecError {
    fn from(error: MeshBrepError) -> Self {
        Self::malformed(error)
    }
}

/// One mesh and the names of the entities that state it.
#[derive(Debug, Clone, Copy)]
pub struct MeshInput<'a> {
    /// Format and scope of the identity namespaces of the entities.
    pub namespace: [&'static str; 2],
    /// Scope of the entity keys, unique in the document.
    pub scope: &'a str,
    /// Name of the bodies.
    pub name: Option<&'a str>,
    /// Color of the bodies and faces.
    pub color: Option<Color>,
    /// Points in millimetres.
    pub positions: &'a [[f64; 3]],
    /// Triangles, counter-clockwise seen from outside.
    /// Triangles that the faces cover.
    pub triangles: &'a [[u32; 3]],
    /// A group for each triangle. A face does not cross groups.
    pub groups: Option<&'a [u32]>,
}

/// How a mesh becomes faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshBrepOptions {
    /// Points nearer than this distance are one vertex.
    pub weld_tolerance_mm: f64,
    /// Whether each solid and each open component is a body of its own.
    pub separate_bodies: bool,
    /// Whether triangles on a cylinder, cone, sphere or torus become one face
    /// on that surface. Triangles with groups stay planes.
    pub recognize_curved: bool,
}

impl Default for MeshBrepOptions {
    fn default() -> Self {
        Self {
            weld_tolerance_mm: WELD_TOLERANCE_MM,
            separate_bodies: false,
            recognize_curved: false,
        }
    }
}

/// What the conversion of one mesh did.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshBrepSummary {
    /// The first body.
    pub body: BodyId,
    /// The other bodies, where [`MeshBrepOptions::separate_bodies`] is set.
    pub further_bodies: Vec<BodyId>,
    /// Faces added.
    pub faces: usize,
    /// Faces that are not planes.
    pub curved_faces: usize,
    /// Edges added.
    pub edges: usize,
    /// Vertices added.
    pub vertices: usize,
    /// Shells added.
    pub shells: usize,
    /// Edges with one face.
    pub open_edges: usize,
    /// Edges whose faces do not pair.
    pub non_manifold_edges: usize,
    /// Triangles without an area.
    pub dropped_degenerate_triangles: usize,
    /// Back sides removed from double-sided surfaces.
    pub deduped_double_sided_triangles: usize,
    /// Faces without an area that were removed.
    pub collapsed_faces: usize,
    /// Edges split at a vertex of a neighbour.
    pub t_junction_splits: usize,
    /// Points joined to close a crack.
    pub crack_merged_points: usize,
    /// Whether a component was turned inside out.
    pub reversed: bool,
    /// Components turned inside out.
    pub reversed_components: usize,
    /// Points joined with another one.
    pub welded_points: usize,
    /// Triangles that the faces cover.
    pub triangles: usize,
    /// Whether every body is a solid.
    pub closed: bool,
    /// Volume of the mesh.
    pub signed_volume_mm3: f64,
    /// Whether the second weld distance was used.
    pub fine_weld: bool,
    /// Components whose nesting was not found within the limit of the work.
    pub nesting_budget_exhausted: usize,
    /// The group of each face, in the order of the faces.
    pub face_groups: Vec<u32>,
}

fn check_input(input: &MeshInput<'_>, options: MeshBrepOptions) -> Result<f64, MeshBrepError> {
    if !(options.weld_tolerance_mm.is_finite() && options.weld_tolerance_mm > 0.0) {
        return Err(MeshBrepError::InvalidTolerance);
    }
    if input.triangles.is_empty() {
        return Err(MeshBrepError::Empty);
    }
    if input
        .groups
        .is_some_and(|groups| groups.len() != input.triangles.len())
    {
        return Err(MeshBrepError::Internal(
            "triangle group count does not match triangle count",
        ));
    }
    if input.triangles.len() > MAX_TRIANGLES || input.positions.len() > MAX_POSITIONS {
        return Err(MeshBrepError::TooLarge);
    }
    let mut extent = 0.0_f64;
    for (triangle, corners) in input.triangles.iter().enumerate() {
        for &index in corners {
            let position = usize::try_from(index)
                .ok()
                .and_then(|i| input.positions.get(i).map(|p| (i, p)));
            let Some((i, p)) = position else {
                return Err(MeshBrepError::IndexOutOfRange { triangle, index });
            };
            for &c in p {
                if !c.is_finite() {
                    return Err(MeshBrepError::NonFinitePosition { index: i });
                }
                let abs = c.abs();
                if abs > MAX_COORDINATE_MM {
                    return Err(MeshBrepError::CoordinateTooLarge);
                }
                extent = extent.max(abs);
            }
        }
    }
    Ok(extent)
}

fn effective_weld_tolerance(requested: f64, extent: f64) -> f64 {
    requested.max(WELD_ULP_FACTOR * f64::from(f32::EPSILON) * extent)
}

fn degenerate_as_stored(positions: &[[f64; 3]], [a, b, c]: [u32; 3]) -> bool {
    let corner = |i: u32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| positions.get(i))
            .copied()
    };
    match (corner(a), corner(b), corner(c)) {
        (Some(pa), Some(pb), Some(pc)) if a != b && b != c && a != c => {
            cross(sub(pb, pa), sub(pc, pa))
                .iter()
                .all(|component| *component == 0.0)
        }
        _ => true,
    }
}

/// Adds the bodies of one mesh to `ir`.
///
/// # Errors
///
/// Returns why the mesh gives no body. `ir` is then unchanged.
pub fn add_mesh_body(
    ir: &mut CadIr,
    input: &MeshInput<'_>,
    options: MeshBrepOptions,
) -> Result<MeshBrepSummary, MeshBrepError> {
    let extent = check_input(input, options)?;
    let coarse_tol = effective_weld_tolerance(options.weld_tolerance_mm, extent);
    let coarse = prepare_mesh(input, coarse_tol)?;
    if !coarse.closed
        && coarse.welded_points > 0
        && FINE_WELD_TOLERANCE_MM < options.weld_tolerance_mm
    {
        let fine_tol = effective_weld_tolerance(FINE_WELD_TOLERANCE_MM, extent);
        if fine_tol < coarse_tol {
            if let Ok(prepared_fine) = prepare_mesh(input, fine_tol) {
                if prepared_fine.closed {
                    drop(coarse);
                    let mut summary = finish_mesh(ir, prepared_fine, input, options)?;
                    summary.fine_weld = true;
                    return Ok(summary);
                }
            }
        }
    }
    finish_mesh(ir, coarse, input, options)
}

struct PreparedMesh {
    mesh: mesh::Mesh,
    adjacency: adjacency::Adjacency,
    welded_points: usize,
    t_junction_splits: usize,
    crack_merged_points: usize,
    closed: bool,
}

fn prepare_mesh(input: &MeshInput<'_>, tolerance: f64) -> Result<PreparedMesh, MeshBrepError> {
    let welded = weld::weld(input.positions, input.triangles, tolerance)?;
    let welded_points = {
        let referenced = welded.map.iter().filter(|&&m| m != geom::NONE).count();
        referenced
            .checked_sub(welded.positions.len())
            .ok_or(MeshBrepError::Internal("welded point count underflow"))?
    };
    let mut mesh = mesh::Mesh::build(welded, input.triangles, input.groups, tolerance)?;
    if mesh.tris.is_empty() {
        return Err(
            if input
                .triangles
                .iter()
                .all(|t| degenerate_as_stored(input.positions, *t))
            {
                MeshBrepError::AllDegenerate
            } else {
                MeshBrepError::Collapsed
            },
        );
    }
    let mut adjacency = adjacency::build(&mesh.tris)?;
    let mut t_junction_splits = 0_usize;
    let mut crack_merged_points = 0_usize;
    if adjacency.open_edges > 0 {
        let t_tolerance = T_JUNCTION_TOLERANCE_MM.max(tolerance);
        let mut tris = std::mem::take(&mut mesh.tris);
        let mut groups = std::mem::take(&mut mesh.groups);
        let first_splits = repair::split_with_adjacency(
            &mesh.pos,
            &mut tris,
            &mut groups,
            t_tolerance,
            &mut adjacency,
        )?;
        t_junction_splits = t_junction_splits
            .checked_add(first_splits)
            .ok_or(MeshBrepError::Internal("t-junction split count overflow"))?;
        let mut changed = first_splits > 0;
        if adjacency.open_edges > 0 {
            let crack_tolerance = CRACK_TOLERANCE_MM.max(tolerance);
            if let Some(merged) = repair::close_cracks(
                &mesh.pos,
                &tris,
                &groups,
                crack_tolerance,
                &adjacency.open_he,
            )? {
                let dropped = tris
                    .len()
                    .checked_sub(merged.tris.len())
                    .ok_or(MeshBrepError::Internal("crack merge grew triangle count"))?;
                mesh.dropped = mesh
                    .dropped
                    .checked_add(dropped)
                    .ok_or(MeshBrepError::Internal("dropped triangle count overflow"))?;
                tris = merged.tris;
                groups = merged.groups;
                adjacency = adjacency::build(&tris)?;
                let second_splits = repair::split_with_adjacency(
                    &mesh.pos,
                    &mut tris,
                    &mut groups,
                    t_tolerance,
                    &mut adjacency,
                )?;
                t_junction_splits = t_junction_splits
                    .checked_add(second_splits)
                    .ok_or(MeshBrepError::Internal("t-junction split count overflow"))?;
                crack_merged_points = merged.splits;
                changed = true;
            }
        }
        if changed {
            let group_slice = (!groups.is_empty()).then_some(groups.as_slice());
            if mesh.replace_triangles(&tris, group_slice)? {
                adjacency = adjacency::build(&mesh.tris)?;
            }
            if mesh.tris.is_empty() {
                return Err(MeshBrepError::Collapsed);
            }
        } else {
            mesh.tris = tris;
            mesh.groups = groups;
        }
    }
    if adjacency.non_manifold_edges > 0 {
        pair_non_manifold(&mesh, &mut adjacency)?;
    }
    let closed = adjacency.open_edges == 0 && adjacency.non_manifold_edges == 0;
    Ok(PreparedMesh {
        mesh,
        adjacency,
        welded_points,
        t_junction_splits,
        crack_merged_points,
        closed,
    })
}

fn pair_non_manifold(
    mesh: &mesh::Mesh,
    adjacency: &mut adjacency::Adjacency,
) -> Result<(), MeshBrepError> {
    adjacency::pair_around_edges(
        mesh,
        &mut adjacency.twin,
        &mut adjacency.non_manifold_edges,
        false,
    )?;
    if adjacency.non_manifold_edges == 0 {
        return Ok(());
    }
    let mut trial_twin = adjacency.twin.clone();
    let mut trial_nm = adjacency.non_manifold_edges;
    adjacency::pair_around_edges(mesh, &mut trial_twin, &mut trial_nm, true)?;
    if trial_nm >= adjacency.non_manifold_edges {
        return Ok(());
    }
    let before_zero = nesting::components(mesh, &adjacency.twin)?
        .components
        .iter()
        .filter(|c| c.zero_volume())
        .count();
    let after_zero = nesting::components(mesh, &trial_twin)?
        .components
        .iter()
        .filter(|c| c.zero_volume())
        .count();
    if after_zero <= before_zero {
        adjacency.twin = trial_twin;
        adjacency.non_manifold_edges = trial_nm;
    }
    Ok(())
}

fn finish_mesh(
    ir: &mut CadIr,
    prepared: PreparedMesh,
    input: &MeshInput<'_>,
    options: MeshBrepOptions,
) -> Result<MeshBrepSummary, MeshBrepError> {
    use geom::{to_usize, Slot};

    let PreparedMesh {
        mut mesh,
        mut adjacency,
        welded_points,
        t_junction_splits,
        crack_merged_points,
        closed: _,
    } = prepared;
    let mut before = nesting::components(&mesh, &adjacency.twin)?;
    before.nest(&mesh)?;
    let nesting_budget_exhausted = before.budget_exhausted;
    let mut reversed_components = 0;
    let mut deduped_double_sided = 0;
    let mut old_of_new = None;
    if let Some(rewrite) = before.rewrite(&mesh)? {
        let remapped_groups: Option<Vec<u32>> = if mesh.groups.is_empty() {
            None
        } else {
            let mut groups = Vec::with_capacity(rewrite.old_of_new.len());
            for &old in &rewrite.old_of_new {
                groups.push(*mesh.groups.slot(to_usize(old)?)?);
            }
            Some(groups)
        };
        if mesh.replace_triangles(&rewrite.tris, remapped_groups.as_deref())? {
            return Err(MeshBrepError::Internal("component rewrite lost triangles"));
        }
        if mesh.tris.is_empty() {
            return Err(MeshBrepError::Collapsed);
        }
        adjacency = adjacency::build(&mesh.tris)?;
        if adjacency.non_manifold_edges > 0 {
            pair_non_manifold(&mesh, &mut adjacency)?;
        }
        reversed_components = rewrite.reversed_components;
        deduped_double_sided = rewrite.deduped_double_sided;
        old_of_new = Some(rewrite.old_of_new);
    }
    let (current, void_parent) = if old_of_new.is_some() {
        let current = nesting::components(&mesh, &adjacency.twin)?;
        let void_parent = nesting::void_parents(&before, &current, old_of_new.as_deref())?;
        drop(before);
        (current, void_parent)
    } else {
        let void_parent = nesting::void_parents(&before, &before, None)?;
        (before, void_parent)
    };
    let has_zero_volume = current.has_zero_volume();
    let reversed = reversed_components > 0;
    let mut regions = regions::build(&mesh, &adjacency.twin)?;
    let mut loops = loops::trace(&mesh, &adjacency.twin, &regions)?;
    let ambiguous = loops.ambiguous_regions();
    if !ambiguous.is_empty() {
        regions.split_into_triangles(&mesh, &ambiguous)?;
        loops = loops::trace(&mesh, &adjacency.twin, &regions)?;
    }
    let mut merged = None;
    let mut pinned = Vec::new();
    if options.recognize_curved
        && mesh.groups.is_empty()
        && mesh.tris.len() <= MAX_RECOGNIZED_TRIANGLES
    {
        let mut curved = curved::Curved::new(&mesh, &adjacency.twin, &regions)?;
        pinned = curved.apply(&mut regions)?;
        merged = Some(curved);
    }
    let mut run_set = loop {
        if merged.is_some() {
            regions.separate(&adjacency.twin)?;
            loops = loops::trace(&mesh, &adjacency.twin, &regions)?;
            loops.split_at_touches(&mesh, &regions)?;
        }
        let on_boundary = simplify::boundary_vertices(&mesh, &loops)?;
        let kept = simplify::select_kept(
            &mesh,
            &adjacency.twin,
            &loops,
            &on_boundary,
            &regions,
            &pinned,
        )?;
        let mut run_set = match runs::build(&mesh, &adjacency.twin, &loops, &kept, &regions)? {
            Some(run_set) => run_set,
            None => runs::build(&mesh, &adjacency.twin, &loops, &on_boundary, &regions)?
                .ok_or(MeshBrepError::Internal("inconsistent boundary pairing"))?,
        };
        let mut refused = run_set.fit_curves(&mesh, &adjacency.twin, &regions)?;
        if refused.is_empty() && merged.is_some() {
            refused = clash::clashing(&run_set, &mesh, &regions, &adjacency.twin)?;
        }
        let Some(curved) = merged.as_ref().filter(|_| !refused.is_empty()) else {
            break run_set;
        };
        curved.undo(&mut regions, &refused);
    };
    let collapsed_faces = run_set.collapse_digons()?;
    let mut component_of_region = vec![geom::NONE; regions.list.len()];
    for (t, &region) in regions.region_of.iter().enumerate() {
        *component_of_region.slot_mut(to_usize(region)?)? = *current.component_of.slot(t)?;
    }
    let mut flat = run_set.flat_closed_shells(&component_of_region, current.components.len())?;
    let mut curved_faces = 0_usize;
    for ((region, rings), &component) in regions
        .list
        .iter()
        .zip(&run_set.rings)
        .zip(&component_of_region)
    {
        if region.shape.is_some() && !rings.is_empty() {
            curved_faces = curved_faces
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("curved face count overflow"))?;
            *flat.slot_mut(to_usize(component)?)? = false;
        }
    }
    let bounds_solid: Vec<bool> = current
        .components
        .iter()
        .zip(&flat)
        .map(|(component, &flat)| component.closed && !component.zero_volume() && !flat)
        .collect();
    drop(component_of_region);
    if collapsed_faces > 0 && run_set.rings.iter().all(Vec::is_empty) {
        return Err(MeshBrepError::Collapsed);
    }
    let closed = adjacency.open_edges == 0
        && adjacency.non_manifold_edges == 0
        && !has_zero_volume
        && !flat.contains(&true);
    let scope = IdentityKey::encode_segment(input.scope);
    let naming = emit::Naming {
        namespace: input.namespace,
        scope: &scope,
        name: input.name,
        color: input.color,
        closed,
        separate_bodies: options.separate_bodies,
    };
    let shells = emit::Shells {
        bounds_solid: &bounds_solid,
        component_of: &current.component_of,
        void_parent: &void_parent,
    };
    let emitted = emit::emit_into(
        &mut ir.geometry,
        &mesh,
        &regions,
        &loops,
        &run_set,
        &shells,
        &naming,
    )?;
    Ok(MeshBrepSummary {
        body: emitted.body,
        further_bodies: emitted.further_bodies,
        faces: emitted.faces,
        curved_faces,
        edges: emitted.edges,
        vertices: emitted.vertices,
        shells: emitted.shells,
        open_edges: adjacency.open_edges,
        non_manifold_edges: adjacency.non_manifold_edges,
        dropped_degenerate_triangles: mesh.dropped,
        deduped_double_sided_triangles: deduped_double_sided,
        collapsed_faces,
        t_junction_splits,
        crack_merged_points,
        reversed,
        reversed_components,
        welded_points,
        triangles: mesh.tris.len(),
        closed,
        signed_volume_mm3: mesh.signed_volume,
        fine_weld: false,
        nesting_budget_exhausted,
        face_groups: emitted.face_groups,
    })
}
