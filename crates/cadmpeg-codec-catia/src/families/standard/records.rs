// SPDX-License-Identifier: Apache-2.0
//! Standard-nested `SurfacicReps` record decoders.
//!
//! Decodes per-face analytic surface records, plane bounds, the `0x60`
//! curve-support/edge-incidence table, standard vertex rosters, and the
//! inline big-endian curved-surface parameter block.

use cadmpeg_core::decode::index_from_u32;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    FiniteReal, NonNegativeLength, NonZeroAngle, NonZeroLength, PositiveAngle, PositiveLength,
    PositiveReal,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FiniteVector, OrthonormalFrame3, UnitVector3};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::families::standard::fbb::FbbPopulationLayout;
use crate::layout::analytic_surface_cone as analytic_cone;
use crate::layout::analytic_surface_cylinder as analytic_cylinder;
use crate::layout::analytic_surface_plane as analytic_plane;
use crate::layout::analytic_surface_sphere as analytic_sphere;
use crate::layout::analytic_surface_torus as analytic_torus;
use crate::layout::freeform_surface_core as freeform_core;
use crate::layout::vertex_roster_row as vertex_roster;
use crate::math::unit_vector;

/// Binary32 multiplication and addition can leave a unit XY direction just
/// below the unit circle.  Treat that deficit as roundoff instead of creating
/// a false binary64 Z component when the carrier stores only the Z sign.
const F32_UNIT_NORM2_ROUNDING_TOLERANCE: f64 = 4.0 * 0.000_000_119_209_289_550_781_25;

/// The standard-nested plane bounds record. Its four-byte tag is the bridge to
/// the matching `SurfacicReps` plane marker.
#[derive(Debug, Clone)]
pub(super) struct PlaneParams {
    /// The little-endian u32 carrier tag.
    pub(super) target: u32,
    /// Bounding-sphere center, which lies on the plane and fixes its origin.
    pub(super) origin: FinitePoint3,
    /// Plane normal from the positionally paired trim packet: finite, with a
    /// squared length within `1e-6` of one.
    pub(super) normal: FiniteVector<3>,
}

/// An analytic surface marker kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) enum AnalyticSurfaceKind {
    /// A plane carrier.
    Plane,
    /// A cylinder carrier.
    Cylinder,
    /// A cone carrier.
    Cone,
    /// A sphere carrier.
    Sphere,
    /// A torus carrier.
    Torus,
}

impl AnalyticSurfaceKind {
    pub(super) fn from_marker(marker: u8) -> Option<Self> {
        match marker {
            0x32 => Some(Self::Plane),
            0x33 => Some(Self::Cylinder),
            0x34 => Some(Self::Cone),
            0x35 => Some(Self::Sphere),
            0x38 => Some(Self::Torus),
            _ => None,
        }
    }
    pub(super) const fn marker(self) -> u8 {
        match self {
            Self::Plane => 0x32,
            Self::Cylinder => 0x33,
            Self::Cone => 0x34,
            Self::Sphere => 0x35,
            Self::Torus => 0x38,
        }
    }
    const fn prebyte(self) -> u8 {
        match self {
            Self::Plane => 0x02,
            Self::Cylinder => 0x1a,
            Self::Cone => 0x1a,
            Self::Sphere => 0x12,
            Self::Torus => 0x1e,
        }
    }
    const fn record_len(self) -> usize {
        match self {
            Self::Plane => analytic_plane::LEN,
            Self::Cylinder => analytic_cylinder::LEN,
            Self::Cone => analytic_cone::LEN,
            Self::Sphere => analytic_sphere::LEN,
            Self::Torus => analytic_torus::LEN,
        }
    }
    const fn sign_offset(self) -> usize {
        match self {
            Self::Plane => analytic_plane::SIGN,
            Self::Cylinder => analytic_cylinder::SIGN,
            Self::Cone => analytic_cone::SIGN,
            Self::Sphere => analytic_sphere::SIGN,
            Self::Torus => analytic_torus::SIGN,
        }
    }
    const fn bounds_offset(self) -> usize {
        match self {
            Self::Plane => analytic_plane::BOUNDS - analytic_plane::MARKER,
            Self::Cylinder => analytic_cylinder::BOUNDS - analytic_cylinder::MARKER,
            Self::Cone => analytic_cone::BOUNDS - analytic_cone::MARKER,
            Self::Sphere => analytic_sphere::BOUNDS - analytic_sphere::MARKER,
            Self::Torus => analytic_torus::BOUNDS - analytic_torus::MARKER,
        }
    }
}

/// A located per-face analytic surface record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SurfacePrefix {
    /// Offset of the `00 33 <kind>` signature within the BREP stream.
    pub(in crate::families) pos: usize,
    /// The little-endian u32 tag that identifies this carrier.
    pub(in crate::families) target: u32,
    /// The kind byte (`0x32`..=`0x38`).
    pub(in crate::families) kind: AnalyticSurfaceKind,
}

/// One face-local record in the standard `SurfacicReps` surface roster.
#[derive(Debug, Clone, Copy)]
pub(in crate::families) enum StandardSurfaceRecord {
    /// Fixed-length analytic carrier record.
    Analytic(SurfacePrefix),
    /// Face bounds and orientation for a carrier linked through an outer alias.
    Freeform {
        /// Record byte offset.
        pos: usize,
        /// Little-endian u32 carrier tag.
        tag: u32,
        /// Trimmed-face spatial bounds stored in the roster core.
        bounds: StandardFaceBounds,
        /// Face orientation relative to the linked carrier.
        forward: bool,
    },
}

/// Spatial bounds stored by one standard face roster core.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct StandardFaceBounds {
    /// Axis-aligned bounding-box centre.
    pub(in crate::families) aabb_center: [FiniteReal; 3],
    /// Non-negative axis-aligned bounding-box half-extents.
    pub(in crate::families) aabb_half_extents: [NonNegativeLength; 3],
    /// Bounding-sphere centre.
    pub(in crate::families) sphere_center: [FiniteReal; 3],
    /// Non-negative bounding-sphere radius.
    pub(in crate::families) sphere_radius: NonNegativeLength,
}

fn face_bounds_at(brep: &[u8], position: usize) -> Option<StandardFaceBounds> {
    let mut values = [0.0f32; 10];
    let mut finite = [FiniteReal::ZERO; 10];
    for (index, value) in values.iter_mut().enumerate() {
        *value = f32_le(brep, position + 4 * index)?;
        finite[index] = FiniteReal::new(f64::from(*value))?;
    }
    let extent = |index: usize| NonNegativeLength::new(finite[index].get());
    let aabb_half_extents = [extent(3)?, extent(4)?, extent(5)?];
    let sphere_radius = extent(9)?;
    if (0..3).any(|axis| {
        let containment_error = (f64::from(values[axis]) - f64::from(values[6 + axis])).abs()
            + f64::from(values[3 + axis])
            - f64::from(values[9]);
        let rounding_slack = MAX_F32_CONTAINMENT_ULPS
            * [values[axis], values[6 + axis], values[3 + axis], values[9]]
                .into_iter()
                .map(f32_ulp)
                .fold(0.0, f64::max);
        containment_error > rounding_slack
    }) {
        return None;
    }
    Some(StandardFaceBounds {
        aabb_center: [finite[0], finite[1], finite[2]],
        aabb_half_extents,
        sphere_center: [finite[6], finite[7], finite[8]],
        sphere_radius,
    })
}

/// Maximum per-coordinate mismatch admitted for independently computed
/// binary32 bounds before the bounds are considered malformed.
// resource-cap: MAX_F32_CONTAINMENT_ULPS = N
const MAX_F32_CONTAINMENT_ULPS: f64 = 5.0;

/// Return the spacing between adjacent finite binary32 values at `value`.
fn f32_ulp(value: f32) -> f64 {
    let [_, _, low, high] = value.abs().to_bits().to_le_bytes();
    let exponent = i32::from(high & 0x7f) * 2 + i32::from(low >> 7);
    if exponent == 0 {
        f64::from(f32::from_bits(1))
    } else {
        2.0_f64.powi(exponent - 127 - 23)
    }
}

/// Read the spatial bounds of one complete face-local surface record.
#[must_use]
pub(in crate::families) fn standard_face_bounds(
    brep: &[u8],
    record: &StandardSurfaceRecord,
) -> Option<StandardFaceBounds> {
    match record {
        StandardSurfaceRecord::Freeform { bounds, .. } => Some(*bounds),
        StandardSurfaceRecord::Analytic(prefix) => {
            let relative = prefix.kind.bounds_offset();
            face_bounds_at(brep, prefix.pos + relative)
                .filter(|bounds| bounds.sphere_radius.get() > 0.0)
        }
    }
}

impl StandardSurfaceRecord {
    fn pos(&self) -> usize {
        match self {
            Self::Analytic(prefix) => prefix.pos - analytic_plane::MARKER,
            Self::Freeform { pos, .. } => *pos,
        }
    }

    fn end(&self) -> usize {
        match self {
            Self::Analytic(prefix) => self.pos() + prefix.kind.record_len(),
            Self::Freeform { pos, .. } => pos + freeform_core::LEN,
        }
    }
}

struct StandardSurfaceRecordTable {
    records: Vec<StandardSurfaceRecord>,
    successors: Vec<Option<usize>>,
}

fn analytic_record_fields_are_valid(brep: &[u8], prefix: &SurfacePrefix) -> bool {
    (|| -> Option<()> {
        let marker_length = analytic_plane::KIND + 1 - analytic_plane::MARKER;
        let parameter_start = prefix.pos.checked_add(marker_length)?;
        let bounds_start = prefix.pos.checked_add(prefix.kind.bounds_offset())?;
        let parameter_bytes = bounds_start.checked_sub(parameter_start)?;
        let mut view = View::over_retained(brep);
        view.seek(parameter_start)?;
        for _ in 0..parameter_bytes / std::mem::size_of::<f32>() {
            if !view.f32_be()?.is_finite() {
                return None;
            }
        }
        face_bounds_at(brep, bounds_start)?;
        Some(())
    })()
    .is_some()
}

fn standard_surface_record_table(brep: &[u8]) -> StandardSurfaceRecordTable {
    let mut records = BTreeMap::<usize, StandardSurfaceRecord>::new();
    let mut analytic_ranges = Vec::new();
    for prefix in surface_prefixes(brep) {
        let record = StandardSurfaceRecord::Analytic(prefix);
        analytic_ranges.push((record.pos(), record.end()));
        if analytic_record_fields_are_valid(brep, &prefix) {
            records.insert(record.pos(), record);
        }
    }
    let mut next_analytic = analytic_ranges.iter().copied().peekable();
    let candidate_positions = match brep.len().checked_sub(freeform_core::SIGN) {
        Some(last) => 0..last,
        None => 0..0,
    };
    for pos in candidate_positions {
        if !freeform_mid_bytes_admitted(
            brep.get(pos + freeform_core::ZERO_RUN..pos + freeform_core::BOUNDS),
        ) {
            continue;
        }
        while next_analytic
            .peek()
            .is_some_and(|(_, analytic_end)| *analytic_end <= pos)
        {
            next_analytic.next();
        }
        if next_analytic
            .peek()
            .is_some_and(|(analytic_start, _)| *analytic_start < pos + freeform_core::LEN)
        {
            continue;
        }
        let Some(tag) = View::u32_le_at(brep, pos) else {
            continue;
        };
        let forward = match brep[pos + freeform_core::SIGN] {
            0x01 => true,
            0xff => false,
            _ => continue,
        };
        let Some(bounds) = face_bounds_at(brep, pos + freeform_core::BOUNDS) else {
            continue;
        };
        if tag == 0 {
            continue;
        }
        records.insert(
            pos,
            StandardSurfaceRecord::Freeform {
                pos,
                tag,
                bounds,
                forward,
            },
        );
    }

    let mut ordered_records = Vec::new();

    ordered_records.extend(records.into_values());
    let mut record_indices = HashMap::new();
    for (index, record) in ordered_records.iter().enumerate() {
        record_indices.insert(record.pos(), index);
    }
    let mut successors = Vec::new();

    for record in &ordered_records {
        successors.push(record_indices.get(&record.end()).copied());
    }
    StandardSurfaceRecordTable {
        records: ordered_records,
        successors,
    }
}

/// The contiguous surface records from record `first` of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SurfaceChain {
    pub(super) first: usize,
    pub(super) faces: usize,
    /// The first byte after the last record.
    pub(super) end: usize,
}

impl StandardSurfaceRecordTable {
    /// Every longest contiguous chain, in source order. Chains that reach one
    /// record share the records behind it. `continued` has one unset flag for
    /// each record.
    fn chains(&self, mut continued: Vec<bool>) -> Vec<SurfaceChain> {
        let mut tails = BTreeMap::<usize, SurfaceChain>::new();
        for (first, record) in self.records.iter().enumerate().rev() {
            let next = self.successors[first];
            let tail = next.and_then(|next| {
                continued[next] = true;
                tails.get(&next)
            });
            tails.insert(
                first,
                SurfaceChain {
                    first,
                    faces: tail.map_or(0, |tail| tail.faces) + 1,
                    end: tail.map_or(record.end(), |tail| tail.end),
                },
            );
        }
        tails.retain(|first, _| !continued[*first]);
        tails.into_values().collect()
    }

    fn chain_records(&self, chain: SurfaceChain) -> Vec<StandardSurfaceRecord> {
        std::iter::successors(Some(chain.first), |index| self.successors[*index])
            .take(chain.faces)
            .map(|index| self.records[index])
            .collect()
    }
}

/// The rows of a table from one position to the first byte that starts no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowRun {
    rows: usize,
    /// The least face count that holds each face reference of the rows.
    faces: usize,
    end: usize,
}

/// The row runs of one table form. Runs that reach one row share the rows
/// behind it, and each row is read once.
#[derive(Default)]
struct RowRuns {
    known: HashMap<usize, RowRun>,
}

impl RowRuns {
    /// The run at `start`. `row` gives the end of the row at a position and
    /// the least face count that holds its references.
    fn at(&mut self, start: usize, row: impl Fn(usize) -> Option<(usize, usize)>) -> RowRun {
        let mut read = Vec::new();
        let mut position = start;
        let mut run = loop {
            if let Some(run) = self.known.get(&position) {
                break *run;
            }
            let Some((end, faces)) = row(position) else {
                break RowRun {
                    rows: 0,
                    faces: 0,
                    end: position,
                };
            };
            read.push((position, faces));
            position = end;
        };
        for (position, faces) in read.into_iter().rev() {
            run = RowRun {
                rows: run.rows + 1,
                faces: run.faces.max(faces),
                end: run.end,
            };
            self.known.insert(position, run);
        }
        run
    }

    /// The number of rows of the complete `0x60` support table at `position`
    /// whose face references are below `face_count`.
    fn supports(&mut self, brep: &[u8], face_count: usize, position: usize) -> Option<usize> {
        let run = self.at(position, |position| {
            if brep.get(position) != Some(&0x60) {
                return None;
            }
            let (row, end) = standard_curve_support_row_at(brep, usize::MAX, position)?;
            Some((end, row.faces[0].max(row.faces[1]) + 1))
        });
        (run.rows != 0 && run.faces <= face_count && brep.get(run.end) != Some(&0x60))
            .then_some(run.rows)
    }
}

/// Counts source-closed surface rosters and those with valid local supports.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceRosterCensus {
    pub(crate) rosters: usize,
    pub(crate) records: usize,
    pub(crate) supported_rosters: usize,
    pub(crate) supported_records: usize,
}

pub(crate) fn surface_roster_census(
    ctx: &DecodeContext<'_>,
    brep: &[u8],
) -> Result<SurfaceRosterCensus, CodecError> {
    let table = standard_surface_record_table(brep);
    let continued = ctx.alloc_filled(table.records.len(), false, "catia_surface_chains")?;
    let mut supports = RowRuns::default();
    let mut census = SurfaceRosterCensus::default();
    for chain in table.chains(continued) {
        if brep.get(chain.end) != Some(&0x60) {
            continue;
        }
        census.rosters += 1;
        census.records += chain.faces;
        if supports.supports(brep, chain.faces, chain.end).is_some() {
            census.supported_rosters += 1;
            census.supported_records += chain.faces;
        }
    }
    Ok(census)
}

/// One surface roster and its positionally following, face-local support
/// table. Support face references remain local to this population.
#[derive(Debug, Clone, Copy)]
pub(super) struct StandardSurfacePopulation {
    /// The source-closed face-local surface roster.
    pub(super) roster: SurfaceChain,
    /// The row count of the source-closed `0x60` edge-support roster.
    pub(super) edges: usize,
}

/// The surface populations of one stream, in source order.
pub(super) struct StandardSurfacePopulations<'a> {
    brep: &'a [u8],
    table: StandardSurfaceRecordTable,
    pub(super) populations: Vec<StandardSurfacePopulation>,
}

impl StandardSurfacePopulations<'_> {
    pub(super) fn records(
        &self,
        population: &StandardSurfacePopulation,
    ) -> Vec<StandardSurfaceRecord> {
        self.table.chain_records(population.roster)
    }

    pub(super) fn supports(
        &self,
        population: &StandardSurfacePopulation,
    ) -> Vec<StandardCurveSupport> {
        let SurfaceChain { faces, end, .. } = population.roster;
        standard_curve_supports_at(self.brep, faces, end).unwrap_or_default()
    }
}

/// One FBB layout with the surface population it takes.
pub(in crate::families::standard) struct StandardPopulationPair {
    pub(super) layout: FbbPopulationLayout,
    pub(super) population: StandardSurfacePopulation,
    /// Another surface population of the same cardinalities also keeps the
    /// source order.
    pub(super) assumed: bool,
}

/// A nonempty source-ordered population relation.
pub(in crate::families::standard) struct StandardPopulationPairs {
    pub(super) first: StandardPopulationPair,
    pub(super) rest: Vec<StandardPopulationPair>,
}

/// Return every source-closed surface/support population with valid local
/// face references. No population is selected by row count or allocation
/// order.
pub(super) fn standard_surface_populations<'a>(
    ctx: &DecodeContext<'_>,
    brep: &'a [u8],
) -> Result<StandardSurfacePopulations<'a>, CodecError> {
    let table = standard_surface_record_table(brep);
    let continued = ctx.alloc_filled(table.records.len(), false, "catia_surface_chains")?;
    let mut supports = RowRuns::default();
    let mut populations = Vec::new();
    for roster in table.chains(continued) {
        if let Some(edges) = supports.supports(brep, roster.faces, roster.end) {
            populations.push(StandardSurfacePopulation { roster, edges });
        }
    }
    Ok(StandardSurfacePopulations {
        brep,
        table,
        populations,
    })
}

/// Pair source-ordered FBB layouts with source-ordered surface populations.
///
/// Each layout takes the first population after the one before it that has the
/// face and edge counts of the layout. A population that no layout takes has no
/// boundary graph in the spine. Returns `None` when a layout stays without a
/// population, or when a lone layout fits more than one.
pub(super) fn pair_standard_populations(
    layouts: &[FbbPopulationLayout],
    populations: &[StandardSurfacePopulation],
) -> Option<StandardPopulationPairs> {
    let fits = |layout: &FbbPopulationLayout, population: &StandardSurfacePopulation| {
        layout.face_run.face_count() == population.roster.faces
            && layout.edge_count == population.edges
    };
    let mut selected = Vec::with_capacity(layouts.len());
    let mut next = 0;
    for layout in layouts {
        let open = populations.get(next..)?;
        let index = next
            + open
                .iter()
                .position(|population| fits(layout, population))?;
        selected.push((index, index));
        next = index + 1;
    }
    let mut end = populations.len();
    for (layout, (_, last)) in layouts.iter().zip(&mut selected).rev() {
        *last = populations[..end]
            .iter()
            .rposition(|population| fits(layout, population))?;
        end = *last;
    }
    if let [(first, last)] = selected[..] {
        if first != last {
            return None;
        }
    }
    let mut pairs =
        layouts
            .iter()
            .zip(selected)
            .map(|(layout, (first, last))| StandardPopulationPair {
                layout: *layout,
                population: populations[first],
                assumed: first != last,
            });
    Some(StandardPopulationPairs {
        first: pairs.next()?,
        rest: pairs.collect(),
    })
}

fn freeform_mid_bytes_admitted(bytes: Option<&[u8]>) -> bool {
    matches!(bytes, Some([0, 0] | [0xff, 0xff]))
}

fn analytic_record_at(brep: &[u8], rec_start: usize) -> Option<StandardSurfaceRecord> {
    let marker = rec_start.checked_add(analytic_plane::MARKER)?;
    if brep.get(marker..marker + 2) != Some(&[0x00, 0x33]) {
        return None;
    }
    let kind = AnalyticSurfaceKind::from_marker(*brep.get(marker + 2)?)?;
    if brep.get(rec_start + 4) != Some(&kind.prebyte()) {
        return None;
    }
    let target = View::u32_le_at(brep, rec_start)?;
    let prefix = SurfacePrefix {
        pos: marker,
        target,
        kind,
    };
    if !analytic_record_fields_are_valid(brep, &prefix) || face_sense(brep, &prefix).is_none() {
        return None;
    }
    Some(StandardSurfaceRecord::Analytic(prefix))
}

fn freeform_record_at(brep: &[u8], pos: usize) -> Option<StandardSurfaceRecord> {
    if !freeform_mid_bytes_admitted(
        brep.get(pos + freeform_core::ZERO_RUN..pos + freeform_core::BOUNDS),
    ) {
        return None;
    }
    let tag = View::u32_le_at(brep, pos)?;
    if tag == 0 {
        return None;
    }
    let forward = match *brep.get(pos + freeform_core::SIGN)? {
        0x01 => true,
        0xff => false,
        _ => return None,
    };
    let bounds = face_bounds_at(brep, pos + freeform_core::BOUNDS)?;
    Some(StandardSurfaceRecord::Freeform {
        pos,
        tag,
        bounds,
        forward,
    })
}

pub(super) fn standard_roster_records(
    brep: &[u8],
    surfaces: &[u8],
    face_count: usize,
) -> Option<(Vec<StandardSurfaceRecord>, bool)> {
    if let Some(records) = standard_surface_records(brep, face_count) {
        return Some((records, false));
    }
    sequential_surface_records(brep, surfaces, face_count).map(|records| (records, true))
}

/// Roster path after the unique chain and the sequential walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StandardRosterAssumption {
    /// Unique contiguous chain of the face count.
    Unique,
    /// First sequential SURFACE walk.
    Sequential,
    /// Raw `00 33` analytic-prefix signature order.
    Signature,
}

/// Unique chain, then sequential walk, then raw analytic-prefix order.
pub(super) fn standard_roster_with_fallback(
    brep: &[u8],
    surfaces: &[u8],
    face_count: usize,
) -> (Vec<StandardSurfaceRecord>, StandardRosterAssumption) {
    if let Some((records, sequential)) = standard_roster_records(brep, surfaces, face_count) {
        let assumption = if sequential {
            StandardRosterAssumption::Sequential
        } else {
            StandardRosterAssumption::Unique
        };
        return (records, assumption);
    }
    (
        surface_prefixes(brep)
            .into_iter()
            .map(StandardSurfaceRecord::Analytic)
            .collect(),
        StandardRosterAssumption::Signature,
    )
}

/// Sequential SURFACE walk of `face_count` records from the `SurfacicReps`
/// header, or from byte 0 when that header is absent.
///
/// The records end at the first `0x60` support row. Null cores, which name no
/// surface, can precede that row, and in the counted header form another section
/// does.
pub(super) fn sequential_surface_records(
    brep: &[u8],
    surfaces: &[u8],
    face_count: usize,
) -> Option<Vec<StandardSurfaceRecord>> {
    if face_count == 0 || surfaces.len() > brep.len() {
        return None;
    }
    let base = brep.len() - surfaces.len();
    if brep.get(base..) != Some(surfaces) {
        return None;
    }
    let (local, counted) = if surfaces.get(9..13) == Some(&[0xa5, 0xd4, 0x68, 0x53]) {
        match *surfaces.get(13)? {
            0 => (14, false),
            count if usize::from(count) == face_count => (14, true),
            _ => return None,
        }
    } else {
        (0, false)
    };
    let mut pos = base.checked_add(local)?;
    let mut records = Vec::new();
    for _ in 0..face_count {
        let record = analytic_record_at(brep, pos).or_else(|| freeform_record_at(brep, pos))?;
        pos = record.end();
        records.push(record);
    }
    while is_null_surface_core(brep, pos) {
        pos += freeform_core::LEN;
    }
    (counted || brep.get(pos) == Some(&0x60)).then_some(records)
}

/// Whether the freeform core at `pos` has tag 0 and zero bounds.
fn is_null_surface_core(brep: &[u8], pos: usize) -> bool {
    brep.get(pos..pos + freeform_core::LEN)
        .and_then(<[u8]>::split_last)
        .is_some_and(|(sign, core)| {
            matches!(sign, 0x01 | 0xff) && core.iter().all(|byte| *byte == 0)
        })
}

/// True when a selected freeform roster core stores `ff ff` after the tag.
pub(super) fn roster_uses_ffff_freeform(brep: &[u8], records: &[StandardSurfaceRecord]) -> bool {
    records.iter().any(|record| match record {
        StandardSurfaceRecord::Freeform { pos, .. } => {
            brep.get(pos + freeform_core::ZERO_RUN..pos + freeform_core::BOUNDS)
                == Some(&[0xff, 0xff])
        }
        StandardSurfaceRecord::Analytic(_) => false,
    })
}

/// True when a selected support row stores the `ff ff` spline discriminator.
pub(super) fn supports_use_ffff_spline(brep: &[u8], supports: &[StandardCurveSupport]) -> bool {
    supports
        .iter()
        .any(|support| brep.get(support.pos + 5..support.pos + 7) == Some(&[0xff, 0xff]))
}

/// Walk the complete face-local surface roster. Records are accepted only as a
/// unique contiguous chain of `face_count` non-overlapping entries terminated
/// by the first curve-support row. A byte pattern inside an analytic payload
/// cannot create a competing freeform record.
pub(super) fn standard_surface_records(
    brep: &[u8],
    face_count: usize,
) -> Option<Vec<StandardSurfaceRecord>> {
    let table = standard_surface_record_table(brep);
    if face_count == 0 || face_count > table.records.len() {
        return None;
    }
    let ordered_records = &table.records;
    let successors = &table.successors;
    let remaining_steps = face_count - 1;
    let level_count = index_from_u32(usize::BITS) - index_from_u32(remaining_steps.leading_zeros());
    let mut jumps = Vec::new();

    if level_count > 0 {
        let mut previous = successors.clone();
        for _ in 1..level_count {
            let mut next = Vec::new();

            for successor in &previous {
                next.push(successor.and_then(|middle| previous[middle]));
            }
            jumps.push(previous);
            previous = next;
        }
        jumps.push(previous);
    }

    let mut solution_start = None;
    for start in 0..ordered_records.len() {
        let mut current = Some(start);
        let mut steps = remaining_steps;
        let mut level = 0;
        while steps != 0 {
            if steps & 1 != 0 {
                current = current.and_then(|index| jumps[level][index]);
            }
            steps >>= 1;
            level += 1;
        }
        let Some(last) = current else {
            continue;
        };
        if brep.get(ordered_records[last].end()) == Some(&0x60)
            && solution_start.replace(start).is_some()
        {
            return None;
        }
    }

    let mut current = solution_start?;
    let mut chain = Vec::new();

    for ordinal in 0..face_count {
        chain.push(ordered_records[current]);
        if ordinal + 1 < face_count {
            let next = successors[current]?;
            current = next;
        }
    }
    Some(chain)
}

/// Unique contiguous surface chain of `face_count` records. The chain need
/// not end at a `0x60` support row.
pub(super) fn unique_surface_chain(
    brep: &[u8],
    face_count: usize,
) -> Option<Vec<StandardSurfaceRecord>> {
    let table = standard_surface_record_table(brep);
    let mut chains = table
        .chains(vec![false; table.records.len()])
        .into_iter()
        .filter(|chain| chain.faces == face_count);
    let chain = chains.next()?;
    chains.next().is_none().then(|| table.chain_records(chain))
}

/// One surface chain that `0x52` curve rows and `0x54` vertex rows follow.
#[derive(Debug, Clone, Copy)]
pub(super) struct PointRunPopulation {
    pub(super) roster: SurfaceChain,
    pub(super) edges: usize,
    pub(super) vertices: usize,
}

/// The surface populations of a point-run store, in source order.
pub(super) struct PointRunPopulations<'a> {
    brep: &'a [u8],
    table: StandardSurfaceRecordTable,
    pub(super) populations: Vec<PointRunPopulation>,
}

impl<'a> PointRunPopulations<'a> {
    pub(super) fn read(brep: &'a [u8]) -> Self {
        let table = standard_surface_record_table(brep);
        let mut curve_runs = RowRuns::default();
        let mut vertex_runs = RowRuns::default();
        let mut populations = Vec::new();
        for roster in table.chains(vec![false; table.records.len()]) {
            let curves = curve_runs.at(roster.end, |position| {
                point_run_curve_at(brep, position).map(|(_, end)| (end, 0))
            });
            let vertices = vertex_runs.at(curves.end, |position| {
                let end = position.checked_add(vertex_roster::LEN)?;
                let row = brep.get(position..end)?;
                (row[vertex_roster::MARKER] == 0x54 && row[vertex_roster::ZERO_RUN..] == [0, 0])
                    .then_some((end, 0))
            });
            if curves.rows != 0 && vertices.rows != 0 {
                populations.push(PointRunPopulation {
                    roster,
                    edges: curves.rows,
                    vertices: vertices.rows,
                });
            }
        }
        Self {
            brep,
            table,
            populations,
        }
    }

    pub(super) fn records(&self, population: &PointRunPopulation) -> Vec<StandardSurfaceRecord> {
        self.table.chain_records(population.roster)
    }

    /// The curve kind of each edge, in edge-table order.
    pub(super) fn curves(&self, population: &PointRunPopulation) -> Vec<StandardCurveGeometry> {
        let mut position = population.roster.end;
        std::iter::from_fn(|| {
            let (curve, end) = point_run_curve_at(self.brep, position)?;
            position = end;
            Some(curve)
        })
        .take(population.edges)
        .collect()
    }
}

/// The `0x52` curve row at `position`, and the first byte after the row.
fn point_run_curve_at(brep: &[u8], position: usize) -> Option<(StandardCurveGeometry, usize)> {
    (brep.get(position) == Some(&0x52))
        .then(|| curve_body_at(brep, position))
        .flatten()
}

/// Read the trailing per-face orientation byte from a complete analytic
/// `SurfacicReps` record. `true` means the face follows the carrier normal.
pub(super) fn face_sense(brep: &[u8], prefix: &SurfacePrefix) -> Option<bool> {
    let sign = prefix.kind.sign_offset();
    match *brep.get(
        prefix
            .pos
            .checked_sub(analytic_plane::MARKER)?
            .checked_add(sign)?,
    )? {
        0x01 => Some(true),
        0xff => Some(false),
        _ => None,
    }
}

fn all_standard_vertex_rosters(source: &[u8]) -> Vec<Vec<u32>> {
    let mut rosters = Vec::new();
    let mut position = 0usize;
    while position + vertex_roster::LEN <= source.len() {
        if source[position + vertex_roster::MARKER] != 0x54
            || source[position + vertex_roster::ZERO_RUN..position + vertex_roster::LEN] != [0, 0]
        {
            position += 1;
            continue;
        }
        let start = position;
        let mut identities = Vec::new();
        while position + vertex_roster::LEN <= source.len()
            && source[position + vertex_roster::MARKER] == 0x54
            && source[position + vertex_roster::ZERO_RUN..position + vertex_roster::LEN] == [0, 0]
        {
            let Some(identity) = View::u32_le_at(source, position + vertex_roster::TAG) else {
                break;
            };
            if identities
                .last()
                .is_some_and(|previous| *previous >= identity)
            {
                break;
            }
            identities.push(identity);
            position += vertex_roster::LEN;
        }
        if !identities.is_empty() {
            rosters.push(identities);
        }
        if position == start {
            position += 1;
        }
    }
    rosters
}

/// Read the unique contiguous standard vertex roster with the requested
/// cardinality. Each seven-byte row stores `54 <identity:u32le> 00 00`;
/// roster order is coordinate-table order.
pub(super) fn standard_vertex_roster(source: &[u8], vertex_count: usize) -> Option<Vec<u32>> {
    if vertex_count == 0 {
        return None;
    }
    let solutions: Vec<Vec<u32>> = all_standard_vertex_rosters(source)
        .into_iter()
        .filter(|identities| identities.len() == vertex_count)
        .collect();
    <[Vec<u32>; 1]>::try_from(solutions)
        .ok()
        .map(|[identities]| identities)
}

/// Pair source-ordered vertex rosters with source-ordered population vertex
/// counts. When the filtered sequence of candidate rosters matches `counts`
/// positionally 1-to-1, each population receives its positional roster even
/// when multiple populations share a vertex count; otherwise each population
/// falls back to unique-count matching.
pub(super) fn pair_standard_vertex_rosters(
    source: &[u8],
    counts: &[usize],
) -> Vec<Option<Vec<u32>>> {
    if counts.is_empty() {
        return Vec::new();
    }
    let wanted: HashSet<usize> = counts.iter().copied().filter(|&count| count > 0).collect();
    let matched: Vec<Vec<u32>> = all_standard_vertex_rosters(source)
        .into_iter()
        .filter(|roster| wanted.contains(&roster.len()))
        .collect();
    if matched.len() == counts.len()
        && matched
            .iter()
            .zip(counts)
            .all(|(roster, &count)| roster.len() == count)
    {
        return matched.into_iter().map(Some).collect();
    }
    let mut unique_by_len = HashMap::<usize, Option<Vec<u32>>>::new();
    for roster in matched {
        unique_by_len
            .entry(roster.len())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(roster));
    }
    counts
        .iter()
        .map(|&count| {
            if count == 0 {
                None
            } else {
                unique_by_len.get(&count).cloned().flatten()
            }
        })
        .collect()
}

/// Locate complete analytic surface records by the strict 5-byte template
/// `[target_u32 le][prebyte] 00 33 <kind>` ([spec §5.8](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#58-analytic-surface-records-in-surfacicreps)). The strict template
/// rejects collisional `00 33` matches inside other binary data. FV-08 fixes
/// the record length and requires the terminal face-sense byte.
pub(crate) fn surface_prefixes(brep: &[u8]) -> Vec<SurfacePrefix> {
    let mut out = Vec::new();
    if brep.len() < 8 {
        return out;
    }
    for i in analytic_plane::MARKER..brep.len() - 3 {
        if brep[i] != 0x00 || brep[i + 1] != 0x33 {
            continue;
        }
        let kind = brep[i + 2];
        let Some(kind) = AnalyticSurfaceKind::from_marker(kind) else {
            continue;
        };
        if brep[i - 1] != kind.prebyte() {
            continue;
        }
        let Some(target) = View::u32_le_at(brep, i - analytic_plane::MARKER) else {
            continue;
        };
        let prefix = SurfacePrefix {
            pos: i,
            target,
            kind,
        };
        if face_sense(brep, &prefix).is_none() {
            continue;
        }
        out.push(prefix);
    }
    out
}

/// Locate plane bounds records and bind each persistent carrier tag to the
/// frame vector of its face-local trim packet. A tag is emitted only when one
/// valid bounds record carries it.
pub(super) fn plane_params<S: std::hash::BuildHasher>(
    brep: &[u8],
    records: &[StandardSurfaceRecord],
    normals: &HashMap<u32, FiniteVector<3>, S>,
) -> Vec<PlaneParams> {
    let mut out = Vec::new();
    let mut duplicate_targets = HashSet::new();
    let mut seen_targets = HashSet::new();
    for record in records {
        let StandardSurfaceRecord::Analytic(prefix) = record else {
            continue;
        };
        if prefix.kind != AnalyticSurfaceKind::Plane {
            continue;
        }
        let Some(bounds) = standard_face_bounds(brep, record) else {
            continue;
        };
        let target = prefix.target;
        if !seen_targets.insert(target) {
            duplicate_targets.insert(target);
        }
        let Some(normal) = normals.get(&target).copied() else {
            continue;
        };
        let [x, y, z] = bounds.sphere_center;
        out.push(PlaneParams {
            target,
            origin: FinitePoint3::from_coordinates(x, y, z),
            normal,
        });
    }
    out.retain(|plane| !duplicate_targets.contains(&plane.target));
    out
}

/// Decode a plane carrier from its bridged bounds and trim-frame records.
pub(super) fn decode_plane(params: &PlaneParams) -> Option<SurfaceGeometry> {
    let normal = unit_vector(Vector3::from(params.normal.get()))?;
    let ref_direction = UnitVector3::new(cadmpeg_ir::geometry::derive_reference_direction(
        *normal.as_raw(),
    ))?;
    let frame = OrthonormalFrame3::from_units(normal, ref_direction)?;
    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::new(params.origin, frame),
    )))
}

/// Geometry family carried by one positional `0x60` or `0x52` edge row.
#[derive(Debug, Clone, Copy)]
pub(super) enum StandardCurveGeometry {
    /// The line equation is derived from endpoints or adjacent surfaces.
    Line,
    /// Inline circle parameters.
    Circle {
        /// Circle center in millimetres.
        center: FinitePoint3,
        /// Circle radius in millimetres.
        radius: PositiveLength,
    },
    /// A separately allocated spline carrier.
    Bspline,
}

/// One row of the standard positional edge-support/incidence table (spec
/// [§5.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#55-0x60-curve-support-edge-incidence-table)): `60 <tag:u32le> <curve_body> <face_ref> <face_ref>`, one row per
/// spine edge.
#[derive(Debug, Clone, Copy)]
pub(super) struct StandardCurveSupport {
    /// Offset of the `0x60` row marker in the BREP stream.
    pub(super) pos: usize,
    /// Little-endian u32 object id in the file-global allocation journal.
    pub(super) tag: u32,
    /// The two adjacent standard face ordinals forming this edge's
    /// edge-to-face incidence.
    pub(super) faces: [usize; 2],
    /// The row's curve geometry family and, where inline, its parameters.
    pub(super) geometry: StandardCurveGeometry,
}

/// Parse the unique complete standard `0x60` table in physical-edge order.
///
/// The face-local surface roster supplies the primary anchor. If that roster
/// is unavailable, every complete row run is considered. When the fixed
/// physical-edge cardinality is available, it must match; carrier-only
/// decoding without that count still requires exactly one run. A suffix of a
/// longer run is not a table candidate because a valid predecessor row
/// disqualifies it.
///
/// `edge_count` is present for topology transfer only after the fixed standard
/// edge table is complete. A missing count permits carrier-only transfer from
/// one unique complete run but never permits topology attachment.
pub(super) fn standard_curve_supports(
    ctx: &DecodeContext<'_>,
    brep: &[u8],
    surfaces: &[u8],
    face_count: usize,
    edge_count: Option<usize>,
) -> Result<Vec<StandardCurveSupport>, CodecError> {
    let populations = standard_surface_populations(ctx, brep)?;
    let mut matching = populations.populations.iter().filter(|population| {
        population.roster.faces == face_count
            && edge_count.is_none_or(|count| population.edges == count)
    });
    if let (Some(population), None) = (matching.next(), matching.next()) {
        return Ok(populations.supports(population));
    }
    let roster_end = standard_surface_records(brep, face_count)
        .or_else(|| sequential_surface_records(brep, surfaces, face_count))
        .and_then(|records| records.last().map(StandardSurfaceRecord::end));
    if let Some(first) = roster_end.filter(|end| brep.get(*end) == Some(&0x60)) {
        let Some(rows) = standard_curve_supports_at(brep, face_count, first) else {
            return Ok(Vec::new());
        };
        return if edge_count.is_none_or(|count| rows.len() == count) {
            Ok(rows)
        } else {
            Ok(Vec::new())
        };
    }

    let mut runs = RowRuns::default();
    let mut candidate = None;
    for start in roster_end.unwrap_or(0)..brep.len() {
        if brep.get(start) != Some(&0x60)
            || standard_curve_support_has_predecessor(brep, face_count, start)
        {
            continue;
        }
        let Some(rows) = runs.supports(brep, face_count, start) else {
            continue;
        };
        if edge_count.is_none_or(|count| rows == count) && candidate.replace(start).is_some() {
            return Ok(Vec::new());
        }
    }
    Ok(candidate
        .and_then(|start| standard_curve_supports_at(brep, face_count, start))
        .unwrap_or_default())
}

fn standard_curve_supports_at(
    brep: &[u8],
    face_count: usize,
    mut position: usize,
) -> Option<Vec<StandardCurveSupport>> {
    let mut rows = Vec::new();
    while brep.get(position) == Some(&0x60) {
        let (row, end) = standard_curve_support_row_at(brep, face_count, position)?;
        rows.push(row);
        position = end;
    }
    (!rows.is_empty()).then_some(rows)
}

fn standard_curve_support_row_at(
    brep: &[u8],
    face_count: usize,
    position: usize,
) -> Option<(StandardCurveSupport, usize)> {
    let tag = View::u32_le_at(brep, position + 1)?;
    let (geometry, refs) = curve_body_at(brep, position)?;
    let (face0, next) = face_ref(brep, refs)?;
    let (face1, end) = face_ref(brep, next)?;
    (face0 < face_count && face1 < face_count).then_some((
        StandardCurveSupport {
            pos: position,
            tag,
            faces: [face0, face1],
            geometry,
        },
        end,
    ))
}

/// The curve body of the support row at `position`, and the first byte after
/// the body.
fn curve_body_at(brep: &[u8], position: usize) -> Option<(StandardCurveGeometry, usize)> {
    const LINE: [u8; 4] = [0x02, 0x00, 0x33, 0x36];
    const CIRCLE: [u8; 4] = [0x12, 0x00, 0x33, 0x37];

    let header = brep.get(position + 5..position + 9);
    if header == Some(&LINE) {
        Some((StandardCurveGeometry::Line, position + 9))
    } else if header == Some(&CIRCLE) {
        let cx = View::f32_be_at(brep, position + 9)?;
        let cy = View::f32_be_at(brep, position + 13)?;
        let cz = View::f32_be_at(brep, position + 17)?;
        let radius = View::f32_be_at(brep, position + 21)?;
        let center = FinitePoint3::new(Point3::new(f64::from(cx), f64::from(cy), f64::from(cz)))?;
        let radius = PositiveLength::new(f64::from(radius))?;
        Some((
            StandardCurveGeometry::Circle { center, radius },
            position + 25,
        ))
    } else if matches!(
        brep.get(position + 5..position + 7),
        Some([0, 0] | [0xff, 0xff])
    ) {
        Some((StandardCurveGeometry::Bspline, position + 7))
    } else {
        None
    }
}

fn standard_curve_support_has_predecessor(brep: &[u8], face_count: usize, start: usize) -> bool {
    // resource-cap: MAX_ROW_BYTES = 1
    const MAX_ROW_BYTES: usize = 35;
    let mut candidates = match start.checked_sub(MAX_ROW_BYTES) {
        Some(first) => first..start,
        None => 0..start,
    };
    candidates.any(|candidate| {
        brep[candidate] == 0x60
            && standard_curve_support_row_at(brep, face_count, candidate)
                .is_some_and(|(_, end)| end == start)
    })
}

/// Decode the analytic parameters carried inline in a curved surface's kind
/// record. The big-endian `f32` payload begins immediately after the 3-byte
/// `00 33 <kind>` marker ([spec §5.8](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#58-analytic-surface-records-in-surfacicreps)). Returns `None` for the plane kind (its
/// parameters are in a separate bridged record) and for any non-finite or
/// invalid payload.
pub(super) fn decode_curved(brep: &[u8], prefix: &SurfacePrefix) -> Option<SurfaceGeometry> {
    let mut view = View::over_retained(brep);
    view.seek(prefix.pos + 3)?; // skip `00 33 <kind>`
    match prefix.kind {
        AnalyticSurfaceKind::Sphere => {
            // sphere: cx cy cz radius
            let (cx, cy, cz, r) = (
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
            );
            let center = pt(cx, cy, cz)?;
            let radius = PositiveLength::new(f64::from(r))?;
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::new(
                    center,
                    OrthonormalFrame3::IDENTITY,
                    NonZeroLength::from(radius),
                ),
            )))
        }
        AnalyticSurfaceKind::Torus => {
            // torus: cx cy cz ax ay signed_major minor; sign(major) is sign(az).
            // The carrier is the full torus of radius |major|. When minor exceeds
            // that radius the point set also contains the sheet across the axis.
            let (cx, cy, cz, ax, ay, major, minor) = (
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
            );
            let center = pt(cx, cy, cz)?;
            let signed_major = NonZeroLength::new(f64::from(major))?;
            let major_radius = signed_major.abs();
            let minor_radius = PositiveLength::new(f64::from(minor))?;
            if ax * ax + ay * ay > 1.0 + 1e-4 {
                return None;
            }
            let axis = axis_from_xy(ax, ay, signed_major.get())?;
            let frame = OrthonormalFrame3::new(
                *axis.as_raw(),
                cadmpeg_ir::geometry::derive_reference_direction(*axis.as_raw()),
            )?;
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::new(
                    center,
                    frame,
                    major_radius,
                    NonZeroLength::from(minor_radius),
                ),
            )))
        }
        AnalyticSurfaceKind::Cylinder => {
            // cylinder: px py pz ax ay radius; sign(radius) carries sign(az).
            let (px, py, pz, ax, ay, radius) = (
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
                view.f32_be()?,
            );
            let origin = pt(px, py, pz)?;
            let signed_radius = NonZeroLength::new(f64::from(radius))?;
            if ax * ax + ay * ay > 1.0 + 1e-4 {
                return None;
            }
            let axis = axis_from_xy(ax, ay, signed_radius.get())?;
            let frame = OrthonormalFrame3::new(
                *axis.as_raw(),
                cadmpeg_ir::geometry::derive_reference_direction(*axis.as_raw()),
            )?;
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                    origin,
                    frame,
                    signed_radius.abs(),
                ),
            )))
        }
        AnalyticSurfaceKind::Cone => {
            let (origin, axis, angle) = cone_fields(&mut view)?;
            if !is_half_angle(angle) {
                return None;
            }
            let frame = OrthonormalFrame3::new(
                *axis.as_raw(),
                cadmpeg_ir::geometry::derive_reference_direction(*axis.as_raw()),
            )?;
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::new(
                    origin,
                    frame,
                    NonNegativeLength::ZERO,
                    PositiveReal::ONE,
                    angle.into(),
                ),
            )))
        }
        AnalyticSurfaceKind::Plane => None, // plane: parameters in a separate bridged record.
    }
}

/// The point on the axis and the axis of a cone record whose last parameter is
/// not a half-angle.
pub(super) fn cone_axis_without_angle(
    brep: &[u8],
    prefix: &SurfacePrefix,
) -> Option<(FinitePoint3, UnitVector3)> {
    if prefix.kind != AnalyticSurfaceKind::Cone {
        return None;
    }
    let mut view = View::over_retained(brep);
    view.seek(prefix.pos + 3)?;
    let (origin, axis, angle) = cone_fields(&mut view)?;
    (!is_half_angle(angle)).then_some((origin, axis))
}

/// The fields `x y z ax ay angle` of a cone record. The sign of the angle is
/// the sign of the third axis component.
fn cone_fields(view: &mut View<'_>) -> Option<(FinitePoint3, UnitVector3, PositiveAngle)> {
    let origin = pt(view.f32_be()?, view.f32_be()?, view.f32_be()?)?;
    let (ax, ay) = (view.f32_be()?, view.f32_be()?);
    let signed = NonZeroAngle::new(f64::from(view.f32_be()?))?;
    let axis = axis_from_xy(ax, ay, signed.get())?;
    Some((origin, axis, signed.abs()))
}

fn is_half_angle(angle: PositiveAngle) -> bool {
    angle.get() < f64::from(std::f32::consts::FRAC_PI_2)
}

/// Read the face-side witness point following a standard cylinder or torus
/// carrier's big-endian parameter block.
#[must_use]
pub(super) fn standard_face_witness(brep: &[u8], marker_pos: usize) -> Option<FinitePoint3> {
    if brep.get(marker_pos..marker_pos + 2) != Some(&[0x00, 0x33]) {
        return None;
    }
    let kind = *brep.get(marker_pos + 2)?;
    let offset = match kind {
        0x33 => 27,
        0x38 => 31,
        _ => return None,
    };
    let values = [
        f32_le(brep, marker_pos + offset)?,
        f32_le(brep, marker_pos + offset + 4)?,
        f32_le(brep, marker_pos + offset + 8)?,
    ];
    pt(values[0], values[1], values[2])
}

fn pt(x: f32, y: f32, z: f32) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// Recover the third axis component from the unit-norm constraint, taking its
/// sign from a companion signed field (the cone/cylinder store `sign(az)` in the
/// sign of the semi-angle / radius).
fn axis_from_xy(ax: f32, ay: f32, signed: f64) -> Option<UnitVector3> {
    let norm2 = f64::from(ax).mul_add(f64::from(ax), f64::from(ay) * f64::from(ay));
    let residual = 1.0 - norm2;
    let az = if residual > F32_UNIT_NORM2_ROUNDING_TOLERANCE {
        residual.sqrt().copysign(signed)
    } else {
        0.0
    };
    UnitVector3::normalized_by_largest_component(Vector3::new(f64::from(ax), f64::from(ay), az))
}

fn f32_le(bytes: &[u8], at: usize) -> Option<f32> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    view.f32_le()
}

fn face_ref(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    match *bytes.get(at)? {
        0xff => Some((index_from_u32(View::u32_le_at(bytes, at + 1)?), at + 5)),
        value => Some((usize::from(value), at + 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::axis_from_xy;

    #[test]
    fn analytic_surface_records_require_the_complete_fixed_length_and_sense() {
        for (kind, prebyte, length) in [
            (0x32, 0x02, 49),
            (0x33, 0x1a, 73),
            (0x34, 0x1a, 73),
            (0x35, 0x12, 65),
            (0x38, 0x1e, 77),
        ] {
            let mut bytes = vec![1, 0, 0, 0, prebyte, 0, 0x33, kind];
            bytes.resize(length, 0);
            for sense in [0x01, 0xff] {
                bytes[length - 1] = sense;
                let prefixes = crate::test_support::with_service_context(|_ctx| {
                    super::surface_prefixes(&bytes)
                });
                assert_eq!(prefixes.len(), 1);
                assert_eq!(prefixes[0].pos, 5);
                assert_eq!(super::face_sense(&bytes, &prefixes[0]), Some(sense == 1));
            }
            for end in 0..length {
                assert!(crate::test_support::with_service_context(|_ctx| {
                    super::surface_prefixes(&bytes[..end])
                })
                .is_empty());
            }
            for sense in [0, 2, 0x60] {
                bytes[length - 1] = sense;
                assert!(crate::test_support::with_service_context(|_ctx| {
                    super::surface_prefixes(&bytes)
                })
                .is_empty());
            }
            bytes[length - 1] = 1;
            bytes[4] = prebyte + 1;
            assert!(crate::test_support::with_service_context(|_ctx| {
                super::surface_prefixes(&bytes)
            })
            .is_empty());
        }
    }

    #[test]
    fn plane_parameters_use_only_the_admitted_surface_roster() {
        let mut bytes = vec![1, 0, 0, 0, 2, 0, 0x33, 0x32];
        for value in [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x01);
        let records =
            crate::test_support::with_service_context(|_ctx| super::surface_prefixes(&bytes))
                .into_iter()
                .map(super::StandardSurfaceRecord::Analytic)
                .collect::<Vec<_>>();
        // A different population repeats the tag outside the admitted roster.
        bytes.extend_from_within(..);
        let normals = std::collections::HashMap::from([(
            1,
            cadmpeg_ir::units::FiniteVector::new([0.0, 0.0, 1.0]).expect("finite plane normal"),
        )]);
        let planes = crate::test_support::with_service_context(|_ctx| {
            super::plane_params(&bytes, &records, &normals)
        });
        assert_eq!(planes.len(), 1);
        assert_eq!(planes[0].target, 1);
    }

    #[test]
    fn support_predecessor_requires_the_row_marker() {
        // A line support row is 60, its u32 tag, the five-byte line body,
        // and two local face references (format specification section 5.5).
        let mut bytes = vec![
            0x60, 1, 0, 0, 0, 2, 0, 0x33, 0x36, 0, 1, 0x60, 2, 0, 0, 0, 2, 0, 0x33, 0x36, 0, 1,
        ];
        assert!(
            crate::test_support::with_service_context(|ctx| super::standard_curve_supports(
                ctx,
                &bytes,
                &bytes,
                2,
                Some(1)
            ))
            .expect("read the standard curve supports")
            .is_empty()
        );
        for marker in 0..=u8::MAX {
            if marker == 0x60 {
                continue;
            }
            bytes[0] = marker;
            let rows = crate::test_support::with_service_context(|ctx| {
                super::standard_curve_supports(ctx, &bytes, &bytes, 2, Some(1))
            })
            .expect("read the standard curve supports");
            assert_eq!(rows.len(), 1, "preceding non-row marker {marker:#04x}");
            assert_eq!(rows[0].pos, 11);
            assert_eq!(rows[0].tag, 2);
            assert_eq!(rows[0].faces, [0, 1]);
        }
    }

    #[test]
    fn axis_from_xy_discards_binary32_equatorial_norm_roundoff() {
        const AXIS_COMPONENT_TOLERANCE: f64 = 1e-7;
        let axis = axis_from_xy(0.707_106_77_f32, -0.707_106_77_f32, 1.0).expect("axis");
        let axis = axis.as_raw();

        assert_eq!(axis.z, 0.0);
        assert!((axis.x - std::f64::consts::FRAC_1_SQRT_2).abs() < AXIS_COMPONENT_TOLERANCE);
        assert!((axis.y + std::f64::consts::FRAC_1_SQRT_2).abs() < AXIS_COMPONENT_TOLERANCE);
    }

    #[test]
    fn axis_from_xy_preserves_a_genuine_third_component() {
        const AXIS_COMPONENT_TOLERANCE: f64 = 1e-15;
        let x = 0.8_f32;
        let y = 0.5_f32;
        let axis = axis_from_xy(x, y, -1.0).expect("axis");
        let axis = axis.as_raw();
        let x = f64::from(x);
        let y = f64::from(y);
        let expected = (1.0 - x * x - y * y).sqrt();

        assert!((axis.z + expected).abs() < AXIS_COMPONENT_TOLERANCE);
    }
    #[test]
    fn f32_read_distinguishes_truncation_from_stored_nan() {
        assert_eq!(super::f32_le(&[0; 3], 0), None);
        assert_eq!(super::f32_le(&[0; 4], 5), None);
        assert!(super::f32_le(&f32::NAN.to_le_bytes(), 0)
            .expect("complete stored NaN")
            .is_nan());
        assert_eq!(super::f32_le(&1.5_f32.to_le_bytes(), 0), Some(1.5));
    }

    #[test]
    fn surface_prefix_and_vertex_roster_parse_one_entry_each() {
        let mut prefix = vec![0; crate::layout::analytic_surface_cylinder::LEN];
        prefix[..9].copy_from_slice(&[0x12, 0x34, 0x56, 0, 0x1a, 0, 0x33, 0x33, 0]);
        prefix[crate::layout::analytic_surface_cylinder::SIGN] = 1;
        assert_eq!(super::surface_prefixes(&prefix).len(), 1);
        let roster = [0x54, 1, 0, 0, 0, 0, 0];
        assert_eq!(super::standard_vertex_roster(&roster, 1), Some(vec![1]));
    }

    #[test]
    fn surface_populations_collect_one_population() {
        let mut bytes = vec![0x34, 0x12, 0, 0, 0, 0];
        for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x01);
        let analytic = bytes.len();
        bytes.extend_from_slice(&[0x78, 0x56, 0, 0, 0x1a, 0, 0x33, 0x33]);
        bytes.resize(analytic + 72, 0);
        bytes.push(0xff);
        bytes.extend_from_slice(&[0x60, 1, 0, 0, 0x00, 0x02, 0x00, 0x33, 0x36, 0, 1]);
        let populations = crate::test_support::with_service_context(|ctx| {
            super::standard_surface_populations(ctx, &bytes)
        })
        .expect("compute the standard surface populations");
        assert_eq!(populations.populations.len(), 1);
    }

    /// `count` torus records, each with a plane record in its last bytes, and
    /// one support table behind the last of them.
    fn nested_rosters(count: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        for tag in 1..=count {
            bytes.extend_from_slice(&[tag, 0, 0, 0, 0x1e, 0, 0x33, 0x38]);
            bytes.resize(bytes.len() + 20, 0);
            bytes.extend_from_slice(&[tag, 1, 0, 0, 0x02, 0, 0x33, 0x32]);
            for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.push(0x01);
        }
        for tag in 1..=3 {
            bytes.extend_from_slice(&[0x60, tag, 0, 0, 0, 0x02, 0x00, 0x33, 0x36, 0, 0]);
        }
        bytes
    }

    #[test]
    fn chains_that_reach_one_record_share_the_records_behind_it() {
        let bytes = nested_rosters(200);
        let table = super::standard_surface_record_table(&bytes);
        assert_eq!(table.records.len(), 400);
        let chains = table.chains(vec![false; table.records.len()]);
        let roster_end = 200 * crate::layout::analytic_surface_torus::LEN;
        assert_eq!(chains.len(), 201);
        assert!(chains.iter().all(|chain| chain.end == roster_end));
        assert_eq!(chains[0].faces, 200);
        for (chain, faces) in chains[1..].iter().zip((1..=200).rev()) {
            assert_eq!(chain.faces, faces);
            assert_eq!(table.chain_records(*chain).len(), faces);
        }
        let populations = crate::test_support::with_service_context(|ctx| {
            super::standard_surface_populations(ctx, &bytes)
        })
        .expect("nested rosters");
        assert_eq!(populations.populations.len(), 201);
        assert!(populations.populations.iter().all(|found| found.edges == 3));
        assert_eq!(populations.supports(&populations.populations[7]).len(), 3);
    }

    #[test]
    fn row_runs_read_each_row_once() {
        let reads = std::cell::Cell::new(0);
        let mut runs = super::RowRuns::default();
        for start in (0..1000).rev().chain(0..1000) {
            let run = runs.at(start, |position| {
                reads.set(reads.get() + 1);
                (position < 1000).then_some((position + 1, position))
            });
            assert_eq!(
                run,
                super::RowRun {
                    rows: 1000 - start,
                    faces: 999,
                    end: 1000,
                }
            );
        }
        assert_eq!(reads.get(), 1001);
    }

    #[test]
    fn surface_roster_census_distinguishes_support_from_roster_closure() {
        let mut bytes = vec![0x34, 0x12, 0, 0, 0, 0];
        for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x01);
        bytes.push(0x60);
        let census = crate::test_support::with_service_context(|ctx| {
            super::surface_roster_census(ctx, &bytes)
        })
        .expect("census");
        assert_eq!(census.rosters, 1);
        assert_eq!(census.records, 1);
        assert_eq!(census.supported_rosters, 0);
        assert_eq!(census.supported_records, 0);

        bytes.extend_from_slice(&[1, 0, 0, 0x00, 0x02, 0x00, 0x33, 0x36, 0, 0]);
        let census = crate::test_support::with_service_context(|ctx| {
            super::surface_roster_census(ctx, &bytes)
        })
        .expect("supported census");
        assert_eq!(census.rosters, 1);
        assert_eq!(census.records, 1);
        assert_eq!(census.supported_rosters, 1);
        assert_eq!(census.supported_records, 1);
    }

    #[test]
    fn high_u32_carrier_tags_decode_surfaces_supports_and_vertex_roster() {
        let mut bytes = Vec::new();
        let freeform_tag = 0x016f_67da_u32;
        bytes.extend_from_slice(&freeform_tag.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x01);

        let plane_tag = 0x016f_67db_u32;
        bytes.extend_from_slice(&plane_tag.to_le_bytes());
        bytes.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x01);

        let edge_tag = 0x016f_6016_u32;
        bytes.push(0x60);
        bytes.extend_from_slice(&edge_tag.to_le_bytes());
        bytes.extend_from_slice(&[0x02, 0x00, 0x33, 0x36, 0, 1]);

        let populations = crate::test_support::with_service_context(|ctx| {
            super::standard_surface_populations(ctx, &bytes)
        })
        .expect("compute populations with >24-bit carrier tags");
        assert_eq!(populations.populations.len(), 1);
        let population = &populations.populations[0];
        assert_eq!(populations.records(population).len(), 2);
        assert_eq!(populations.supports(population).len(), 1);
        assert_eq!(populations.supports(population)[0].tag, edge_tag);

        let mut roster = Vec::new();
        for tag in [0x016f_6017_u32, 0x016f_6018_u32] {
            roster.push(0x54);
            roster.extend_from_slice(&tag.to_le_bytes());
            roster.extend_from_slice(&[0, 0]);
        }
        assert_eq!(
            super::standard_vertex_roster(&roster, 2),
            Some(vec![0x016f_6017, 0x016f_6018])
        );
    }

    #[test]
    fn pair_standard_vertex_rosters_matches_repeated_counts_in_source_order() {
        let mut bytes = Vec::new();
        for run in [vec![10u32, 11], vec![20u32, 21]] {
            for tag in run {
                bytes.push(0x54);
                bytes.extend_from_slice(&tag.to_le_bytes());
                bytes.extend_from_slice(&[0, 0]);
            }
            bytes.push(0xff);
        }
        // Single-count lookup withholds repeated cardinality.
        assert_eq!(super::standard_vertex_roster(&bytes, 2), None);
        // Positional multi-population pairing binds both rosters cleanly.
        assert_eq!(
            super::pair_standard_vertex_rosters(&bytes, &[2, 2]),
            vec![Some(vec![10, 11]), Some(vec![20, 21])]
        );
    }
}
