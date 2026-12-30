// SPDX-License-Identifier: Apache-2.0
//! E5 storage-variant record decoders.
//!
//! Decodes E5 `05 08 01` vertex rosters, class-`0xc8` planes, `0xff` edge-use
//! records, and the direct surface carriers. [`super::sweeps`] reads the swept carriers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;

use crate::analytic::charts::{ConePayload, CylinderPayload, SpherePayload, TorusPayload};
use crate::families::a5a8::records::{collapsed_station, rolling_ball_jet_site, rolling_ball_site};
use crate::layout::e5_rolling_ball_tail as d8_tail;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::transform::Transform;

use crate::families::e5::graph::Sign;
use crate::families::e5::{expand_knots, finite_f64_le, read_lane};
use crate::wire::bytes::{components_without_zeros, f64_le, f64_point, read_f64_array};
use crate::wire::records::scan_vertex_records;

/// A class-`0xc8` plane carrier.
#[derive(Debug, Clone)]
pub(in crate::families::e5) struct E5Plane {
    pub(super) pos: usize,
    pub(super) record_id: u32,
    pub(super) origin: FinitePoint3,
    pub(super) axes: (UnitVector3, UnitVector3),
}

/// Payload byte `0` of an analytic surface.
const E5_CHART_LEAD: u8 = 0x80;
const E5_PLANE_MASK: usize = 25;
/// The length of a class-`0xc8` payload without a mask.
const E5_FULL_PLANE_LEN: usize = 121;
/// The U and V bounds at the end of a class-`0xc8` payload.
const E5_PLANE_BOUNDS_LEN: usize = 32;
const E5_PLANE_AXIS_TOLERANCE: f64 = 1.0e-9;

/// Read `ux,uy,uz,vx,vy,vz` from a class-`0xc8` payload.
///
/// A set mask bit elides a zero component. The 121-byte payload has no mask
/// and stores every component. The two markers after the axes are exactly `1.0`.
pub(in crate::families) fn stored_plane_axes(payload: &[u8]) -> Option<(UnitVector3, UnitVector3)> {
    if payload.first() != Some(&E5_CHART_LEAD) {
        return None;
    }
    let mut view = View::over_retained(payload);
    view.seek(E5_PLANE_MASK)?;
    let omitted = if payload.len() == E5_FULL_PLANE_LEN {
        0
    } else {
        view.u8().filter(|mask| mask >> 6 == 0)?
    };
    let u_axis = components_without_zeros(&mut view, omitted)?;
    let v_axis = components_without_zeros(&mut view, omitted >> 3)?;
    let markers = [view.f64_le()?, view.f64_le()?];
    if markers != [1.0, 1.0] || view.remaining() != E5_PLANE_BOUNDS_LEN {
        return None;
    }
    let u_axis = UnitVector3::new(u_axis.into())?;
    let v_axis = UnitVector3::new(v_axis.into())?;
    (u_axis.as_raw().dot(*v_axis.as_raw()).abs() <= E5_PLANE_AXIS_TOLERANCE)
        .then_some((u_axis, v_axis))
}

impl E5Plane {
    pub(super) fn surface(&self) -> Option<E5Surface> {
        let (u_axis, v_axis) = self.axes;
        let normal = UnitVector3::normalized(u_axis.as_raw().cross(*v_axis.as_raw()))?;
        let frame = OrthonormalFrame3::from_units(normal, u_axis)?;
        Some(E5Surface {
            pos: self.pos,
            record_id: self.record_id,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(self.origin, frame),
            )),
            uv_scale: [FiniteReal::ONE; 2],
            procedure: None,
            assumed_form: false,
        })
    }
}

#[derive(Debug, Clone)]
pub(in crate::families) struct E5Procedure {
    pub(in crate::families) definition: ProceduralSurfaceDefinition,
    pub(in crate::families) directrix: Option<(CurveId, CurveGeometry)>,
    pub(in crate::families) offset_base:
        Option<(Option<cadmpeg_ir::ids::SurfaceId>, Box<E5Surface>)>,
}

#[derive(Debug, Clone)]
pub(in crate::families) struct E5Surface {
    /// Offset of the `e5 0d 03` record in the source buffer.
    pub(super) pos: usize,
    pub(in crate::families) record_id: u32,
    pub(in crate::families) geometry: SurfaceGeometry,
    pub(super) uv_scale: [FiniteReal; 2],
    pub(in crate::families) procedure: Option<E5Procedure>,
    /// A class-`0xe7` record in a stored form with an unsettled reading. The
    /// settled form has zero axis words, the identity parameterization, and
    /// two zero extrapolation descriptors.
    pub(in crate::families) assumed_form: bool,
}

impl E5Surface {
    pub(super) fn neutral_uv(&self, uv: [f64; 2]) -> Point2 {
        let map = crate::analytic::ChartMap {
            factor: self.uv_scale.map(FiniteReal::get),
            ..crate::analytic::ChartMap::IDENTITY
        };
        let [u, v] = map.point(uv);
        if self.exchanges_axes() {
            Point2::new(v, u)
        } else {
            Point2::new(u, v)
        }
    }

    /// A revolution has the profile parameter first in the native chart and
    /// second in the carrier.
    fn exchanges_axes(&self) -> bool {
        self.procedure.as_ref().is_some_and(|procedure| {
            matches!(
                procedure.definition,
                ProceduralSurfaceDefinition::AxisRevolution(_)
            )
        })
    }

    pub(super) fn reverses_native_chart(&self) -> bool {
        self.exchanges_axes()
            ^ self
                .uv_scale
                .iter()
                .fold(false, |odd, scale| odd ^ (scale.get() < 0.0))
    }

    pub(super) fn unread(record_id: u32) -> Self {
        Self {
            pos: 0,
            record_id,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            uv_scale: [FiniteReal::ONE; 2],
            procedure: None,
            assumed_form: false,
        }
    }

    pub(super) fn is_unread(&self) -> bool {
        matches!(
            self.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )
    }
}

/// A class-`0xd8` E5 rolling-ball surface carrier.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct E5RollingBallJet {
    pub(super) pos: usize,
    pub(in crate::families) record_id: u32,
    /// Knots, multiplicities, and complete derivative channels in native order.
    stations: Vec<
        cadmpeg_ir::geometry::blends::RollingBallJetStation<
            FiniteReal,
            FiniteVector3,
            FinitePoint3,
        >,
    >,
    pub(in crate::families) sense: Sign,
    radius: PositiveReal,
    pub(in crate::families) assumed_limits: bool,
    pub(in crate::families) chord_angles: usize,
}

impl E5RollingBallJet {
    const DEGREE: u32 = 5;

    pub(in crate::families) fn definition(&self) -> Option<ProceduralSurfaceDefinition> {
        let stations = self.stations.clone();
        cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(Self::DEGREE, stations)
            .ok()
            .map(ProceduralSurfaceDefinition::RollingBallJet)
    }

    pub(super) fn surface(&self, construction: ProceduralSurfaceId) -> Option<E5Surface> {
        Some(E5Surface {
            pos: self.pos,
            record_id: self.record_id,
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: None,
            },
            uv_scale: [FiniteReal::ONE, FiniteReal::new(1.0 / self.radius.get())?],
            procedure: Some(E5Procedure {
                definition: self.definition()?,
                directrix: None,
                offset_base: None,
            }),
            assumed_form: false,
        })
    }
}

/// A class-`0xf1` surface wrapper.
///
/// The first reference names the underlying carrier when the tail kind
/// selects that carrier's class. The other four references are the bounding
/// surfaces and the pcurves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::families) struct E5SurfaceWrapper {
    pos: usize,
    pub(in crate::families) record_id: u32,
    references: [u32; 5],
    kind: u16,
}

impl E5SurfaceWrapper {
    #[must_use]
    pub(in crate::families) fn underlying_surface(&self) -> u32 {
        self.references[0]
    }
}

#[derive(Clone, Copy)]
pub(in crate::families) struct E5Record {
    pub(super) pos: usize,
    pub(in crate::families) class: u8,
    size: usize,
}

impl E5Record {
    pub(in crate::families) fn read<'a>(&self, data: &'a [u8]) -> Option<(u32, &'a [u8])> {
        let id_at = self.pos.checked_add(9_usize)?;
        let start = self.payload_start()?;
        let end = start.checked_add(self.size)?;
        Some((View::u32_le_at(data, id_at)?, data.get(start..end)?))
    }

    fn payload_start(&self) -> Option<usize> {
        self.pos.checked_add(13_usize)
    }

    fn end(&self) -> Option<usize> {
        self.payload_start()?.checked_add(self.size)
    }
}

const MARKER: &[u8; 3] = &crate::layout::token::E5_RECORD_FAMILY;

const _: () = assert!(
    MARKER[0] == crate::container::E5_MARKER[0]
        && MARKER[1] == crate::container::E5_MARKER[1]
        && MARKER[2] == crate::container::E5_MARKER[2],
    "the E5 layout token and the container E5 marker must state the same bytes"
);

const E5_D8_RADIUS_TOLERANCE: f64 = 1e-8;
/// Slack of a class-`0xd8` station: the relative difference of its radii, and
/// the difference in radians between its stated and its measured angle.
const E5_D8_STATION_TOLERANCE: f64 = 1e-8;
const SPHERE_CHART_RELATIVE: f64 = 1e-8;

pub(super) fn e5_records(data: &[u8]) -> impl Iterator<Item = E5Record> + '_ {
    crate::container::all_e5_record_spans(data).filter_map(|range| e5_record(data, range.start))
}

pub(in crate::families) fn e5_frames(data: &[u8]) -> impl Iterator<Item = E5Record> + '_ {
    crate::container::all_e5_frame_spans(data).filter_map(|range| e5_record(data, range.start))
}

fn e5_record(data: &[u8], pos: usize) -> Option<E5Record> {
    let class_at = pos.checked_add(3_usize)?;
    let size_at = pos.checked_add(5_usize)?;
    Some(E5Record {
        pos,
        class: *data.get(class_at)?,
        size: View::u16_le_at(data, size_at).map(usize::from)?,
    })
}

/// Read the complete ordered E5 `05 08 01` coordinate roster matching the
/// referenced vertex population. The roster may be split into multiple runs;
/// marker-like bytes inside framed payloads are not vertex rows.
pub(super) fn e5_vertices(data: &[u8], vertex_count: usize) -> Vec<FinitePoint3> {
    if vertex_count == 0 {
        return Vec::new();
    }
    let mut vertices = Vec::new();
    let mut region_start = 0usize;
    for record in e5_records(data) {
        let Some(slice) = data.get(region_start..record.pos) else {
            return Vec::new();
        };
        for vertex in scan_vertex_records(slice) {
            vertices.push(vertex);
        }
        let Some(end) = record.end() else {
            return Vec::new();
        };
        region_start = end;
    }
    if let Some(tail) = data.get(region_start..) {
        for vertex in scan_vertex_records(tail) {
            vertices.push(vertex);
        }
    }
    if vertices.len() != vertex_count {
        return Vec::new();
    }
    vertices
}

/// Decode the origin, natural bounds, and stored axes of E5 class-`0xc8`
/// planes. A record without a stored unit orthogonal frame is not a plane.
pub(super) fn e5_planes(data: &[u8]) -> Vec<E5Plane> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        let pos = record.pos;
        let unmasked = record.size == 121;
        let masked_span = (74_usize..=122_usize).contains(&record.size)
            && record
                .size
                .checked_sub(74_usize)
                .is_some_and(|span| span.checked_rem(8_usize) == Some(0));
        if record.class != 0xc8 || (!unmasked && !masked_span) {
            continue;
        }
        let Some(origin_at) = pos.checked_add(14_usize) else {
            continue;
        };
        let Some(origin) = f64_point(data, origin_at) else {
            continue;
        };
        let Some((record_id, payload)) = record.read(data) else {
            continue;
        };
        let Some(end) = record.end() else {
            continue;
        };
        let lane_finite = if unmasked {
            (0_usize..15_usize).all(|index| {
                index
                    .checked_mul(8_usize)
                    .and_then(|offset| offset.checked_add(1_usize))
                    .is_some_and(|offset| f64_le(payload, offset).is_some())
            })
        } else {
            let Some(scalar_count) = record
                .size
                .checked_sub(58_usize)
                .and_then(|span| span.checked_div(8_usize))
            else {
                continue;
            };
            (0_usize..scalar_count).all(|index| {
                index
                    .checked_mul(8_usize)
                    .and_then(|offset| offset.checked_add(39_usize))
                    .and_then(|offset| pos.checked_add(offset))
                    .is_some_and(|offset| f64_le(data, offset).is_some())
            })
        };
        let Some(bounds_at) = end.checked_sub(32_usize) else {
            continue;
        };
        if read_f64_array::<4>(data, bounds_at).is_none() || !lane_finite {
            continue;
        }
        let Some(axes) = stored_plane_axes(payload) else {
            continue;
        };
        out.push(E5Plane {
            pos,
            record_id,
            origin,
            axes,
        });
    }
    out
}

/// Decode complete E5 `0xff` edges.
pub(super) fn e5_edges(data: &[u8]) -> Vec<E5Edge> {
    let mut out = Vec::new();
    for record in e5_records(data).filter(|record| record.class == 0xff) {
        if let Some(edge) = record
            .read(data)
            .and_then(|(_, payload)| super::graph::parse_edge(payload))
        {
            out.push(edge);
        }
    }
    out
}

/// Decode E5 cylinder (`0xc9`), cone (`0xca`), sphere (`0xcb`), torus
/// (`0xcc`), and NURBS (`0xe7`) surface records. `file_offset` maps a position
/// of `data` to the source file.
pub(in crate::families) fn e5_surfaces(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<E5Surface>, CodecError> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        let pos = record.pos;
        let mut assumed_form = false;
        let decoded = match record.class {
            0xc9 => e5_cylinder(data, record),
            0xca => e5_cone(data, record),
            0xcb => e5_sphere(data, record),
            0xcc => e5_torus(data, record),
            0xe7 => e5_nurbs_surface(ctx, data, record, file_offset, refusal)?.map(
                |(geometry, assumed)| {
                    assumed_form = assumed;
                    (geometry, [FiniteReal::ONE, FiniteReal::ONE])
                },
            ),
            _ => None,
        };
        if let Some((geometry, uv_scale)) = decoded {
            let Some((record_id, _)) = record.read(data) else {
                continue;
            };
            out.push(E5Surface {
                pos,
                record_id,
                geometry,
                uv_scale,
                procedure: None,
                assumed_form,
            });
        }
    }
    Ok(out)
}

/// Decode E5 class-`0xd8` rolling-ball surface carriers.
///
/// The carrier stores three structure-of-arrays lanes of ten f64 channels:
/// position, first derivative, and second derivative. The first six channels
/// are the two limiting points, the next three are the centre, and the last
/// channel is the opening angle. The tail range, radius, and sense are kept on
/// the native record; the neutral definition contains the complete value and
/// derivative jets.
pub(in crate::families) fn e5_rolling_ball_jets(data: &[u8]) -> Vec<E5RollingBallJet> {
    let distances = e5_offset_distances(data);
    let mut jets = Vec::new();
    for record in e5_records(data).filter(|record| record.class == 0xd8) {
        let distance = record
            .read(data)
            .and_then(|(id, _)| distances.get(&id).copied())
            .unwrap_or(0.0);
        if let Some(jet) = parse_e5_rolling_ball_jet(data, record, distance) {
            jets.push(jet);
        }
    }
    jets
}

/// Offset distance of each class-`0xd6` result, keyed by its result carrier.
fn e5_offset_distances(data: &[u8]) -> HashMap<u32, f64> {
    e5_records(data)
        .filter(|record| record.class == 0xd6)
        .filter_map(|record| {
            let offset = super::graph::parse_offset_result(record.read(data)?.1)?;
            Some((offset.references[0], offset.distance.get()))
        })
        .collect()
}

fn parse_e5_rolling_ball_jet(
    data: &[u8],
    record: E5Record,
    offset: f64,
) -> Option<E5RollingBallJet> {
    let (mut view, station_count) = (|| {
        let mut view = View::over_retained(data).child(record.payload_start()?, record.end()?)?;
        if view.u8()? != 0x80 {
            return None;
        }
        let station_count = usize::try_from(view.u32_le()?).ok()?;
        let degree = view.u32_le()?;
        let zero0 = view.u32_le()?;
        let zero1 = view.u32_le()?;
        let repeated_station_count = usize::try_from(view.u32_le()?).ok()?;
        let zero2 = view.u32_le()?;
        (station_count >= 2
            && degree == E5RollingBallJet::DEGREE
            && repeated_station_count == station_count
            && [zero0, zero1, zero2] == [0; 3]
            && record.size
                == station_count
                    .checked_mul(252)
                    .and_then(|size| size.checked_add(88))?)
        .then_some((view, station_count))
    })()?;
    let station_count_u64 = u64_from_index(station_count);
    let mut knots = Vec::new();
    let mut multiplicities = Vec::new();
    let mut positions = Vec::new();
    let mut first_derivatives = Vec::new();
    let mut second_derivatives = Vec::new();
    let mut stations = Vec::new();

    (|| {
        read_d8_counted(&mut view, station_count_u64, 8, &mut knots, |view| {
            FiniteReal::new(view.f64_le()?)
        })?;
        if knots.windows(2).any(|pair| pair[0] >= pair[1]) {
            return None;
        }
        read_d8_counted(
            &mut view,
            station_count_u64,
            4,
            &mut multiplicities,
            read_d8_u32,
        )?;
        let interior_station_count = station_count.checked_sub(2)?;
        if multiplicities.first() != Some(&6)
            || multiplicities.last() != Some(&6)
            || multiplicities
                .iter()
                .skip(1)
                .take(interior_station_count)
                .any(|multiplicity| *multiplicity != 3)
        {
            return None;
        }
        read_d8_channel_rows(&mut view, station_count_u64, &mut positions)?;
        read_d8_channel_rows(&mut view, station_count_u64, &mut first_derivatives)?;
        read_d8_channel_rows(&mut view, station_count_u64, &mut second_derivatives)?;
        if view.remaining() != d8_tail::LEN {
            return None;
        }
        let parameter_min = view.f64_le()?;
        let parameter_max = view.f64_le()?;
        let section = [view.f64_le()?, view.f64_le()?];
        let radius = view.f64_le()?;
        let sense = match view.i32_le()? {
            -1 => Sign::Negative,
            1 => Sign::Positive,
            _ => return None,
        };
        let widest = [view.f64_le()?, view.f64_le()?];
        let slack = E5_D8_RADIUS_TOLERANCE * (1.0 + radius.abs());
        let spine = [knots.first()?.get(), knots.last()?.get()];
        let on_spine = spine[0]..=spine[1];
        if !on_spine.contains(&parameter_min)
            || !on_spine.contains(&parameter_max)
            || parameter_min >= parameter_max
            || !radius.is_finite()
            || radius <= 0.0
            || section[0].abs() > slack
            || !relative_close(section[1], radius, E5_D8_RADIUS_TOLERANCE)
            || !widest.into_iter().all(f64::is_finite)
            || widest[0] > slack
            || widest[1] < radius - slack
            || view.array::<3>()? != d8_tail::TERMINAL_VALUE
        {
            return None;
        }
        let section_radius = match sense {
            Sign::Negative => radius + offset,
            Sign::Positive => radius - offset,
        };
        let section_radius = PositiveReal::new(section_radius)?.get();
        let radius_slack = E5_D8_STATION_TOLERANCE / section_radius.min(1.0);
        let mut chord_angles = 0_usize;
        for (((position, first), second), (knot, multiplicity)) in positions
            .into_iter()
            .zip(first_derivatives)
            .zip(second_derivatives)
            .zip(knots.into_iter().zip(multiplicities))
        {
            let mut site = if let Some(site) =
                rolling_ball_site(position, [radius_slack, E5_D8_STATION_TOLERANCE])
            {
                site
            } else {
                chord_angles = chord_angles.checked_add(1_usize)?;
                collapsed_station(position, [radius_slack, E5_D8_STATION_TOLERANCE])?
            };
            site.move_rails(section_radius, radius_slack * section_radius)?;
            stations.push(cadmpeg_ir::geometry::blends::RollingBallJetStation {
                knot,
                multiplicity,
                site: rolling_ball_jet_site(&site, first, second),
            });
        }
        Some(E5RollingBallJet {
            pos: record.pos,
            record_id: View::u32_le_at(data, record.pos.checked_add(9_usize)?)?,
            stations,
            sense,
            radius: PositiveReal::new(radius)?,
            assumed_limits: widest[0] < -slack
                || widest[1] > radius + slack
                || [parameter_min, parameter_max] != spine,
            chord_angles,
        })
    })()
}

fn read_d8_counted<T>(
    view: &mut View<'_>,
    station_count_u64: u64,
    width: usize,
    values: &mut Vec<T>,
    mut read: impl FnMut(&mut View<'_>) -> Option<T>,
) -> Option<()> {
    view.counted(station_count_u64, width)?;
    for _ in 0..station_count_u64 {
        values.push(read(view)?);
    }
    Some(())
}

fn read_d8_u32(view: &mut View<'_>) -> Option<u32> {
    view.u32_le()
}

fn read_d8_channel_rows(
    view: &mut View<'_>,
    station_count_u64: u64,
    rows: &mut Vec<[FiniteReal; 10]>,
) -> Option<()> {
    read_d8_counted(view, station_count_u64, 80, rows, |view| {
        let mut row = [FiniteReal::ZERO; 10];
        for value in &mut row {
            *value = FiniteReal::new(view.f64_le()?)?;
        }
        Some(row)
    })
}

fn relative_close(left: f64, right: f64, tolerance: f64) -> bool {
    (left - right).abs() <= tolerance * left.abs().max(right.abs()).max(1.0)
}

/// Decode class-`0xf1` surface wrappers.
///
/// The payload is five references and a 28-byte tail. Reference
/// token width sets the payload length.
pub(in crate::families) fn e5_surface_wrappers(data: &[u8]) -> Vec<E5SurfaceWrapper> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        if record.class != 0xf1 {
            continue;
        }
        let Some((record_id, payload)) = record.read(data) else {
            continue;
        };
        let Some(parsed) = super::graph::parse_e5_fillet_wrapper(payload) else {
            continue;
        };
        out.push(E5SurfaceWrapper {
            pos: record.pos,
            record_id,
            references: parsed.references,
            kind: parsed.kind,
        });
    }
    out
}

/// The part a refused `e5 0d 03 e7` record is given up as (`catia.md`,
/// Partial decode).
const E5_NURBS_SURFACE_PART: &str = "e5-nurbs-surface";

/// The surface of a class-`0xe7` record and whether its form is assumed.
fn e5_nurbs_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: E5Record,
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(SurfaceGeometry, bool)>, CodecError> {
    let (Some(start), Some(end)) = (record.payload_start(), record.end()) else {
        return Ok(None);
    };
    let Some(mut view) = View::over_retained(data).child(start, end) else {
        return Ok(None);
    };
    if view.u8() != Some(0x80) {
        return Ok(None);
    }
    let (Some(u), Some(v)) = (read_nurbs_axis(&mut view), read_nurbs_axis(&mut view)) else {
        return Ok(None);
    };
    let Some((u_expanded_knots, u_count)) =
        expand_knots(u.degree, &u.knots, &u.multiplicities, |total, _| {
            total <= record.size
        })
    else {
        return Ok(None);
    };
    let Some((v_expanded_knots, v_count)) =
        expand_knots(v.degree, &v.knots, &v.multiplicities, |total, _| {
            total <= record.size
        })
    else {
        return Ok(None);
    };
    let Some(mode) = view.u16_le() else {
        return Ok(None);
    };
    if !matches!(mode, 0 | 1) {
        return Ok(None);
    }
    let Some(control_count) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    let control_count_u64 = u64_from_index(control_count);
    let point_bytes = if mode == 1 { 32 } else { 24 };
    if view.counted(control_count_u64, point_bytes).is_none() {
        return Ok(None);
    }

    let Some(control_points) =
        crate::nurbs::read_surface_poles(ctx, &mut view, control_count, "catia_e5_nurbs_poles")?
    else {
        return Ok(None);
    };
    let weights = if mode == 1 {
        let Some(weights) = crate::nurbs::read_surface_weights(
            ctx,
            &mut view,
            control_count,
            "catia_e5_nurbs_weights",
        )?
        else {
            return Ok(None);
        };
        Some(weights)
    } else {
        None
    };
    let Some(program) = super::limit_program::SurfaceLimits::read(&mut view) else {
        return Ok(None);
    };
    let settled = u.word == 0
        && v.word == 0
        && program.is_disabled_identity()
        && !program.suffix_controls.is_empty();
    let arcs = program.patches;
    let locals = program.locals();
    for (arcs, first_arc, locals, knots) in [
        (
            [arcs[0], arcs[1]],
            u.first_arc,
            [locals[0], locals[1]],
            &u.knots,
        ),
        (
            [arcs[2], arcs[3]],
            v.first_arc,
            [locals[2], locals[3]],
            &v.knots,
        ),
    ] {
        let limits = super::parameters::current_limits(arcs, first_arc, locals, |span| {
            Some([*knots.get(span)?, *knots.get(span.checked_add(1)?)?])
        });
        if limits.is_none() {
            return Ok(None);
        }
    }
    if !view.is_empty() {
        return Ok(None);
    }
    let Some(bytes) = data.get(record.pos..end) else {
        return Ok(None);
    };
    let frame = crate::nurbs::SourceFrame {
        kind: E5_NURBS_SURFACE_PART,
        offset: file_offset(record.pos),
        bytes,
    };
    let surface = crate::nurbs::assemble_nurbs_surface(
        [
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u.degree, u_expanded_knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v.degree, v_expanded_knots, false),
        ],
        v_count,
        (
            control_points,
            weights.map(crate::nurbs::SurfaceWeights::Raw),
        ),
        "e5 surface",
        refusal,
        &format_args!("e5 NURBS surface record at byte {}", record.pos),
        Some(frame),
    )?;
    Ok(surface.map(|surface| {
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface));
        (geometry, !settled)
    }))
}

/// The knots where the one-based arcs `arcs` of a class-`0xe7` payload start,
/// one per chart axis.
pub(super) fn nurbs_surface_arc_starts(payload: &[u8], arcs: [u32; 2]) -> Option<[f64; 2]> {
    let mut view = View::over_retained(payload);
    view.u8()?;
    let mut starts = [0.0; 2];
    for (start, arc) in starts.iter_mut().zip(arcs) {
        let axis = read_nurbs_axis(&mut view)?;
        let span = super::parameters::arc_span(axis.first_arc, arc)?;
        axis.knots.get(span.checked_add(1)?)?;
        *start = *axis.knots.get(span)?;
    }
    Some(starts)
}

pub(super) struct NurbsAxis {
    pub(super) degree: u32,
    pub(super) word: u32,
    first_arc: i32,
    pub(super) knots: Vec<f64>,
    pub(super) multiplicities: Vec<u32>,
}

pub(crate) fn nurbs_axis_header(view: &mut View<'_>) -> Option<(u32, u32, usize, i32)> {
    let (degree, zero, word, knot_count, first_arc) = (
        view.u32_le()?,
        view.u32_le()?,
        view.u32_le()?,
        usize::try_from(view.u32_le()?).ok()?,
        view.i32_le()?,
    );
    if degree == 0 || zero != 0 || word > 1 || knot_count == 0 {
        return None;
    }
    view.counted(u64_from_index(knot_count), 12)?;
    Some((degree, word, knot_count, first_arc))
}

pub(super) fn read_nurbs_axis(view: &mut View<'_>) -> Option<NurbsAxis> {
    let (degree, word, knot_count, first_arc) = nurbs_axis_header(view)?;

    let knots = read_lane(view, knot_count, 8, |view| Some(finite_f64_le(view)?.get()))?;
    let multiplicities = read_lane(view, knot_count, 4, View::u32_le)?;
    Some(NurbsAxis {
        degree,
        word,
        first_arc,
        knots,
        multiplicities,
    })
}

/// The scalars after the lead byte of an analytic chart.
fn e5_chart(data: &[u8], record: E5Record) -> Option<&[u8]> {
    record.read(data)?.1.strip_prefix(&[E5_CHART_LEAD])
}

fn e5_sphere(data: &[u8], record: E5Record) -> Option<(SurfaceGeometry, [FiniteReal; 2])> {
    let sphere = SpherePayload::read(e5_chart(data, record)?)?;
    let radius = sphere.radius.get();
    let units = sphere.scaled_frame.map(|axis| {
        <[f64; 3]>::from(axis.get())
            .map(|value| value / radius)
            .into()
    });
    let right_handed =
        Transform::from_columns(units)?.rigid_mirrored(2.0 * SPHERE_CHART_RELATIVE) == Some(false);
    let origin_agrees = sphere.chart_origin.is_none_or(|stored| {
        relative_close(stored.get(), sphere.expected_origin, SPHERE_CHART_RELATIVE)
    });
    (right_handed && origin_agrees).then_some(())?;
    let [reference, _, pole] = sphere.scaled_frame;
    let frame = OrthonormalFrame3::from_units(
        UnitVector3::normalized(pole.get())?,
        UnitVector3::normalized(reference.get())?,
    )?;
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::new(
            sphere.center,
            frame,
            sphere.radius.into(),
        ),
    ));
    let scale = FiniteReal::new(1.0 / sphere.construction_radius.get())?;
    Some((geometry, [scale, scale]))
}

fn increases([start, end]: [f64; 2]) -> bool {
    start < end
}

/// Whether two vectors are perpendicular units.
fn perpendicular_units(frame_u: Vector3, frame_v: Vector3) -> bool {
    UnitVector3::new(frame_u).is_some()
        && UnitVector3::new(frame_v).is_some()
        && frame_u.dot(frame_v).abs() <= E5_PLANE_AXIS_TOLERANCE
}

pub(super) fn turn_axis(frame_u: Vector3, frame_v: Vector3, axis: Vector3) -> Option<UnitVector3> {
    let turn = UnitVector3::new(frame_u.cross(frame_v))?;
    let admitted = perpendicular_units(frame_u, frame_v)
        && turn.as_raw().dot(axis).abs() >= 1.0 - E5_PLANE_AXIS_TOLERANCE;
    admitted.then_some(turn)
}

/// A record of another length than a chart still states the cylinder, on a chart
/// of its own radius.
fn e5_cylinder(data: &[u8], record: E5Record) -> Option<(SurfaceGeometry, [FiniteReal; 2])> {
    use crate::layout::e5_cylinder_payload as chart;
    const LONG_LEN: usize = chart::LEN + 8;
    let payload = record.read(data)?.1;
    let (geometry, radius, factor) = if payload.len() == chart::LEN || payload.len() == LONG_LEN {
        let stored = CylinderPayload::read(e5_chart(data, record)?)?;
        let [frame_u, frame_v] = stored.frame.map(FiniteVector3::get);
        (perpendicular_units(frame_u, frame_v)
            && increases(stored.u_range)
            && increases(stored.v_range))
        .then_some(())?;
        (stored.surface()?, stored.radius, stored.angular_factor)
    } else {
        let mut c = crate::wire::cursor::Cursor::new_at(payload, chart::ORIGIN)?;
        let origin = c.point3()?;
        let (geometry, radius) = crate::analytic::cylinder_uvr(&mut c, origin)?;
        (geometry, radius, PositiveReal::ONE)
    };
    let scale = FiniteReal::new(factor.get() / radius.get())?;
    Some((geometry, [scale, FiniteReal::ONE]))
}

/// Whether the stored frame of a chart is left-handed. It has no answer where
/// the rows are not perpendicular units.
fn left_handed_frame(frame: [FiniteVector3; 3]) -> Option<bool> {
    Transform::from_columns(frame.map(FiniteVector3::get))?
        .rigid_mirrored(2.0 * E5_PLANE_AXIS_TOLERANCE)
}

fn e5_cone(data: &[u8], record: E5Record) -> Option<(SurfaceGeometry, [FiniteReal; 2])> {
    let chart = e5_chart(data, record)?;
    let cone = ConePayload::read(chart)?;
    (cone.slant_shift == FiniteReal::ZERO
        && increases(cone.angular_range)
        && increases(cone.slant_range))
    .then_some(())?;
    let sense = if left_handed_frame(cone.frame)? {
        -1.0
    } else {
        1.0
    };
    let (geometry, _, half_angle) = cone.surface()?;
    let scale = [
        FiniteReal::new(sense / cone.angular_scale)?,
        FiniteReal::new(half_angle.get().cos() / cone.slant_scale.get())?,
    ];
    Some((SurfaceGeometry::Solved(geometry), scale))
}

/// A record that is shorter than a chart still states the torus, on a chart of
/// its own radii.
fn e5_torus(data: &[u8], record: E5Record) -> Option<(SurfaceGeometry, [FiniteReal; 2])> {
    let payload = record.read(data)?.1.get(1..)?;
    let (geometry, major, minor, left_handed) = if let Some(chart) = TorusPayload::read(payload) {
        let [major, minor] = chart.scales.map(PositiveReal::get);
        (
            chart.surface()?,
            major,
            minor,
            left_handed_frame(chart.frame) == Some(true),
        )
    } else {
        let mut c = crate::wire::cursor::Cursor::new_at(payload, 0)?;
        let (geometry, major_radius, minor_radius) = crate::analytic::torus_ozrr(&mut c)?;
        (geometry, major_radius.get(), minor_radius.get(), false)
    };
    let sense = if left_handed { -1.0 } else { 1.0 };
    let scale = [
        FiniteReal::new(sense / major)?,
        FiniteReal::new(1.0 / minor)?,
    ];
    Some((geometry, scale))
}

use super::graph::E5Edge;

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;

    use super::{e5_cylinder, e5_records, e5_rolling_ball_jets, e5_surfaces};
    use crate::test_support::test_e5::append_e5_record;

    const TEST_F64_TOLERANCE: f64 = 1e-12;

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= TEST_F64_TOLERANCE);
    }

    fn assert_point_close(actual: Point3, expected: Point3) {
        assert_close(actual.x, expected.x);
        assert_close(actual.y, expected.y);
        assert_close(actual.z, expected.z);
    }

    fn cone_payload(frame_v: [f64; 3], axis: [f64; 3], radius: f64) -> Vec<u8> {
        use crate::layout::e5_cone_payload as chart;
        let mut payload = vec![0u8; chart::LEN];
        payload[chart::LEAD] = chart::LEAD_VALUE;
        write_row(&mut payload, chart::ORIGIN, [1.0, 2.0, 3.0]);
        write_row(&mut payload, chart::FRAME_U, [1.0, 0.0, 0.0]);
        write_row(&mut payload, chart::FRAME_V, frame_v);
        write_row(&mut payload, chart::AXIS, axis);
        write_f64(&mut payload, chart::ANGLE, std::f64::consts::FRAC_PI_4);
        write_f64(&mut payload, chart::REFERENCE_RADIUS, radius);
        write_f64(&mut payload, chart::U_RANGE, 0.0);
        write_f64(&mut payload, chart::U_RANGE + 8, 1.0);
        write_f64(&mut payload, chart::V_RANGE, 0.0);
        write_f64(&mut payload, chart::V_RANGE + 8, 4.0);
        write_f64(&mut payload, chart::U_SCALE, 2.0);
        write_f64(&mut payload, chart::V_SCALE, 4.0);
        payload
    }

    fn write_f64(payload: &mut [u8], at: usize, value: f64) {
        payload[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn write_row(payload: &mut [u8], at: usize, row: [f64; 3]) {
        for (index, value) in row.into_iter().enumerate() {
            write_f64(payload, at + 8 * index, value);
        }
    }

    fn cylinder_record(long: bool, u_range: [f64; 2], frame_u: [f64; 3]) -> Vec<u8> {
        use crate::layout::e5_cylinder_payload as chart;
        let size = if long { chart::LEN + 8 } else { chart::LEN };
        let mut payload = vec![0u8; size];
        payload[chart::LEAD] = chart::LEAD_VALUE;
        write_row(&mut payload, chart::ORIGIN, [1.0, 2.0, 3.0]);
        write_row(&mut payload, chart::FRAME_U, frame_u);
        write_row(&mut payload, chart::FRAME_V, [0.0, 1.0, 0.0]);
        write_f64(&mut payload, chart::RADIUS, 2.5);
        write_f64(&mut payload, chart::U_RANGE, u_range[0]);
        write_f64(&mut payload, chart::U_RANGE + 8, u_range[1]);
        write_f64(&mut payload, chart::V_RANGE, -1.0);
        write_f64(&mut payload, chart::V_RANGE + 8, 4.0);
        write_f64(&mut payload, chart::MARK_U, 1.0);
        write_f64(&mut payload, chart::MARK_V, 1.0);
        if long {
            write_f64(&mut payload, chart::LEN, 9.0);
        }
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xc9, 7, &payload);
        bytes
    }

    #[test]
    fn e5_cylinder_admits_a_non_finite_trailing_scalar() {
        use crate::layout::e5_cylinder_payload as chart;
        let mut bytes = cylinder_record(true, [0.0, 1.0], [1.0, 0.0, 0.0]);
        let at = 13 + chart::LEN;
        bytes[at..at + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        let record = e5_records(&bytes).next().expect("one record");
        let (_geometry, scale) =
            e5_cylinder(&bytes, record).expect("trailing scalar is not the cylinder");
        assert_eq!(scale[0].get(), 1.0 / 2.5);
    }

    #[test]
    fn e5_cone_right_handed_frame_keeps_positive_u_scale() {
        let payload = cone_payload([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 2.0);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        let surfaces = crate::test_support::with_service_context(|ctx| {
            e5_surfaces(
                ctx,
                &bytes,
                &|at| at,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget");
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].uv_scale[0].get(), 0.5);
        assert_eq!(
            surfaces[0].uv_scale[1].get(),
            std::f64::consts::FRAC_PI_4.cos() / 4.0
        );
    }

    #[test]
    fn e5_cone_left_handed_frame_reverses_u_scale() {
        let payload = cone_payload([0.0, -1.0, 0.0], [0.0, 0.0, 1.0], 0.0);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        let surfaces = crate::test_support::with_service_context(|ctx| {
            e5_surfaces(
                ctx,
                &bytes,
                &|at| at,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget");
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].uv_scale[0].get(), -0.5);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = &surfaces[0].geometry
        else {
            panic!("expected a cone");
        };
        assert_eq!(cone.radius().get(), 0.0);
    }

    #[test]
    fn e5_torus_left_handed_frame_reverses_u_scale() {
        use crate::layout::e5_torus_payload as chart;
        for (side, u_scale) in [(1.0, 0.25), (-1.0, -0.25)] {
            let mut payload = vec![0u8; chart::LEN];
            payload[chart::LEAD] = chart::LEAD_VALUE;
            write_row(&mut payload, chart::FRAME_U, [1.0, 0.0, 0.0]);
            write_row(&mut payload, chart::FRAME_V, [0.0, side, 0.0]);
            write_row(&mut payload, chart::AXIS, [0.0, 0.0, 1.0]);
            write_f64(&mut payload, chart::MAJOR_RADIUS, 4.0);
            write_f64(&mut payload, chart::MINOR_RADIUS, 2.0);
            write_f64(&mut payload, chart::CHART_MAJOR_RADIUS, 4.0);
            write_f64(&mut payload, chart::CHART_MAJOR_RADIUS + 8, 2.0);
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xcc, 7, &payload);
            let surfaces = crate::test_support::with_service_context(|ctx| {
                e5_surfaces(
                    ctx,
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("service resource budget");
            assert_eq!(surfaces.len(), 1);
            assert_eq!(surfaces[0].uv_scale[0].get(), u_scale);
            assert_eq!(surfaces[0].uv_scale[1].get(), 0.5);
            assert_eq!(surfaces[0].reverses_native_chart(), side < 0.0);
        }
    }

    fn append_nurbs_axis(payload: &mut Vec<u8>, degree: u32) {
        payload.extend_from_slice(&degree.to_le_bytes());
        payload.extend_from_slice(&[0; 8]);
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.extend_from_slice(&[0; 4]);
        payload.extend_from_slice(&[0.0_f64.to_le_bytes(), 1.0_f64.to_le_bytes()].concat());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
    }

    /// The class-`0xd8` stream with the first station `row`.
    fn d8_stream_with_station(row: [f64; 10]) -> Vec<u8> {
        let mut bytes = crate::test_support::test_e5::e5_d8_rolling_ball_stream();
        let knots = [2.0_f64, 5.0].map(f64::to_le_bytes).concat();
        let first = bytes
            .windows(knots.len())
            .position(|window| window == knots)
            .expect("knot lane")
            + knots.len()
            + 8;
        for (index, value) in row.into_iter().enumerate() {
            bytes[first + index * 8..][..8].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn d8_station_with_radii_inside_the_slack_states_a_jet() {
        let bytes = d8_stream_with_station([
            2.0,
            0.0,
            0.0,
            0.0,
            2.000_000_01,
            0.0,
            0.0,
            0.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
        ]);
        let [jet] = &e5_rolling_ball_jets(&bytes)[..] else {
            panic!("one jet");
        };
        assert!(jet.definition().is_some());
        assert_point_close(
            jet.stations[0].site.second_limit.get(),
            Point3::new(0.0, 2.0, 0.0),
        );
    }

    #[test]
    fn d8_station_of_angle_zero_keeps_its_jet() {
        let rail = std::f64::consts::SQRT_2;
        let bytes = d8_stream_with_station([rail, rail, 0.0, rail, rail, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(e5_rolling_ball_jets(&bytes).len(), 1);
    }

    #[test]
    fn d8_station_of_angle_zero_with_short_chord_repairs_its_angle() {
        let y = 0.005_f64;
        let x = (4.0_f64 - y * y).sqrt();
        let bytes = d8_stream_with_station([2.0, 0.0, 0.0, x, y, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let [jet] = &e5_rolling_ball_jets(&bytes)[..] else {
            panic!("one jet repaired from short chord");
        };
        assert!(jet.stations[0].site.angle.get() > 0.0);
        assert_eq!(jet.chord_angles, 1);
    }

    fn nurbs_surface_payload(mode: u16) -> Vec<u8> {
        let mut payload = vec![0x80];
        append_nurbs_axis(&mut payload, 1);
        append_nurbs_axis(&mut payload, 1);
        payload.extend_from_slice(&mode.to_le_bytes());
        for point in [
            [0.0_f64, 0.0, 0.0],
            [0.0_f64, 1.0, 0.0],
            [1.0_f64, 0.0, 0.0],
            [1.0_f64, 1.0, 0.0],
        ] {
            for value in point {
                payload.extend_from_slice(&value.to_le_bytes());
            }
        }
        if mode == 1 {
            for weight in [1.0_f64, 1.0, 1.0, 1.0] {
                payload.extend_from_slice(&weight.to_le_bytes());
            }
        }
        for arc in [1_u16; 4] {
            payload.extend_from_slice(&arc.to_le_bytes());
        }
        for value in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.extend_from_slice(&[0; 76]);
        payload
    }

    #[test]
    fn e7_nurbs_surface_counts_arcs_from_the_stored_knot_index() {
        let payload = |first_arc: i32| {
            let mut payload = vec![0x80];
            for word in [1, 0, 0, 4, first_arc] {
                payload.extend_from_slice(&word.to_le_bytes());
            }
            for knot in [-1.0_f64, 0.0, 2.0, 3.0] {
                payload.extend_from_slice(&knot.to_le_bytes());
            }
            for multiplicity in [2_u32, 1, 1, 2] {
                payload.extend_from_slice(&multiplicity.to_le_bytes());
            }
            append_nurbs_axis(&mut payload, 1);
            payload.extend_from_slice(&0_u16.to_le_bytes());
            for (u, v) in [-1.0_f64, 0.0, 2.0, 3.0]
                .into_iter()
                .flat_map(|u| [(u, 0.0_f64), (u, 1.0)])
            {
                for value in [u, v, 0.0] {
                    payload.extend_from_slice(&value.to_le_bytes());
                }
            }
            for arc in [1_u16; 4] {
                payload.extend_from_slice(&arc.to_le_bytes());
            }
            for value in [0.0_f64, 2.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
            payload.extend_from_slice(&[0; 76]);
            payload
        };
        for (first_arc, admitted) in [(1, true), (0, false), (2, false), (3, false), (-1, false)] {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, &payload(first_arc));
            let surfaces = crate::test_support::with_service_context(|ctx| {
                e5_surfaces(
                    ctx,
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("decode the E5 surfaces");
            assert_eq!(surfaces.len(), usize::from(admitted), "{first_arc}");
            if let Some(surface) = surfaces.first() {
                let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
                    panic!("E7 surface was not NURBS");
                };
                assert_eq!(nurbs.u_knots().as_slice(), [-1.0, -1.0, 0.0, 2.0, 3.0, 3.0]);
            }
        }
    }

    #[test]
    fn e7_nurbs_surface_keeps_its_stored_poles_in_every_form() {
        let settled = nurbs_surface_payload(0);
        let read = |payload: &[u8]| {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, payload);
            let surfaces = crate::test_support::with_service_context(|ctx| {
                e5_surfaces(
                    ctx,
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("decode the E5 surfaces");
            <[_; 1]>::try_from(surfaces).expect("one E7 surface")
        };
        assert!(!read(&settled)[0].assumed_form);
        let tail = settled.len() - super::super::limit_program::SurfaceLimits::LEN;
        let with = |offset: usize, bytes: &[u8]| {
            let mut payload = settled.clone();
            payload[offset..offset + bytes.len()].copy_from_slice(bytes);
            payload
        };
        let mut counted = settled[..settled.len() - 6].to_vec();
        counted.extend_from_slice(&[1, 0, 0, 3, 0, 1, 1, 0]);
        for payload in [
            with(tail + 40, &2.0_f64.to_le_bytes()),
            with(tail + 72, &[1]),
            with(tail + 78, &0.5_f64.to_le_bytes()),
            with(tail + 142, &[2]),
            with(9, &[1]),
            settled[..settled.len() - 6].to_vec(),
            counted,
        ] {
            let [surface] = read(&payload);
            assert!(surface.assumed_form);
            let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
                panic!("E7 surface was not NURBS");
            };
            assert_eq!(nurbs.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(nurbs.poles().len(), 4);
        }
    }

    fn sphere_payload(radius: f64, flip_v: bool) -> Vec<u8> {
        let mut payload = vec![0x80];
        let mut push = |value: f64| payload.extend_from_slice(&value.to_le_bytes());
        for value in [1.0, 2.0, 3.0] {
            push(value);
        }
        let y = if flip_v { -radius } else { radius };
        for value in [radius, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, radius] {
            push(value);
        }
        push(radius);
        let azimuth = [0.0, std::f64::consts::PI];
        let latitude = [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2];
        for value in azimuth {
            push(value);
        }
        for value in latitude {
            push(value);
        }
        push(radius);
        push(radius * ((azimuth[0] + azimuth[1]) * 0.5 - std::f64::consts::PI));
        payload
    }

    #[test]
    fn e5_sphere_scales_its_chart_by_the_construction_radius() {
        use crate::layout::e5_sphere as sphere;
        let read = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut payload = sphere_payload(2.0, false);
            edit(&mut payload);
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xcb, 7, &payload);
            crate::test_support::with_service_context(|ctx| {
                e5_surfaces(
                    ctx,
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("service resource budget")
        };
        let offset = read(&|payload| {
            write_f64(payload, sphere::CONSTRUCTION_RADIUS, 4.0);
            write_f64(payload, sphere::CHART_ORIGIN, -2.0 * std::f64::consts::PI);
        });
        let [offset] = offset.as_slice() else {
            panic!("one sphere")
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(surface)) = &offset.geometry
        else {
            panic!("sphere carrier")
        };
        assert_eq!(surface.radius().get(), 2.0);
        assert_eq!(
            offset.uv_scale.map(cadmpeg_ir::scalar::FiniteReal::get),
            [0.25; 2]
        );
        assert!(read(&|payload| {
            write_f64(payload, sphere::LATITUDE, -2.0);
            write_f64(payload, sphere::LATITUDE + 8, 2.0);
        })
        .is_empty());
    }

    #[test]
    fn e5_sphere_reads_a_right_handed_radius_scaled_chart() {
        let payload = sphere_payload(2.0, false);
        assert_eq!(payload.len(), 153);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xcb, 7, &payload);
        let surfaces = crate::test_support::with_service_context(|ctx| {
            e5_surfaces(
                ctx,
                &bytes,
                &|at| at,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget");
        assert_eq!(surfaces.len(), 1);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) = &surfaces[0].geometry
        else {
            panic!("sphere carrier");
        };
        assert_eq!(sphere.center().z, 3.0);
        assert_eq!(sphere.radius().get(), 2.0);
        assert_eq!(surfaces[0].uv_scale[0].get(), 0.5);
        assert_eq!(surfaces[0].uv_scale[1].get(), 0.5);
        for (length, admitted) in [(145, true), (144, false), (152, false)] {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xcb, 7, &payload[..length]);
            let short = crate::test_support::with_service_context(|ctx| {
                e5_surfaces(
                    ctx,
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("service resource budget");
            assert_eq!(short.len(), usize::from(admitted));
            if let Some(short) = short.first() {
                assert_eq!(short.geometry, surfaces[0].geometry);
            }
        }
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xcb, 7, &sphere_payload(2.0, true));
        assert!(crate::test_support::with_service_context(|ctx| {
            e5_surfaces(
                ctx,
                &bytes,
                &|at| at,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget")
        .is_empty());
    }
}
