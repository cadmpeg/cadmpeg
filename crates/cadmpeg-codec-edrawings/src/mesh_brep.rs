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
//!     several regions of a body.
//! 11. A face whose only loop shrank to two coedges has no area and is
//!     removed, its two neighbours sharing the edge instead. Importers that
//!     triangulate a face from its loop mis-measure a two-coedge face, so none
//!     is emitted. A closed shell of fewer than four faces is kept and marks
//!     the body a sheet.
//!
//! Faces whose triangles are not planar (curved surfaces) come out as many
//! small planar faces; no attempt is made to recover analytic surfaces.
//!
//! Ids are `edrawings:model:<kind>#<scope>:<n>`, with `scope` the encoded
//! [`MeshInput::scope`] and `<n>` a deterministic counter. Distinct bodies of
//! one model need distinct scopes. Entities are appended to the arenas in
//! creation order; the caller runs [`CadIr::finalize`] afterwards.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey};
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::unknown::part::Cause;

mod adjacency;
mod emit;
mod geom;
mod loops;
mod mesh;
mod nesting;
mod regions;
mod repair;
mod runs;
mod simplify;
#[cfg(test)]
mod tests;
mod weld;

/// Default vertex weld distance in millimetres.
pub(crate) const WELD_TOLERANCE_MM: f64 = 0.001;

/// Weld distance of the second build of a body that is not watertight, in
/// millimetres. The weld raises it to a few single-precision steps of the
/// largest coordinate.
pub(crate) const FINE_WELD_TOLERANCE_MM: f64 = 1.0e-6;

/// Largest accepted triangle count.
// resource-cap: MAX_TRIANGLES = 2
pub(crate) const MAX_TRIANGLES: usize = 5_000_000;

/// Largest accepted absolute coordinate in millimetres.
// resource-cap: MAX_COORDINATE_MM = 2
const MAX_COORDINATE_MM: f64 = 1.0e9;

/// Largest accepted point count.
// resource-cap: MAX_POSITIONS = 2
pub(crate) const MAX_POSITIONS: usize = 15_000_000;

/// A vertex may lie this far from its region plane.
const PLANE_DISTANCE_TOLERANCE_MM: f64 = 0.001;

/// A triangle normal may deviate this far from its region normal.
const PLANE_ANGLE_TOLERANCE_RAD: f64 = 2.0e-3;

/// Upper bound of the loosened angular tolerance granted to thin triangles.
const SLIVER_ANGLE_LIMIT_RAD: f64 = 0.35;

/// Triangles smaller than this area are degenerate.
const MIN_TRIANGLE_AREA_MM2: f64 = 1.0e-10;

/// A dropped boundary vertex may lie this far from the merged edge.
const COLLINEAR_TOLERANCE_MM: f64 = 0.001;

/// An unpaired-edge vertex splits another unpaired edge when it lies this far
/// from it.
const T_JUNCTION_TOLERANCE_MM: f64 = 0.01;

/// The weld tolerance is at least this many single-precision steps of the
/// largest coordinate.
const WELD_ULP_FACTOR: f64 = 8.0;

/// Repair rounds per body; a round splits one edge of each triangle.
// resource-cap: MAX_REPAIR_ROUNDS = 4
const MAX_REPAIR_ROUNDS: usize = 8;

/// Grid cells one repair round may probe per triangle.
const REPAIR_PROBES_PER_TRIANGLE: usize = 64;

/// Grid cells one repair round may probe at least, whatever the triangle count.
// resource-cap: MAX_REPAIR_PROBES = 4
const MAX_REPAIR_PROBES: usize = 1 << 16;

/// Repair grid cells are at least this many tolerances wide.
const REPAIR_SAMPLE_CELL_FACTOR: f64 = 4.0;

/// A closed component is reversed when its volume has the wrong sign for its
/// nesting depth and exceeds this value in magnitude. A closed component with
/// a smaller volume is not reversed; exact opposite-winding pairs reduce to a
/// single-sided sheet.
const MIN_REVERSAL_VOLUME_MM3: f64 = 1.0e-9;

/// A void is not reversed when its volume is below this many plane tolerances
/// times its area; its geometry is kept.
const THIN_COMPONENT_FACTOR: f64 = 2.0;

/// A component lies within another when its box exceeds the other's box by at
/// most this distance.
const NESTING_BBOX_SLACK_MM: f64 = 0.001;

/// Triangle-ray tests one body may spend on containment. Past the allowance a
/// component lies within another when its box does and its volume is smaller.
// resource-cap: MAX_NESTING_RAY_TESTS = 4
const MAX_NESTING_RAY_TESTS: usize = 1 << 27;

/// Unpaired end points closer than this merge, closing a crack the weld left.
const CRACK_TOLERANCE_MM: f64 = 0.025;

/// Two triangles around a non-manifold edge pair up only when their angles
/// about it differ by more than this.
const MIN_WEDGE_ANGLE_RAD: f64 = 1.0e-6;

/// Failure to build a B-rep from a mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub(crate) enum MeshBrepError {
    /// The mesh has no triangles.
    Empty,
    /// Every triangle is degenerate at its stored positions: it repeats an
    /// index or its corners are collinear.
    AllDegenerate,
    /// The weld and the repairs leave no triangle of a mesh that has a
    /// triangle with three distinct, non-collinear corners.
    Collapsed,
    /// The mesh exceeds [`MAX_TRIANGLES`] or [`MAX_POSITIONS`].
    TooLarge,
    /// The weld tolerance is not a positive finite number.
    InvalidTolerance,
    /// A triangle references a point that does not exist.
    IndexOutOfRange {
        /// Triangle position in the input.
        triangle: usize,
        /// The offending index.
        index: u32,
    },
    /// A referenced point has a NaN or infinite coordinate.
    NonFinitePosition {
        /// Point position in the input.
        index: usize,
    },
    /// A coordinate is too large for the weld grid.
    CoordinateTooLarge,
    /// A CADIR constructor refused an entity.
    Model(String),
    /// An internal invariant failed; the input is not at fault by itself.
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
            Self::CoordinateTooLarge => f.write_str("coordinate too large to weld"),
            Self::Model(message) => write!(f, "invalid B-rep entity: {message}"),
            Self::Internal(message) => write!(f, "internal mesh B-rep error: {message}"),
        }
    }
}

impl std::error::Error for MeshBrepError {}

impl MeshBrepError {
    /// How the body is charged when it cannot be built.
    pub(crate) const fn cause(&self) -> Cause {
        match self {
            Self::AllDegenerate | Self::IndexOutOfRange { .. } | Self::NonFinitePosition { .. } => {
                Cause::Unreadable
            }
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

/// One mesh body to convert.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MeshInput<'a> {
    /// Id scope of the body; encoded into every id. Distinct bodies of one
    /// model need distinct scopes.
    pub(crate) scope: &'a str,
    /// Body name.
    pub(crate) name: Option<&'a str>,
    /// Body and face colour.
    pub(crate) color: Option<Color>,
    /// Point positions in millimetres, already in the final frame.
    pub(crate) positions: &'a [[f64; 3]],
    /// Triangles, counter-clockwise seen from outside.
    pub(crate) triangles: &'a [[u32; 3]],
    /// Optional group number per triangle. When present, planar regions never
    /// grow across a group border, splits and rewrites keep the group, and
    /// [`MeshBrepSummary::face_groups`] returns the group of each emitted face.
    pub(crate) groups: Option<&'a [u32]>,
}

/// Conversion settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeshBrepOptions {
    /// Points closer than this weld into one vertex.
    pub(crate) weld_tolerance_mm: f64,
}

impl Default for MeshBrepOptions {
    fn default() -> Self {
        Self {
            weld_tolerance_mm: WELD_TOLERANCE_MM,
        }
    }
}

/// What the conversion produced, for loss notes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeshBrepSummary {
    /// The new body.
    pub(crate) body: BodyId,
    /// Faces emitted.
    pub(crate) faces: usize,
    /// Edges emitted.
    pub(crate) edges: usize,
    /// Vertices emitted.
    pub(crate) vertices: usize,
    /// Shells (and regions) emitted.
    pub(crate) shells: usize,
    /// Undirected edges used by one triangle only.
    pub(crate) open_edges: usize,
    /// Undirected edges used by more than two triangles or by two triangles of
    /// equal direction.
    pub(crate) non_manifold_edges: usize,
    /// Triangles dropped as degenerate.
    pub(crate) dropped_degenerate_triangles: usize,
    /// Duplicate back-side triangles removed from double-sided zero-volume
    /// closed components so each surface is emitted once as a sheet.
    pub(crate) deduped_double_sided_triangles: usize,
    /// Faces with a two-coedge loop (no area) removed; their neighbours share
    /// the edge instead.
    pub(crate) collapsed_faces: usize,
    /// Edge splits that closed T-junctions.
    pub(crate) t_junction_splits: usize,
    /// Boundary points merged into another one to close a crack.
    pub(crate) crack_merged_points: usize,
    /// Whether any closed component had the wrong orientation and was reversed.
    pub(crate) reversed: bool,
    /// Closed components that were reversed.
    pub(crate) reversed_components: usize,
    /// Input points absorbed into another point by welding.
    pub(crate) welded_points: usize,
    /// Triangles kept.
    pub(crate) triangles: usize,
    /// Whether every edge is shared by exactly two oppositely oriented
    /// triangles with usable volume and at least four faces per closed shell;
    /// the body is then a solid, otherwise a sheet.
    pub(crate) closed: bool,
    /// Signed volume of the kept triangles; negative for an inside-out mesh.
    pub(crate) signed_volume_mm3: f64,
    /// Whether the body was built at the fine weld tolerance because the
    /// requested one left it open.
    pub(crate) fine_weld: bool,
    /// Group number of each emitted face when [`MeshInput::groups`] was set,
    /// in emission order. Empty when no groups were supplied.
    pub(crate) face_groups: Vec<u32>,
}

/// Validates input bounds and returns the largest referenced coordinate
/// magnitude for computing the effective weld tolerance.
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

/// The requested weld tolerance, raised to [`WELD_ULP_FACTOR`] single-precision
/// steps of `extent`: the source stores single-precision coordinates, so copies
/// of one point differ by about that much.
fn effective_weld_tolerance(requested: f64, extent: f64) -> f64 {
    requested.max(WELD_ULP_FACTOR * f64::from(f32::EPSILON) * extent)
}

/// Whether `triangle` repeats an index or has corners whose stored
/// positions are exactly collinear. [`check_input`] has admitted its indices.
fn degenerate_as_stored(positions: &[[f64; 3]], [a, b, c]: [u32; 3]) -> bool {
    let corner = |i: u32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| positions.get(i))
            .copied()
    };
    match (corner(a), corner(b), corner(c)) {
        (Some(pa), Some(pb), Some(pc)) if a != b && b != c && a != c => {
            cross(geom::sub(pb, pa), geom::sub(pc, pa))
                .iter()
                .all(|component| *component == 0.0)
        }
        _ => true,
    }
}

/// Convert `input` into one body and append its entities to `ir.geometry`.
///
/// A body that is not watertight at the requested weld tolerance (and had at
/// least one welded point) is built a second time at
/// [`FINE_WELD_TOLERANCE_MM`]: a feature as thin as the weld tolerance (a plate
/// a micrometre thick) welds flat at the first try. The second build replaces
/// the first only when it is watertight.
///
/// On error nothing is added. The caller should run [`CadIr::finalize`] after
/// the last body.
pub(crate) fn add_mesh_body(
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
                    let mut summary = finish_mesh(ir, prepared_fine, input)?;
                    summary.fine_weld = true;
                    return Ok(summary);
                }
            }
        }
    }
    finish_mesh(ir, coarse, input)
}

/// Result of welding, degeneracy filtering, repair, and non-manifold pairing.
struct PreparedMesh {
    mesh: mesh::Mesh,
    adjacency: adjacency::Adjacency,
    welded_points: usize,
    t_junction_splits: usize,
    crack_merged_points: usize,
    closed: bool,
}

/// Steps 1 to 5 at `tolerance`: weld, drop degenerates, repair T-junctions
/// and cracks, and pair edges shared by more than two triangles.
fn prepare_mesh(input: &MeshInput<'_>, tolerance: f64) -> Result<PreparedMesh, MeshBrepError> {
    let welded = weld::weld(input.positions, input.triangles, tolerance)?;
    let welded_points = {
        let referenced = welded.map.iter().filter(|&&m| m != geom::NONE).count();
        referenced - welded.positions.len()
    };
    let mut mesh = mesh::Mesh::build(welded, input.triangles, input.groups)?;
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
    let mut t_junction_splits = 0;
    let mut crack_merged_points = 0;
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
        t_junction_splits += first_splits;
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
                t_junction_splits += second_splits;
                crack_merged_points = merged.splits;
                changed = true;
            }
        }
        if changed {
            let group_slice = (!groups.is_empty()).then_some(groups.as_slice());
            if mesh.replace_triangles(&tris, group_slice)? {
                adjacency = adjacency::build(&mesh.tris)?;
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

/// Pairs non-manifold edges strictly first; retries allowing coincident
/// opposite-direction pairs only when doing so creates no new zero-volume
/// closed component.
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

/// Steps 6 to 11 on a prepared mesh: component nesting, coplanar region
/// growing, loop tracing, collinear simplification, and direct CADIR emission.
fn finish_mesh(
    ir: &mut CadIr,
    prepared: PreparedMesh,
    input: &MeshInput<'_>,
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
    let on_boundary = simplify::boundary_vertices(&mesh, &loops)?;
    let kept = simplify::select_kept(&mesh, &adjacency.twin, &loops, &on_boundary)?;
    let mut run_set = match runs::build(&mesh, &adjacency.twin, &loops, &kept)? {
        Some(run_set) => run_set,
        None => runs::build(&mesh, &adjacency.twin, &loops, &on_boundary)?
            .ok_or(MeshBrepError::Internal("inconsistent boundary pairing"))?,
    };
    let collapsed_faces = run_set.collapse_digons()?;
    let mut component_of_region = vec![geom::NONE; regions.list.len()];
    for (t, &region) in regions.region_of.iter().enumerate() {
        *component_of_region.slot_mut(to_usize(region)?)? = *current.component_of.slot(t)?;
    }
    let has_flat_closed = run_set.has_flat_closed_shell(&component_of_region)?;
    drop(component_of_region);
    if collapsed_faces > 0 && run_set.rings.iter().all(Vec::is_empty) {
        return Err(MeshBrepError::Collapsed);
    }
    let closed = adjacency.open_edges == 0
        && adjacency.non_manifold_edges == 0
        && !has_zero_volume
        && !has_flat_closed;
    let scope = IdentityKey::encode_segment(input.scope);
    let naming = emit::Naming {
        scope: &scope,
        name: input.name,
        color: input.color,
        closed,
    };
    let shells = emit::Shells {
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
        faces: emitted.faces,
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
        face_groups: emitted.face_groups,
    })
}
