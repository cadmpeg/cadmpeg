// SPDX-License-Identifier: Apache-2.0
//! The STEP writer with the measured roles of the shells of solid regions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_codec_step::{RegionShells, ShellRoles, StepCodec, StepWriteOptions};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
use cadmpeg_ir::topology::shell_volume::{
    bbox_encloses, largest_triangle_center, point_containment, ShellContainment,
};
use cadmpeg_ir::topology::{Body, BodyKind, LoopBoundary, Region};
use cadmpeg_ir::CadIr;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;
use cadmpeg_measure::reason::UnavailableReason;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{
    open_shells, state_document, MeasureError, MeasureInput, MeasureOptions, Measurer, Selection,
    WorkProfile,
};
use cadmpeg_tessellate::{Options as TessellateOptions, Tessellator};

pub(crate) struct StepWriter;

impl EncoderBackend for StepWriter {
    const FORMAT: FormatId = <StepCodec as EncoderBackend>::FORMAT;
    const NAME: &'static str = StepCodec::NAME;
    const DEMAND: DecodeDemand = StepCodec::DEMAND;
    const REUSES_SOURCE: bool = StepCodec::REUSES_SOURCE;
    const EDIT_SUPPORT: EditSupport = StepCodec::EDIT_SUPPORT;
    const USES_SPOOL: bool = StepCodec::USES_SPOOL;
    const COMPARES_UNEDITED: bool = StepCodec::COMPARES_UNEDITED;
    const APPLIES_DEACTIVATION: bool = StepCodec::APPLIES_DEACTIVATION;
    const DEFINITION_PER_FILE: bool = StepCodec::DEFINITION_PER_FILE;
    type Target = <StepCodec as EncoderBackend>::Target;
    const TARGET: Self::Target = StepCodec::TARGET;

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        StepCodec {
            options: StepWriteOptions {
                region_shells: region_shells(input.ir()),
                ..StepWriteOptions::default()
            },
        }
        .plan_resolved(ctx, token, input, target)
    }
}

fn region_shells(ir: &CadIr) -> Vec<RegionShells> {
    let several: Vec<&Region> = ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.stated_shells().nth(1).is_some())
        .collect();
    if several.is_empty() {
        return Vec::new();
    }
    let solid_bodies: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    let children = ir.geometry.child_lists();
    let regions: Vec<(&Region, &[ShellId])> = several
        .into_iter()
        .filter(|region| solid_bodies.contains(&region.body))
        .filter_map(|region| Some((region, children.complete_shells(region)?)))
        .collect();
    if regions.is_empty() {
        return Vec::new();
    }
    let undecided = |error: &dyn std::fmt::Display| {
        regions
            .iter()
            .map(|(region, _)| RegionShells {
                region: region.id.clone(),
                roles: ShellRoles::Undecided(format!("the shells were not measured: {error}")),
            })
            .collect()
    };
    let arena = DecodeArena::new();
    let ctx = match DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0) {
        Ok(ctx) => ctx,
        Err(error) => return undecided(&error),
    };
    let shells = || regions.iter().map(|(_, shells)| *shells);
    let open: BTreeSet<&ShellId> = open_shells(ir, shells().flatten()).into_iter().collect();
    let mut meshes = ShellMeshes::new(ir, &ctx);
    let measure = |shells| measure_shells(ir, &ctx, shells);
    let roles = match region_roles(&mut meshes, &open, shells(), measure) {
        Ok(roles) => roles,
        Err(error) => return undecided(&error),
    };
    let results: Vec<_> = regions
        .iter()
        .zip(roles)
        .map(|((region, _), roles)| RegionShells {
            region: region.id.clone(),
            roles: roles.unwrap_or_else(ShellRoles::Undecided),
        })
        .collect();
    drop(meshes);
    match ctx.finish_session() {
        Ok(()) => results,
        Err(error) => undecided(&error),
    }
}

type Measured<'ir> = BTreeMap<&'ir ShellId, Result<MeasuredShell, UncertainShell>>;

const OPEN_SHELL: &str = "a shell of the body is open";

/// The roles of the shells of each of `regions`, in order.
///
/// A region with an open shell has no roles, and its reason names the first
/// shell in stated order without a certain sign, so no shell after its first
/// open one is measured. Each shell before the first open one takes its sign
/// and box from its coarse mesh where the mesh is closed and clears its slack,
/// and falls back to [`Measurer::measure_shell_roles`] otherwise or where
/// coarse box slack leaves a containment or volume comparison open.
fn region_roles<'ir>(
    meshes: &mut ShellMeshes<'_, '_>,
    open: &BTreeSet<&ShellId>,
    regions: impl Iterator<Item = &'ir [ShellId]> + Clone,
    mut measure: impl FnMut(Vec<&'ir ShellId>) -> Result<Measured<'ir>, MeasureError>,
) -> Result<Vec<Result<ShellRoles, String>>, MeasureError> {
    let read = |shells: &'ir [ShellId]| shells.iter().take_while(|id| !open.contains(id));
    let mut measured = Measured::new();
    let mut seen = BTreeSet::new();
    let mut exact = BTreeSet::new();
    for id in regions.clone().flat_map(read) {
        if !seen.insert(id) {
            continue;
        }
        match meshes.coarse(id) {
            Ok(Some(shell)) => {
                measured.insert(id, Ok(shell));
            }
            Ok(None) => {
                exact.insert(id);
            }
            Err(error) => {
                measured.insert(id, Err(error.into()));
            }
        }
    }
    while !exact.is_empty() {
        measured.extend(measure(exact.into_iter().collect())?);
        exact = regions
            .clone()
            .flat_map(|shells| unsettled(read(shells), &measured))
            .collect();
    }
    for id in regions.clone().flatten().filter(|id| open.contains(id)) {
        measured.insert(id, Err(OPEN_SHELL.to_owned().into()));
    }
    Ok(regions
        .map(|shells| roles(shells, &measured, meshes))
        .collect())
}

/// Coarse shells whose box slack leaves a containment or box-volume comparison
/// in `shells` open.
fn unsettled<'ir>(
    shells: impl Iterator<Item = &'ir ShellId>,
    measured: &Measured<'_>,
) -> BTreeSet<&'ir ShellId> {
    let rows: Vec<(&'ir ShellId, MeasuredShell)> = shells
        .filter_map(|id| match measured.get(id)? {
            Ok(shell) => Some((id, *shell)),
            Err(uncertain) => {
                let [min, max] = uncertain.bounds?;
                Some((
                    id,
                    MeasuredShell {
                        positive: true,
                        min,
                        max,
                        slack: 0.0,
                    },
                ))
            }
        })
        .collect();
    let mut open = BTreeSet::new();
    let mut settle = |pair: [(&'ir ShellId, MeasuredShell); 2]| {
        open.extend(
            pair.into_iter()
                .filter(|(_, shell)| shell.slack > 0.0)
                .map(|(id, _)| id),
        );
    };
    for &(outer_id, outer) in &rows {
        for &(inner_id, inner) in &rows {
            if outer_id != inner_id
                && (outer.positive || inner.positive)
                && outer.encloses_box(&inner).is_none()
            {
                settle([(outer_id, outer), (inner_id, inner)]);
            }
        }
    }
    for &(_, void) in rows.iter().filter(|(_, shell)| !shell.positive) {
        let mut containers: Vec<_> = rows
            .iter()
            .copied()
            .filter(|(_, shell)| shell.positive && shell.encloses_box(&void) == Some(true))
            .collect();
        containers.sort_by(|(_, a), (_, b)| a.box_volume().total_cmp(&b.box_volume()));
        for pair in containers.windows(2) {
            if pair[0].1.box_volume_range().1 >= pair[1].1.box_volume_range().0 {
                settle([pair[0], pair[1]]);
            }
        }
    }
    open
}

const CHORD_RATIO: f64 = 1e-2;
const FINE_CHORD_RATIO: f64 = 1e-3;
const SIGN_MARGIN: f64 = 2.0;

struct ShellMesh {
    triangles: Vec<[Point3; 3]>,
    center: Point3,
    /// Signed volume and error bounds when every mesh edge is strictly manifold
    /// and no face reversed its sense or exhausted refinement.
    signed: Option<SignedVolume>,
}

#[derive(Debug, Clone, Copy)]
struct SignedVolume {
    volume: f64,
    fixed_slack: f64,
    chord_slack: f64,
    max_slack: f64,
}

impl SignedVolume {
    fn total_slack(self) -> f64 {
        self.fixed_slack + self.chord_slack
    }

    fn clears_sign(self) -> bool {
        self.volume.is_finite()
            && self.max_slack.is_finite()
            && self.total_slack().is_finite()
            && self.volume.abs() > SIGN_MARGIN * self.total_slack()
    }

    fn could_clear_finer(self) -> bool {
        self.volume.is_finite()
            && self.fixed_slack.is_finite()
            && self.chord_slack > 0.0
            && self.volume.abs() > SIGN_MARGIN * self.fixed_slack
    }
}

struct ShellMeshes<'a, 'ir> {
    ir: &'ir CadIr,
    index: ModelIndex<'ir>,
    admission: EvaluationAdmission<'a, 'a>,
    cache: BTreeMap<ShellId, Option<ShellMesh>>,
}

impl<'a, 'ir> ShellMeshes<'a, 'ir> {
    fn new(ir: &'ir CadIr, ctx: &'a DecodeContext<'a>) -> Self {
        Self {
            ir,
            index: ModelIndex::new_model_only(ir),
            admission: EvaluationAdmission::Write(ctx),
            cache: BTreeMap::new(),
        }
    }

    fn get(
        &mut self,
        id: &ShellId,
        bounds: Option<(Point3, Point3)>,
    ) -> Result<Option<&ShellMesh>, String> {
        if !self.cache.contains_key(id) {
            let built = self.build(id, bounds, CHORD_RATIO)?;
            self.cache.insert(id.clone(), built);
        }
        Ok(self.cache.get(id).and_then(Option::as_ref))
    }

    fn coarse(&mut self, id: &ShellId) -> Result<Option<MeasuredShell>, String> {
        let Some(bounds) = self.vertex_extent(id) else {
            return Ok(None);
        };
        let built = self.build(id, Some(bounds), CHORD_RATIO)?;
        let mut retry_finer = false;
        let mut result = None;
        if let Some(mesh) = &built {
            if let Some(signed) = mesh.signed {
                if signed.clears_sign() {
                    result = measured_from_mesh(mesh, signed);
                } else {
                    retry_finer = signed.could_clear_finer();
                }
            }
        }
        self.cache.insert(id.clone(), built);
        if retry_finer {
            let finer = self.build(id, Some(bounds), FINE_CHORD_RATIO)?;
            if let Some(mesh) = &finer {
                if let Some(signed) = mesh.signed {
                    if signed.clears_sign() {
                        result = measured_from_mesh(mesh, signed);
                    }
                }
            }
            if finer.is_some() {
                self.cache.insert(id.clone(), finer);
            }
        }
        Ok(result)
    }

    fn vertex_extent(&self, id: &ShellId) -> Option<(Point3, Point3)> {
        let mut bounds = None;
        for face_id in self.faces(id) {
            let face = self.index.faces(face_id.as_str(), StandardIndex)?;
            for loop_id in face.loops.stated() {
                let lp = self.index.loops(loop_id.as_str(), StandardIndex)?;
                for coedge in lp.coedges() {
                    let coedge = self.index.coedges(coedge.as_str(), StandardIndex)?;
                    let edge = self.index.edges(coedge.edge.as_str(), StandardIndex)?;
                    let Some(ends) = &edge.ends else {
                        continue;
                    };
                    for vertex in [&ends.start, &ends.end] {
                        let vertex = self.index.vertices(vertex.as_str(), StandardIndex)?;
                        let point = self
                            .index
                            .points(vertex.point.as_str(), StandardIndex)?
                            .position()
                            .get();
                        bounds = Some(widened(bounds.unwrap_or((point, point)), &point));
                    }
                }
            }
        }
        bounds
    }

    fn face_tolerance(&self, face_id: &FaceId) -> f64 {
        let mut tolerance = self.ir.tolerances.linear.get();
        let Some(face) = self.index.faces(face_id.as_str(), StandardIndex) else {
            return tolerance;
        };
        tolerance = tolerance.max(face.tolerance.map_or(0.0, PositiveLength::get));
        for loop_id in face.loops.stated() {
            let Some(lp) = self.index.loops(loop_id.as_str(), StandardIndex) else {
                continue;
            };
            for coedge in lp.coedges() {
                let Some(coedge) = self.index.coedges(coedge.as_str(), StandardIndex) else {
                    continue;
                };
                let Some(edge) = self.index.edges(coedge.edge.as_str(), StandardIndex) else {
                    continue;
                };
                tolerance = tolerance.max(edge.tolerance.map_or(0.0, PositiveLength::get));
                if let Some(ends) = &edge.ends {
                    for vertex in [&ends.start, &ends.end] {
                        if let Some(vertex) = self.index.vertices(vertex.as_str(), StandardIndex) {
                            tolerance =
                                tolerance.max(vertex.tolerance.map_or(0.0, PositiveLength::get));
                        }
                    }
                }
            }
        }
        tolerance
    }

    fn face_is_plane(&self, face_id: &FaceId) -> bool {
        let Some(face) = self.index.faces(face_id.as_str(), StandardIndex) else {
            return false;
        };
        let Some(surface) = self.index.surfaces(face.surface.as_str(), StandardIndex) else {
            return false;
        };
        matches!(
            &surface.geometry,
            SurfaceGeometry::Solved(geometry)
                if matches!(geometry.unplaced(), SolvedSurfaceGeometry::Plane(_))
        )
    }

    fn faces(&self, id: &ShellId) -> Vec<&'ir FaceId> {
        self.ir
            .geometry
            .faces
            .iter()
            .filter(|face| &face.shell == id)
            .map(|face| &face.id)
            .collect()
    }

    fn build(
        &mut self,
        id: &ShellId,
        bounds: Option<(Point3, Point3)>,
        chord_ratio: f64,
    ) -> Result<Option<ShellMesh>, String> {
        let Some(bounds) = bounds else {
            return Ok(None);
        };
        let diag = diagonal(bounds);
        if !diag.is_finite() || diag <= 0.0 {
            return Ok(None);
        }
        let faces = self.faces(id);
        if faces.is_empty() {
            return Ok(None);
        }
        let chord = diag * chord_ratio;
        let mut tessellator = Tessellator::new(
            self.ir,
            TessellateOptions {
                chord,
                ..TessellateOptions::default()
            },
        )
        .within(self.admission);
        let mut triangles = Vec::new();
        let mut face_ranges = Vec::with_capacity(faces.len());
        let mut agrees = true;
        for (face_id, meshed) in faces.iter().zip(tessellator.faces(&faces)) {
            let mesh = match meshed {
                Ok(mesh) => mesh,
                Err(refusal) if refusal.is_resource_limit() => {
                    return Err(refusal.reason().to_owned());
                }
                Err(_) => return Ok(None),
            };
            agrees &= !mesh.sense_reversed && !mesh.refinement_exhausted;
            let start = triangles.len();
            for [a, b, c] in mesh.triangles {
                let (pa, pb, pc) = (mesh.positions[a], mesh.positions[b], mesh.positions[c]);
                let tri = if mesh.sense_reversed {
                    [pa, pc, pb]
                } else {
                    [pa, pb, pc]
                };
                triangles.push(tri);
            }
            let face_chord = if self.face_is_plane(face_id) {
                0.0
            } else {
                chord
            };
            let face_tol = self.face_tolerance(face_id);
            face_ranges.push((
                start..triangles.len(),
                face_chord,
                mesh.deviation + face_tol,
            ));
        }
        let Some(center) = largest_triangle_center(triangles.iter().copied()) else {
            return Ok(None);
        };
        let signed = agrees
            .then(|| closed_volume(&triangles, &face_ranges, center))
            .flatten();
        Ok(Some(ShellMesh {
            triangles,
            center,
            signed,
        }))
    }

    fn encloses(
        &mut self,
        outer_id: &ShellId,
        outer: &MeasuredShell,
        inner_id: &ShellId,
        inner: &MeasuredShell,
    ) -> Result<ShellContainment, String> {
        let Some(point) = self
            .get(inner_id, Some((inner.min, inner.max)))?
            .map(|mesh| mesh.center)
        else {
            return Ok(ShellContainment::Undetermined);
        };
        let Some(triangles) = self
            .get(outer_id, Some((outer.min, outer.max)))?
            .map(|mesh| &mesh.triangles)
        else {
            return Ok(ShellContainment::Undetermined);
        };
        Ok(point_containment(triangles.iter().copied(), point))
    }
}

fn measured_from_mesh(mesh: &ShellMesh, signed: SignedVolume) -> Option<MeasuredShell> {
    let mut corners = mesh.triangles.iter().flatten();
    let &first = corners.next()?;
    let (min, max) = corners.fold((first, first), widened);
    Some(MeasuredShell {
        positive: signed.volume > 0.0,
        min,
        max,
        slack: signed.max_slack,
    })
}

fn diagonal((min, max): (Point3, Point3)) -> f64 {
    let (dx, dy, dz) = (max.x - min.x, max.y - min.y, max.z - min.z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn widened((min, max): (Point3, Point3), point: &Point3) -> (Point3, Point3) {
    (
        Point3::new(min.x.min(point.x), min.y.min(point.y), min.z.min(point.z)),
        Point3::new(max.x.max(point.x), max.y.max(point.y), max.z.max(point.z)),
    )
}

/// Signed volume and per-face slack bounds when every non-degenerate mesh edge
/// appears exactly once in each direction.
fn closed_volume(
    triangles: &[[Point3; 3]],
    face_ranges: &[(std::ops::Range<usize>, f64, f64)],
    origin: Point3,
) -> Option<SignedVolume> {
    let key = |point: Point3| [point.x, point.y, point.z].map(|axis| (axis + 0.0).to_bits());
    let mut sides: FastMap<([u64; 3], [u64; 3]), (u32, u32)> = FastMap::default();
    let mut six_volume = 0.0;
    let mut fixed_slack = 0.0;
    let mut chord_slack = 0.0;
    let mut max_slack = 0.0_f64;
    for (range, face_chord, face_fixed) in face_ranges {
        let face_total = face_chord + face_fixed;
        if !face_total.is_finite() {
            return None;
        }
        max_slack = max_slack.max(face_total);
        let mut twice_area = 0.0;
        for &triangle in triangles.get(range.clone())? {
            let keys = triangle.map(key);
            for (from, to) in [(0, 1), (1, 2), (2, 0)] {
                let (a, b) = (keys[from], keys[to]);
                if a != b {
                    let counts = sides.entry((a.min(b), a.max(b))).or_default();
                    if a < b {
                        counts.0 = counts.0.checked_add(1)?;
                    } else {
                        counts.1 = counts.1.checked_add(1)?;
                    }
                }
            }
            let [a, b, c] = triangle.map(|corner| corner.vector_from(origin));
            six_volume += a.dot(b.cross(c));
            twice_area += (b - a).cross(c - a).norm();
        }
        let area = twice_area / 2.0;
        fixed_slack += area * face_fixed;
        chord_slack += area * face_chord;
    }
    sides
        .values()
        .all(|&(fwd, rev)| fwd == 1 && rev == 1)
        .then_some(SignedVolume {
            volume: six_volume / 6.0,
            fixed_slack,
            chord_slack,
            max_slack,
        })
}

#[derive(Debug, Clone)]
struct UncertainShell {
    reason: String,
    bounds: Option<[Point3; 2]>,
}

impl From<String> for UncertainShell {
    fn from(reason: String) -> Self {
        Self {
            reason,
            bounds: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MeasuredShell {
    positive: bool,
    min: Point3,
    max: Point3,
    /// Outward bound on how far each face of the shell can lie from its box.
    slack: f64,
}

impl MeasuredShell {
    fn of(row: &BodyMeasures) -> Result<Self, UncertainShell> {
        let (volume, error) = match row.volume() {
            Some(Quantity::Measured(volume)) => (
                volume.value().value.get(),
                volume.numeric_error().get() + volume.model_uncertainty().get(),
            ),
            Some(Quantity::Unavailable(volume))
                if volume.reason() == UnavailableReason::VolumeOrientationConflict
                    && *row.orientation().consistent() == Some(true) =>
            {
                volume
                    .candidates()
                    .iter()
                    .find(|candidate| candidate.reading() == Reading::FaceSense)
                    .map(|candidate| {
                        (
                            candidate.value().value.get(),
                            candidate.numeric_error().get() + candidate.model_uncertainty().get(),
                        )
                    })
                    .ok_or_else(|| volume.message().to_owned())?
            }
            Some(Quantity::Unavailable(volume)) => {
                let bounds = match row.bbox() {
                    Quantity::Measured(bbox)
                        if volume.reason() == UnavailableReason::AggregateMemberUnavailable =>
                    {
                        Some([bbox.value().min.get(), bbox.value().max.get()])
                    }
                    _ => None,
                };
                return Err(UncertainShell {
                    reason: volume.message().to_owned(),
                    bounds,
                });
            }
            None => return Err("it has no face".to_owned().into()),
        };
        if volume.abs() <= error {
            return Err(format!("its volume {volume} mm³ is within its error {error} mm³").into());
        }
        let bbox = match row.bbox() {
            Quantity::Measured(bbox) => bbox.value(),
            Quantity::Unavailable(bbox) => return Err(bbox.message().to_owned().into()),
        };
        Ok(Self {
            positive: volume > 0.0,
            min: bbox.min.get(),
            max: bbox.max.get(),
            slack: 0.0,
        })
    }

    fn contains(&self, other: &Self) -> bool {
        bbox_encloses(
            [other.min.into(), other.max.into()],
            [self.min.into(), self.max.into()],
            0.0,
        )
    }

    fn encloses_box(&self, other: &Self) -> Option<bool> {
        let slack = self.slack + other.slack;
        let [min, max] = [self.min, self.max].map(<[f64; 3]>::from);
        let [low, high] = [other.min, other.max].map(<[f64; 3]>::from);
        if (0..3).all(|axis| low[axis] - slack >= min[axis] && high[axis] + slack <= max[axis]) {
            Some(true)
        } else if (0..3).any(|axis| low[axis] + slack < min[axis] || high[axis] - slack > max[axis])
        {
            Some(false)
        } else {
            None
        }
    }

    fn box_volume_range(&self) -> (f64, f64) {
        let sides = [
            self.max.x - self.min.x,
            self.max.y - self.min.y,
            self.max.z - self.min.z,
        ];
        let grown = 2.0 * self.slack;
        (
            sides.map(|side| (side - grown).max(0.0)).iter().product(),
            sides.map(|side| side + grown).iter().product(),
        )
    }

    fn box_volume(&self) -> f64 {
        (self.max.x - self.min.x) * (self.max.y - self.min.y) * (self.max.z - self.min.z)
    }
}

fn extract_shell_subset<'ir>(
    ctx: &DecodeContext<'_>,
    geom: &'ir Topology,
    target_shells: &FastSet<&'ir str>,
) -> Result<Topology, CodecError> {
    if target_shells.len() == geom.shells.len() {
        let mut records = geom.clone();
        records.bodies.clear();
        records.regions.clear();
        return Ok(records);
    }
    // `coedge.radial_next` is not traversed because `cadmpeg-measure` does not read it.
    let mut keep_shells: FastSet<&'ir str> = FastSet::default();
    let mut keep_faces: FastSet<&'ir str> = FastSet::default();
    let mut keep_loops: FastSet<&'ir str> = FastSet::default();
    let mut keep_coedges: FastSet<&'ir str> = FastSet::default();
    let mut keep_edges: FastSet<&'ir str> = FastSet::default();
    let mut keep_vertices: FastSet<&'ir str> = FastSet::default();
    let mut keep_points: FastSet<&'ir str> = FastSet::default();
    let mut keep_surfaces: FastSet<&'ir str> = FastSet::default();
    let mut keep_curves: FastSet<&'ir str> = FastSet::default();
    let mut keep_pcurves: FastSet<&'ir str> = FastSet::default();
    let mut keep_subds: FastSet<&'ir str> = FastSet::default();
    let mut keep_proc_surfaces: FastSet<&'ir str> = FastSet::default();
    let mut keep_proc_curves: FastSet<&'ir str> = FastSet::default();

    let records = cadmpeg_ir::index::records::TopologyRecords::new(geom);
    let surface_owners = geom.procedural_surface_owners();
    let mut proc_by_surface: FastMap<&'ir str, Vec<&'ir str>> = FastMap::default();
    for ps in &geom.procedural_surfaces {
        if let Some(owner) = surface_owners.get(ps.id.as_str()) {
            proc_by_surface
                .entry(owner.as_str())
                .or_default()
                .push(ps.id.as_str());
        }
    }
    let curve_owners = geom.procedural_curve_owners();
    let mut proc_by_curve: FastMap<&'ir str, Vec<&'ir str>> = FastMap::default();
    for pc in &geom.procedural_curves {
        if let Some(owner) = curve_owners.get(pc.id.as_str()) {
            proc_by_curve
                .entry(owner.as_str())
                .or_default()
                .push(pc.id.as_str());
        }
    }

    let mut pending_surfaces: Vec<&'ir str> = Vec::new();
    let mut pending_curves: Vec<&'ir str> = Vec::new();
    let mut pending_pcurves: Vec<&'ir str> = Vec::new();
    let mut pending_proc_surfaces: Vec<&'ir str> = Vec::new();
    let mut pending_proc_curves: Vec<&'ir str> = Vec::new();

    for shell in &geom.shells {
        if !target_shells.contains(shell.id.as_str()) {
            continue;
        }
        keep_shells.insert(shell.id.as_str());
        for vid in shell.free_vertices() {
            if let Some(v) = records.vertices(vid.as_str()) {
                if keep_vertices.insert(v.id.as_str()) {
                    if let Some(point) = records.points(v.point.as_str()) {
                        keep_points.insert(point.id.as_str());
                    }
                }
            }
        }
        for eid in shell.wire_edges() {
            if let Some(edge) = records.edges(eid.as_str()) {
                if keep_edges.insert(edge.id.as_str()) {
                    if let Some(ends) = &edge.ends {
                        for vid in [ends.start.as_str(), ends.end.as_str()] {
                            if let Some(v) = records.vertices(vid) {
                                if keep_vertices.insert(v.id.as_str()) {
                                    if let Some(point) = records.points(v.point.as_str()) {
                                        keep_points.insert(point.id.as_str());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(cid) = edge.curve() {
                        if let Some(curve) = records.curves(cid.as_str()) {
                            pending_curves.push(curve.id.as_str());
                        }
                    }
                }
            }
        }
        for subd in shell.subds() {
            keep_subds.insert(subd.as_str());
        }
    }

    for face in &geom.faces {
        if !keep_shells.contains(face.shell.as_str()) {
            continue;
        }
        keep_faces.insert(face.id.as_str());
        if let Some(surface) = records.surfaces(face.surface.as_str()) {
            pending_surfaces.push(surface.id.as_str());
        }
        for loop_id in face.loops.stated() {
            if let Some(lp) = records.loops(loop_id.as_str()) {
                if !keep_loops.insert(lp.id.as_str()) {
                    continue;
                }
                match &lp.boundary {
                    LoopBoundary::Vertex { vertex, pcurves } => {
                        if let Some(v) = records.vertices(vertex.as_str()) {
                            if keep_vertices.insert(v.id.as_str()) {
                                if let Some(point) = records.points(v.point.as_str()) {
                                    keep_points.insert(point.id.as_str());
                                }
                            }
                        }
                        for p in pcurves {
                            if let Some(pcurve) = records.pcurves(p.pcurve.as_str()) {
                                pending_pcurves.push(pcurve.id.as_str());
                            }
                        }
                    }
                    LoopBoundary::Ring(_) => {
                        for coedge_id in lp.coedges() {
                            if let Some(coedge) = records.coedges(coedge_id.as_str()) {
                                if !keep_coedges.insert(coedge.id.as_str()) {
                                    continue;
                                }
                                for p in &coedge.pcurves {
                                    if let Some(pcurve) = records.pcurves(p.pcurve.as_str()) {
                                        pending_pcurves.push(pcurve.id.as_str());
                                    }
                                }
                                if let Some(use_curve) = &coedge.use_curve {
                                    if let Some(curve) = records.curves(use_curve.curve.as_str()) {
                                        pending_curves.push(curve.id.as_str());
                                    }
                                }
                                if let Some(edge) = records.edges(coedge.edge.as_str()) {
                                    if keep_edges.insert(edge.id.as_str()) {
                                        if let Some(ends) = &edge.ends {
                                            for vid in [ends.start.as_str(), ends.end.as_str()] {
                                                if let Some(v) = records.vertices(vid) {
                                                    if keep_vertices.insert(v.id.as_str()) {
                                                        if let Some(point) =
                                                            records.points(v.point.as_str())
                                                        {
                                                            keep_points.insert(point.id.as_str());
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if let Some(cid) = edge.curve() {
                                            if let Some(curve) = records.curves(cid.as_str()) {
                                                pending_curves.push(curve.id.as_str());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut discovered: Vec<&'ir str> = Vec::new();
    while !pending_surfaces.is_empty()
        || !pending_curves.is_empty()
        || !pending_pcurves.is_empty()
        || !pending_proc_surfaces.is_empty()
        || !pending_proc_curves.is_empty()
    {
        let mut queue_ref = |target: &str| {
            if let Some(s) = records.surfaces(target) {
                discovered.push(s.id.as_str());
            } else if let Some(c) = records.curves(target) {
                discovered.push(c.id.as_str());
            } else if let Some(p) = records.pcurves(target) {
                discovered.push(p.id.as_str());
            } else if let Some(ps) = records.procedural_surfaces(target) {
                discovered.push(ps.id.as_str());
            } else if let Some(pc) = records.procedural_curves(target) {
                discovered.push(pc.id.as_str());
            } else if let Some(pt) = records.points(target) {
                keep_points.insert(pt.id.as_str());
            } else if let Some(v) = records.vertices(target) {
                if keep_vertices.insert(v.id.as_str()) {
                    if let Some(pt) = records.points(v.point.as_str()) {
                        keep_points.insert(pt.id.as_str());
                    }
                }
            } else if let Some(e) = records.edges(target) {
                if keep_edges.insert(e.id.as_str()) {
                    if let Some(ends) = &e.ends {
                        for vid in [ends.start.as_str(), ends.end.as_str()] {
                            if let Some(v) = records.vertices(vid) {
                                if keep_vertices.insert(v.id.as_str()) {
                                    if let Some(pt) = records.points(v.point.as_str()) {
                                        keep_points.insert(pt.id.as_str());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(cid) = e.curve() {
                        if let Some(c) = records.curves(cid.as_str()) {
                            discovered.push(c.id.as_str());
                        }
                    }
                }
            }
        };
        while let Some(sid) = pending_surfaces.pop() {
            if !keep_surfaces.insert(sid) {
                continue;
            }
            if let Some(procs) = proc_by_surface.get(sid) {
                pending_proc_surfaces.extend(procs.iter().copied());
            }
            if let Some(surface) = records.surfaces(sid) {
                surface.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(cid) = pending_curves.pop() {
            if !keep_curves.insert(cid) {
                continue;
            }
            if let Some(procs) = proc_by_curve.get(cid) {
                pending_proc_curves.extend(procs.iter().copied());
            }
            if let Some(curve) = records.curves(cid) {
                curve.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(pid) = pending_pcurves.pop() {
            if !keep_pcurves.insert(pid) {
                continue;
            }
            if let Some(pcurve) = records.pcurves(pid) {
                pcurve.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(psid) = pending_proc_surfaces.pop() {
            if !keep_proc_surfaces.insert(psid) {
                continue;
            }
            if let Some(ps) = records.procedural_surfaces(psid) {
                ps.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(pcid) = pending_proc_curves.pop() {
            if !keep_proc_curves.insert(pcid) {
                continue;
            }
            if let Some(pc) = records.procedural_curves(pcid) {
                pc.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        for key in discovered.drain(..) {
            if records.surfaces(key).is_some() {
                pending_surfaces.push(key);
            } else if records.curves(key).is_some() {
                pending_curves.push(key);
            } else if records.pcurves(key).is_some() {
                pending_pcurves.push(key);
            } else if records.procedural_surfaces(key).is_some() {
                pending_proc_surfaces.push(key);
            } else if records.procedural_curves(key).is_some() {
                pending_proc_curves.push(key);
            }
        }
    }

    Ok(Topology {
        bodies: Vec::new(),
        regions: Vec::new(),
        shells: geom
            .shells
            .iter()
            .filter(|s| keep_shells.contains(s.id.as_str()))
            .cloned()
            .collect(),
        faces: geom
            .faces
            .iter()
            .filter(|f| keep_faces.contains(f.id.as_str()))
            .cloned()
            .collect(),
        loops: geom
            .loops
            .iter()
            .filter(|l| keep_loops.contains(l.id.as_str()))
            .cloned()
            .collect(),
        coedges: geom
            .coedges
            .iter()
            .filter(|c| keep_coedges.contains(c.id.as_str()))
            .cloned()
            .collect(),
        edges: geom
            .edges
            .iter()
            .filter(|e| keep_edges.contains(e.id.as_str()))
            .cloned()
            .collect(),
        vertices: geom
            .vertices
            .iter()
            .filter(|v| keep_vertices.contains(v.id.as_str()))
            .cloned()
            .collect(),
        points: geom
            .points
            .iter()
            .filter(|p| keep_points.contains(p.id.as_str()))
            .cloned()
            .collect(),
        surfaces: geom
            .surfaces
            .iter()
            .filter(|s| keep_surfaces.contains(s.id.as_str()))
            .cloned()
            .collect(),
        curves: geom
            .curves
            .iter()
            .filter(|c| keep_curves.contains(c.id.as_str()))
            .cloned()
            .collect(),
        subds: geom
            .subds
            .iter()
            .filter(|s| keep_subds.contains(s.id.as_str()))
            .cloned()
            .collect(),
        pcurves: geom
            .pcurves
            .iter()
            .filter(|p| keep_pcurves.contains(p.id.as_str()))
            .cloned()
            .collect(),
        procedural_surfaces: geom
            .procedural_surfaces
            .iter()
            .filter(|s| keep_proc_surfaces.contains(s.id.as_str()))
            .cloned()
            .collect(),
        procedural_curves: geom
            .procedural_curves
            .iter()
            .filter(|c| keep_proc_curves.contains(c.id.as_str()))
            .cloned()
            .collect(),
    })
}

/// The measurement document of `shells`, each as a solid body of its own,
/// and the body of each shell.
fn shell_bodies<'ir>(
    ir: &CadIr,
    ctx: &DecodeContext<'_>,
    shells: impl Iterator<Item = &'ir ShellId>,
) -> Result<(CadIr, BTreeMap<&'ir ShellId, BodyId>), MeasureError> {
    let shell_list: Vec<&'ir ShellId> = shells.collect();
    let target_shells: FastSet<&'ir str> = shell_list.iter().map(|s| s.as_str()).collect();
    let mut records = extract_shell_subset(ctx, &ir.geometry, &target_shells)?;
    let mut bodies = BTreeMap::new();
    for (index, shell) in shell_list.into_iter().enumerate() {
        let body = BodyId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "body"),
            index,
        );
        let region = RegionId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "region"),
            index,
        );
        records.regions.push(Region::new(
            region.clone(),
            body.clone(),
            vec![shell.clone()],
        ));
        records
            .bodies
            .push(Body::new(body.clone(), BodyKind::Solid));
        bodies.insert(shell, (body, region));
    }
    for shell in &mut records.shells {
        if let Some((_, region)) = bodies.get(&shell.id) {
            shell.region = region.clone();
        }
    }
    let bodies = bodies
        .into_iter()
        .map(|(shell, (body, _))| (shell, body))
        .collect();
    Ok((state_document(ir, records), bodies))
}

fn measure_shells<'ir>(
    ir: &CadIr,
    ctx: &DecodeContext<'_>,
    shells: Vec<&'ir ShellId>,
) -> Result<Measured<'ir>, MeasureError> {
    if shells.is_empty() {
        return Ok(BTreeMap::new());
    }
    let (document, bodies) = shell_bodies(ir, ctx, shells.into_iter())?;
    let input = MeasureInput {
        ir: &document,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let measurer = Measurer::new(input, options);
    let selection = Selection::default();
    let report = measurer.measure_shell_roles(ctx, &selection)?;
    let rows: BTreeMap<&str, &BodyMeasures> = report
        .bodies()
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    Ok(bodies
        .iter()
        .filter_map(|(&shell, body)| Some((shell, MeasuredShell::of(rows.get(body.as_str())?))))
        .collect())
}

fn roles(
    shells: &[ShellId],
    measured: &Measured<'_>,
    meshes: &mut ShellMeshes<'_, '_>,
) -> Result<ShellRoles, String> {
    if let Some(solid) = around_every_void(shells, measured) {
        return Ok(ShellRoles::Solids(vec![solid]));
    }
    let mut outer = Vec::new();
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id) {
            Some(Ok(shell)) if shell.positive => outer.push((shell, vec![id.clone()])),
            Some(Ok(shell)) => voids.push((id, shell)),
            Some(Err(uncertain)) => {
                return Err(format!(
                    "shell {id} has no certain sign: {}",
                    uncertain.reason
                ))
            }
            None => return Err(format!("shell {id} was not measured")),
        }
    }
    if outer.is_empty() {
        return Err("no shell has a positive volume".to_owned());
    }
    if let Some((inner, around)) = unseparated(&outer, &voids, meshes)? {
        return Err(format!(
            "shell {inner} of positive volume lies in the box of shell {around} of positive volume, and no cavity shell separates them"
        ));
    }
    let mut assumed = Vec::new();
    for (id, void) in voids {
        let mut containers = Vec::new();
        for (shell, solid) in &mut outer {
            if shell.contains(void)
                && meshes.encloses(&solid[0], shell, id, void)? != ShellContainment::Outside
            {
                containers.push((*shell, solid));
            }
        }
        containers.sort_by(|(a, _), (b, _)| a.box_volume().total_cmp(&b.box_volume()));
        let container_count = containers.len();
        match containers.as_mut_slice() {
            [] => {
                return Err(format!(
                    "no shell of positive volume contains the cavity shell {id}"
                ))
            }
            [(first, _), (second, _), ..] if first.box_volume() >= second.box_volume() => {
                return Err(format!(
                    "two shells of positive volume with equal boxes contain the cavity shell {id}"
                ))
            }
            [(_, solid), others @ ..] => {
                if !others.is_empty() {
                    assumed.push(format!(
                        "cavity shell {id} is enclosed by {container_count} shells of positive volume (or containment could not exclude them) and was given to the smallest",
                    ));
                }
                solid.push(id.clone());
            }
        }
    }
    let solids = outer.into_iter().map(|(_, solid)| solid).collect();
    Ok(if assumed.is_empty() {
        ShellRoles::Solids(solids)
    } else {
        ShellRoles::AssumedVoids {
            solids,
            reason: assumed.join("; "),
        }
    })
}

fn around_every_void(shells: &[ShellId], measured: &Measured<'_>) -> Option<Vec<ShellId>> {
    let mut around = None;
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id)? {
            Ok(shell) if shell.positive => return None,
            Ok(shell) => voids.push((id, shell)),
            Err(uncertain) => {
                let [min, max] = uncertain.bounds?;
                let shell = MeasuredShell {
                    positive: true,
                    min,
                    max,
                    slack: 0.0,
                };
                if around.replace((id, shell)).is_some() {
                    return None;
                }
            }
        }
    }
    let (id, shell) = around?;
    (!voids.is_empty() && voids.iter().all(|(_, void)| shell.contains(void))).then(|| {
        std::iter::once(id)
            .chain(voids.into_iter().map(|(void, _)| void))
            .cloned()
            .collect()
    })
}

fn unseparated<'a>(
    outer: &'a [(&MeasuredShell, Vec<ShellId>)],
    voids: &[(&ShellId, &MeasuredShell)],
    meshes: &mut ShellMeshes<'_, '_>,
) -> Result<Option<(&'a ShellId, &'a ShellId)>, String> {
    for (index, (inner, inner_ids)) in outer.iter().enumerate() {
        let Some(inner_id) = inner_ids.first() else {
            return Ok(None);
        };
        for (other, (shell, around_ids)) in outer.iter().enumerate() {
            if other == index || !shell.contains(inner) {
                continue;
            }
            let Some(around_id) = around_ids.first() else {
                return Ok(None);
            };
            if meshes.encloses(around_id, shell, inner_id, inner)? == ShellContainment::Outside {
                continue;
            }
            let mut separated = false;
            for (void_id, void) in voids {
                if shell.contains(void)
                    && void.contains(inner)
                    && meshes.encloses(around_id, shell, void_id, void)?
                        != ShellContainment::Outside
                    && meshes.encloses(void_id, void, inner_id, inner)? != ShellContainment::Outside
                {
                    separated = true;
                    break;
                }
            }
            if !separated {
                return Ok(Some((inner_id, around_id)));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
