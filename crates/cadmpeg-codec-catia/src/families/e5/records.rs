// SPDX-License-Identifier: Apache-2.0
//! E5 storage-variant record decoders.
//!
//! Decodes E5 `05 08 01` vertex rosters, inline `0xc9` circle carriers,
//! class-`0xc8` planes, `0xff` edge-use records, and the direct surface
//! carriers. [`super::sweeps`] reads the swept carriers.

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;

use crate::families::a5a8::records::rolling_ball_jet_derivative;
use crate::layout::e5_rolling_ball_tail as d8_tail;
use crate::math::distance;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::RollingBallJetSite;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveAngle, PositiveLength, PositiveReal};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use crate::families::e5::graph::Sign;
use crate::wire::bytes::{f64_le, f64_point, f64_vector, read_f64_array};
use crate::wire::records::scan_vertex_records;

/// A directly decoded E5 circle carrier.
#[derive(Debug, Clone)]
pub(in crate::families::e5) struct E5Circle {
    /// Offset of the `e5 0d 03` record in the source buffer.
    pub(super) pos: usize,
    /// The complete circle carrier.
    pub(super) geometry: CurveGeometry,
}

/// A class-`0xc8` plane carrier.
#[derive(Debug, Clone)]
pub(in crate::families::e5) struct E5Plane {
    /// Offset of the framed record.
    pub(super) pos: usize,
    /// Stream-assigned record identifier.
    pub(super) record_id: u32,
    /// Stored plane origin.
    pub(super) origin: FinitePoint3,
    /// Stored in-plane axes.
    pub(super) axes: (UnitVector3, UnitVector3),
    /// Natural U-coordinate bounds.
    #[cfg(test)]
    pub(super) u_range: [f64; 2],
    /// Natural V-coordinate bounds.
    #[cfg(test)]
    pub(super) v_range: [f64; 2],
}

/// Payload byte `0` of a class-`0xc8` plane.
const E5_PLANE_PREFIX: u8 = 0x80;
/// Payload offset of the axis zero-mask.
const E5_PLANE_MASK: usize = 25;
/// Dot-product tolerance for a stored unit axis pair.
const E5_PLANE_AXIS_TOLERANCE: f64 = 1.0e-9;

/// Read `ux,uy,uz,vx,vy,vz` from a class-`0xc8` payload.
///
/// A set mask bit elides a zero component. The 121-byte payload has no mask
/// and stores every component. The two markers after the axes are exactly `1.0`.
pub(in crate::families) fn stored_plane_axes(payload: &[u8]) -> Option<(UnitVector3, UnitVector3)> {
    if payload.first() != Some(&E5_PLANE_PREFIX) || payload.len() < 48 {
        return None;
    }
    let mut axes = [0.0; 6];
    if payload.len() == 121 {
        for (index, slot) in axes.iter_mut().enumerate() {
            *slot = f64_le(payload, E5_PLANE_MASK + 8 * index)?.get();
        }
    } else {
        let mask = *payload.get(E5_PLANE_MASK)?;
        if mask & 0xc0 != 0 {
            return None;
        }
        let stored = 6usize.checked_sub(usize::try_from(mask.count_ones()).ok()?)?;
        if payload.len() != 74 + 8 * stored {
            return None;
        }
        let mut offset = E5_PLANE_MASK + 1;
        for (bit, component) in axes.iter_mut().enumerate() {
            if mask & (1u8 << bit) == 0 {
                *component = f64_le(payload, offset)?.get();
                offset += 8;
            }
        }
        if offset != payload.len() - 48 {
            return None;
        }
    }
    let marker_at = payload.len() - 48;
    let markers = [
        f64_le(payload, marker_at)?.get(),
        f64_le(payload, marker_at + 8)?.get(),
    ];
    if markers != [1.0, 1.0] {
        return None;
    }
    let u_axis = UnitVector3::new(Vector3::new(axes[0], axes[1], axes[2]))?;
    let v_axis = UnitVector3::new(Vector3::new(axes[3], axes[4], axes[5]))?;
    (u_axis.as_raw().dot(*v_axis.as_raw()).abs() <= E5_PLANE_AXIS_TOLERANCE)
        .then_some((u_axis, v_axis))
}

impl E5Plane {
    /// The face carrier, whose chart is the stored frame.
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

/// The construction of a procedural carrier.
#[derive(Debug, Clone)]
pub(in crate::families) struct E5Procedure {
    /// The neutral construction.
    pub(super) definition: ProceduralSurfaceDefinition,
    /// The model-space curve that a swept construction names.
    pub(super) directrix: Option<(CurveId, CurveGeometry)>,
    /// The base surface of an `Offset` definition, with its identity when the
    /// stream does not emit it as its own surface record.
    pub(super) offset_base: Option<(Option<cadmpeg_ir::ids::SurfaceId>, Box<E5Surface>)>,
}

/// A decoded E5 surface carrier.
#[derive(Debug, Clone)]
pub(in crate::families) struct E5Surface {
    /// Offset of the `e5 0d 03` record in the source buffer.
    pub(super) pos: usize,
    /// Persistent E5 record id.
    pub(in crate::families) record_id: u32,
    /// The complete analytic surface carrier.
    pub(in crate::families) geometry: SurfaceGeometry,
    /// Component-wise scale from native E5 UV coordinates to neutral UV.
    pub(super) uv_scale: [FiniteReal; 2],
    /// The construction of a rolling-ball, extrusion, or revolution carrier.
    pub(super) procedure: Option<E5Procedure>,
    /// A class-`0xe7` record in a stored form with an unsettled reading. The
    /// settled form has zero axis words, the identity parameterization, and
    /// two zero extrapolation descriptors.
    pub(in crate::families) assumed_form: bool,
}

impl E5Surface {
    /// Neutral coordinates of a point or a vector of the native chart. The
    /// native chart of a revolution states the profile parameter first, and
    /// the neutral one states the angle first.
    pub(super) fn neutral_uv(&self, [u, v]: [f64; 2]) -> Point2 {
        let u = u * self.uv_scale[0].get();
        let v = v * self.uv_scale[1].get();
        if self.procedure.as_ref().is_some_and(|procedure| {
            matches!(
                procedure.definition,
                ProceduralSurfaceDefinition::AxisRevolution(_)
            )
        }) {
            Point2::new(v, u)
        } else {
            Point2::new(u, v)
        }
    }

    /// Whether [`Self::neutral_uv`] reverses the orientation of the chart.
    pub(super) fn reverses_native_chart(&self) -> bool {
        let exchanged = self.procedure.as_ref().is_some_and(|procedure| {
            matches!(
                procedure.definition,
                ProceduralSurfaceDefinition::AxisRevolution(_)
            )
        });
        exchanged
            ^ self
                .uv_scale
                .iter()
                .fold(false, |odd, scale| odd ^ (scale.get() < 0.0))
    }

    /// The surface of a face whose carrier has no reading.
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
    /// Offset of the framed record.
    pub(super) pos: usize,
    /// Persistent E5 record id.
    pub(in crate::families) record_id: u32,
    /// Knots, multiplicities, and complete derivative channels in native order.
    stations: Vec<
        cadmpeg_ir::geometry::blends::RollingBallJetStation<
            FiniteReal,
            FiniteVector3,
            FinitePoint3,
        >,
    >,
    /// Native surface-sense flag retained without reinterpretation.
    pub(in crate::families) sense: Sign,
    /// Section parameter at the second limiting point.
    radius: PositiveReal,
    /// Whether the maximal section limits are wider than the current ones, or
    /// the knots are wider than the current spine range.
    pub(in crate::families) assumed_limits: bool,
}

impl E5RollingBallJet {
    /// Degree of every scalar jet channel.
    const DEGREE: u32 = 5;

    /// Convert the admitted carrier payload to the exact neutral jet form.
    pub(in crate::families) fn definition(&self) -> Option<ProceduralSurfaceDefinition> {
        let stations = self.stations.clone();
        cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(Self::DEGREE, stations)
            .ok()
            .map(ProceduralSurfaceDefinition::RollingBallJet)
    }

    /// The face carrier with the construction identity `construction`. The
    /// native section parameter runs from zero to the radius.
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
    /// Offset of the framed record.
    pos: usize,
    /// Persistent E5 record id.
    pub(in crate::families) record_id: u32,
    /// Five references in serialized order.
    references: [u32; 5],
    /// Tail kind word.
    kind: u16,
}

impl E5SurfaceWrapper {
    /// The first reference, which names the wrapped geometric carrier.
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
    /// The record id and the payload.
    pub(in crate::families) fn read<'a>(&self, data: &'a [u8]) -> Option<(u32, &'a [u8])> {
        Some((
            View::u32_le_at(data, self.pos + 9)?,
            data.get(self.pos + 13..self.end())?,
        ))
    }

    fn end(&self) -> usize {
        self.pos + self.size + 13
    }
}

/// The E5 record-family token from the layout table.
///
/// The container scanner finds E5 records with
/// [`crate::container::E5_MARKER`]. The two constants state the same three
/// bytes; the assertion below fails the build if they diverge.
const MARKER: &[u8; 3] = &crate::layout::token::E5_RECORD_FAMILY;

const _: () = assert!(
    MARKER[0] == crate::container::E5_MARKER[0]
        && MARKER[1] == crate::container::E5_MARKER[1]
        && MARKER[2] == crate::container::E5_MARKER[2],
    "the E5 layout token and the container E5 marker must state the same bytes"
);

const E5_D8_ARC_TOLERANCE: f64 = 1e-8;
const E5_D8_RADIUS_TOLERANCE: f64 = 1e-8;
const SPHERE_CHART_RELATIVE: f64 = 1e-8;

pub(super) fn e5_records(data: &[u8]) -> impl Iterator<Item = E5Record> + '_ {
    crate::container::all_e5_record_spans(data).filter_map(|range| e5_record(data, range.start))
}

/// The records of the model and the template records of `data`.
pub(in crate::families) fn e5_frames(data: &[u8]) -> impl Iterator<Item = E5Record> + '_ {
    crate::container::all_e5_frame_spans(data).filter_map(|range| e5_record(data, range.start))
}

fn e5_record(data: &[u8], pos: usize) -> Option<E5Record> {
    Some(E5Record {
        pos,
        class: *data.get(pos + 3)?,
        size: View::u16_le_at(data, pos + 5).map(usize::from)?,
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
        for vertex in scan_vertex_records(&data[region_start..record.pos]) {
            vertices.push(vertex);
        }
        region_start = record.end();
    }
    for vertex in scan_vertex_records(&data[region_start..]) {
        vertices.push(vertex);
    }
    if vertices.len() != vertex_count {
        return Vec::new();
    }
    vertices
}

/// Walk an E5 record stream and decode its inline `0xc9` circle carriers.
/// Record strides are derived from the little-endian size field at `+5`.
pub(super) fn e5_circles(data: &[u8]) -> Vec<E5Circle> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        let pos = record.pos;
        if record.class == 0xc9 && record.size >= 81 {
            let origin = f64_point(data, pos + 14);
            let frame_u = f64_vector(data, pos + 38);
            let frame_v = f64_vector(data, pos + 62);
            let radius = f64_le(data, pos + 86);
            if let (Some(origin), Some(frame_u), Some(frame_v), Some(radius)) =
                (origin, frame_u, frame_v, radius)
            {
                let (frame_u, frame_v) = (frame_u.get(), frame_v.get());
                if let Some(radius) = PositiveLength::new(radius.get()) {
                    if let Some(axis) = UnitVector3::normalized(frame_u.cross(frame_v)) {
                        let reference = UnitVector3::normalized(frame_u).or_else(|| {
                            UnitVector3::new(cadmpeg_ir::geometry::derive_reference_direction(
                                *axis.as_raw(),
                            ))
                        });
                        let Some(frame) = reference
                            .and_then(|reference| OrthonormalFrame3::from_units(axis, reference))
                        else {
                            continue;
                        };
                        let payload =
                            cadmpeg_ir::geometry::analytic::CircleCurve::new(origin, frame, radius);
                        out.push(E5Circle {
                            pos,
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(payload)),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Decode the origin, natural bounds, and stored axes of E5 class-`0xc8`
/// planes. A record without a stored unit orthogonal frame is not a plane.
pub(super) fn e5_planes(data: &[u8]) -> Vec<E5Plane> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        let pos = record.pos;
        let unmasked = record.size == 121;
        let masked_span = (74..=122).contains(&record.size) && (record.size - 74) % 8 == 0;
        if record.class != 0xc8 || (!unmasked && !masked_span) {
            continue;
        }
        let Some(origin) = f64_point(data, pos + 14) else {
            continue;
        };
        let Some(payload) = data.get(pos + 13..record.end()) else {
            continue;
        };
        let lane_finite = if unmasked {
            (0..15).all(|index| f64_le(payload, 1 + 8 * index).is_some())
        } else {
            let scalar_count = (record.size - 58) / 8;
            (0..scalar_count).all(|index| f64_le(data, pos + 39 + 8 * index).is_some())
        };
        if read_f64_array::<4>(data, record.end() - 32).is_none() || !lane_finite {
            continue;
        }
        let Some(axes) = stored_plane_axes(payload) else {
            continue;
        };
        #[cfg(test)]
        let Some(bounds) = read_f64_array::<4>(data, record.end() - 32) else {
            continue;
        };
        out.push(E5Plane {
            pos,
            record_id: View::u32_le_at(data, pos + 9).unwrap_or(0),
            origin,
            axes,
            #[cfg(test)]
            u_range: [bounds[0].get(), bounds[1].get()],
            #[cfg(test)]
            v_range: [bounds[2].get(), bounds[3].get()],
        });
    }
    out
}

/// Decode complete E5 `0xff` edges.
pub(super) fn e5_edges(data: &[u8]) -> Vec<E5Edge> {
    let mut out = Vec::new();
    for record in e5_records(data).filter(|record| record.class == 0xff) {
        if let Some(edge) = super::graph::parse_edge(&data[record.pos + 13..record.end()]) {
            out.push(edge);
        }
    }
    out
}

/// Decode E5 cylinder (`0xc9`), cone (`0xca`), sphere (`0xcb`), torus
/// (`0xcc`), and NURBS (`0xe7`) surface records. `file_offset` maps a position
/// of `data` to the source file.
pub(in crate::families) fn e5_surfaces(
    data: &[u8],
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<E5Surface>, CodecError> {
    let mut out = Vec::new();
    for record in e5_records(data) {
        let pos = record.pos;
        let mut assumed_form = false;
        let decoded = match record.class {
            0xc9 => e5_cylinder(data, pos).and_then(|(geometry, radius)| {
                let mark = e5_cylinder_angle_mark(data, record)?;
                Some((
                    geometry,
                    [FiniteReal::new(mark.get() / radius.get())?, FiniteReal::ONE],
                ))
            }),
            0xca => e5_cone(data, pos).and_then(|(geometry, half_angle)| {
                let left_handed = e5_cone_chart_left_handed(data, pos)?;
                let chart = crate::layout::e5_cone_payload::U_SCALE;
                let u_scale = f64_le(data, pos + 13 + chart)?.get();
                let v_scale =
                    f64_le(data, pos + 13 + crate::layout::e5_cone_payload::V_SCALE)?.get();
                if u_scale == 0.0 || v_scale == 0.0 {
                    return None;
                }
                let u_neutral = if left_handed {
                    -1.0 / u_scale
                } else {
                    1.0 / u_scale
                };
                Some((
                    geometry,
                    [
                        FiniteReal::new(u_neutral)?,
                        FiniteReal::new(half_angle.get().cos() / v_scale)?,
                    ],
                ))
            }),
            0xcb => e5_sphere(data, record),
            0xcc => e5_torus(data, pos).and_then(|(geometry, major_radius, minor_radius)| {
                let [major, minor] = e5_torus_chart_radii(data, record)
                    .unwrap_or([major_radius, minor_radius].map(PositiveLength::get));
                let turn = if e5_torus_chart_left_handed(data, record) == Some(true) {
                    -1.0
                } else {
                    1.0
                };
                Some((
                    geometry,
                    [
                        FiniteReal::new(turn / major)?,
                        FiniteReal::new(1.0 / minor)?,
                    ],
                ))
            }),
            0xe7 => {
                e5_nurbs_surface(data, record, file_offset, refusal)?.map(|(geometry, assumed)| {
                    assumed_form = assumed;
                    (geometry, [FiniteReal::ONE, FiniteReal::ONE])
                })
            }
            _ => None,
        };
        if let Some((geometry, uv_scale)) = decoded {
            out.push(E5Surface {
                pos,
                record_id: View::u32_le_at(data, pos + 9).unwrap_or(0),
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

/// `offset` is the distance from the section that the tail radius measures to
/// the stored limiting points.
fn parse_e5_rolling_ball_jet(
    data: &[u8],
    record: E5Record,
    offset: f64,
) -> Option<E5RollingBallJet> {
    let (mut view, station_count) = (|| {
        let mut view =
            View::over_retained(data).child(record.pos.checked_add(13)?, record.end())?;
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
    // Knots, multiplicities, three channel lanes, sites, and stations each
    // contain one item per declared station.
    let station_count_u64 = u64_from_index(station_count);
    let mut knots = Vec::new();
    let mut multiplicities = Vec::new();
    let mut positions = Vec::new();
    let mut first_derivatives = Vec::new();
    let mut second_derivatives = Vec::new();
    let mut sites = Vec::new();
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
        // `station_count < 2` is refused above, so the interior station count is
        // the exact difference. The checked subtraction refuses a stated count this
        // record cannot span instead of saturating it to an empty interior, which
        // would admit any interior multiplicity.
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
        for ((position, first), second) in positions
            .into_iter()
            .zip(first_derivatives)
            .zip(second_derivatives)
        {
            let first_limit = FinitePoint3::from_coordinates(position[0], position[1], position[2]);
            let second_limit =
                FinitePoint3::from_coordinates(position[3], position[4], position[5]);
            let center = FinitePoint3::from_coordinates(position[6], position[7], position[8]);
            let radius = distance(center.get(), first_limit.get());
            let second_radius = distance(center.get(), second_limit.get());
            let expected_angle = if radius > 0.0 && second_radius > 0.0 {
                first_limit
                    .get()
                    .vector_from(center.get())
                    .scale(1.0 / radius)
                    .dot(
                        second_limit
                            .get()
                            .vector_from(center.get())
                            .scale(1.0 / second_radius),
                    )
                    .clamp(-1.0, 1.0)
                    .acos()
            } else {
                f64::NAN
            };
            sites.push((
                first_limit,
                second_limit,
                center,
                radius,
                second_radius,
                expected_angle,
                position[9],
                first,
                second,
            ));
        }
        if sites.iter().any(
            |(
                _first_limit,
                _second_limit,
                _center,
                radius,
                second_radius,
                expected_angle,
                stored_angle,
                _first,
                _second,
            )| {
                !radius.is_finite()
                    || *radius <= 0.0
                    || !second_radius.is_finite()
                    || !relative_close(*radius, *second_radius, E5_D8_RADIUS_TOLERANCE)
                    || !expected_angle.is_finite()
                    || (stored_angle.get() - expected_angle).abs() > E5_D8_ARC_TOLERANCE
                    || !relative_close(*radius, section_radius, E5_D8_RADIUS_TOLERANCE)
            },
        ) {
            return None;
        }
        for (
            first_limit,
            second_limit,
            center,
            _radius,
            _second_radius,
            _expected_angle,
            angle,
            first,
            second,
        ) in sites
        {
            let site = RollingBallJetSite {
                first_limit,
                second_limit,
                center,
                angle,
                first_derivative: rolling_ball_jet_derivative(first),
                second_derivative: rolling_ball_jet_derivative(second),
            };
            let index = stations.len();
            stations.push(cadmpeg_ir::geometry::blends::RollingBallJetStation {
                knot: *knots.get(index)?,
                multiplicity: *multiplicities.get(index)?,
                site,
            });
        }
        Some(E5RollingBallJet {
            pos: record.pos,
            record_id: View::u32_le_at(data, record.pos + 9)?,
            stations,
            sense,
            radius: PositiveReal::new(radius)?,
            assumed_limits: widest[0] < -slack
                || widest[1] > radius + slack
                || [parameter_min, parameter_max] != spine,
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
        let payload = &data[record.pos + 13..record.end()];
        let Some(parsed) = super::graph::parse_e5_fillet_wrapper(payload) else {
            continue;
        };
        out.push(E5SurfaceWrapper {
            pos: record.pos,
            record_id: View::u32_le_at(data, record.pos + 9).unwrap_or(0),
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
    data: &[u8],
    record: E5Record,
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(SurfaceGeometry, bool)>, CodecError> {
    let Some(mut view) = View::over_retained(data).child(record.pos + 13, record.end()) else {
        return Ok(None);
    };
    if view.u8() != Some(0x80) {
        return Ok(None);
    }
    let (Some(u), Some(v)) = (read_nurbs_axis(&mut view), read_nurbs_axis(&mut view)) else {
        return Ok(None);
    };
    let Some((u_expanded_knots, u_count)) =
        expand_nurbs_axis(u.degree, &u.knots, &u.multiplicities, record.size)
    else {
        return Ok(None);
    };
    let Some((v_expanded_knots, v_count)) =
        expand_nurbs_axis(v.degree, &v.knots, &v.multiplicities, record.size)
    else {
        return Ok(None);
    };
    let Some(mode) = view.u16_le() else {
        return Ok(None);
    };
    if !matches!(mode, 0 | 1) {
        return Ok(None);
    }
    let Some(control_count) = u_count.checked_mul(v_count) else {
        return Ok(None);
    };
    let control_count_u64 = u64_from_index(control_count);
    let point_bytes = if mode == 1 { 32 } else { 24 };
    if view.counted(control_count_u64, point_bytes).is_none() {
        return Ok(None);
    }

    let mut control_points = Vec::new();

    for _ in 0..control_count {
        let Some(point) = (|| Some(Point3::new(view.f64_le()?, view.f64_le()?, view.f64_le()?)))()
        else {
            return Ok(None);
        };
        control_points.push(point);
    }
    let weights = if mode == 1 {
        let mut weights = Vec::new();

        for _ in 0..control_count {
            let Some(weight) = view.f64_le() else {
                return Ok(None);
            };
            weights.push(weight);
        }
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
    let Some(bytes) = data.get(record.pos..record.end()) else {
        return Ok(None);
    };
    let frame = crate::nurbs::SourceFrame {
        kind: E5_NURBS_SURFACE_PART,
        offset: file_offset(record.pos),
        bytes,
    };
    let lanes = crate::nurbs::finite_poles("e5 surface poles", control_points).and_then(|poles| {
        let weights = weights
            .map(|weights| crate::nurbs::usable_weights("e5 surface weights", weights))
            .transpose()?;
        Ok((poles, weights))
    });
    let (control_points, weights) = match lanes {
        Ok(lanes) => lanes,
        Err(error) => {
            return Ok(crate::nurbs::give_up_refused::<(SurfaceGeometry, bool)>(
                Err(error),
                refusal,
                format_args!("e5 NURBS surface record at byte {}", record.pos),
                frame,
            ))
        }
    };
    let u_knots = u_expanded_knots;
    let v_knots = v_expanded_knots;
    let mut point_rows = Vec::new();
    for row in control_points.chunks(v_count) {
        let copied = row.to_vec();
        point_rows.push(copied);
    }
    let weight_rows = if let Some(weights) = weights {
        let mut rows = Vec::new();
        for row in weights.chunks(v_count) {
            let copied = row.to_vec();
            rows.push(copied);
        }
        Some(rows)
    } else {
        None
    };
    let poles = if let Some(weight_rows) = weight_rows {
        let mut rows = Vec::new();
        for (points, weights) in point_rows.into_iter().zip(weight_rows) {
            let mut row = Vec::new();

            row.extend(points.into_iter().zip(weights).map(|(point, weight)| {
                cadmpeg_ir::geometry::nurbs::WeightedPole3 { point, weight }
            }));
            rows.push(row);
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Rational { rows }
    } else {
        cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Polynomial { rows: point_rows }
    };
    Ok(crate::nurbs::give_up_refused(
        NurbsSurface::new(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                u.degree,
                cadmpeg_ir::geometry::nurbs::KnotVector::new(u_knots)
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                v.degree,
                cadmpeg_ir::geometry::nurbs::KnotVector::new(v_knots)
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                false,
            ),
            poles,
            false,
        ),
        refusal,
        format_args!("e5 NURBS surface record at byte {}", record.pos),
        frame,
    )
    .map(|surface| {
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

/// One stored axis of a NURBS surface or of a curve in model space.
pub(super) struct NurbsAxis {
    pub(super) degree: u32,
    /// The third word, `0` or `1`.
    pub(super) word: u32,
    first_arc: i32,
    pub(super) knots: Vec<f64>,
    pub(super) multiplicities: Vec<u32>,
}

pub(super) fn read_nurbs_axis(view: &mut View<'_>) -> Option<NurbsAxis> {
    let (degree, zero, word, knot_count, first_arc) = (|| {
        Some((
            view.u32_le()?,
            view.u32_le()?,
            view.u32_le()?,
            usize::try_from(view.u32_le()?).ok()?,
            view.i32_le()?,
        ))
    })()?;
    if degree == 0 || zero != 0 || word > 1 || knot_count == 0 {
        return None;
    }
    let knot_count_u64 = u64_from_index(knot_count);
    view.counted(knot_count_u64, 12)?;

    let mut knots = Vec::new();

    for _ in 0..knot_count {
        let knot = view.f64_le()?;
        knots.push(knot);
    }

    let mut multiplicities = Vec::new();

    for _ in 0..knot_count {
        let multiplicity = view.u32_le()?;
        multiplicities.push(multiplicity);
    }
    Some(NurbsAxis {
        degree,
        word,
        first_arc,
        knots,
        multiplicities,
    })
}

pub(super) fn expand_nurbs_axis(
    degree: u32,
    knots: &[f64],
    multiplicities: &[u32],
    payload_size: usize,
) -> Option<(Vec<f64>, usize)> {
    if knots.len() != multiplicities.len()
        || knots.iter().any(|knot| !knot.is_finite())
        || knots.windows(2).any(|pair| pair[0] >= pair[1])
        || multiplicities.contains(&0)
    {
        return None;
    }
    let total = multiplicities
        .iter()
        .try_fold(0usize, |total, multiplicity| {
            total.checked_add(usize::try_from(*multiplicity).ok()?)
        })?;
    if total > payload_size {
        return None;
    }
    let (degree, control_count) = usize::try_from(degree)
        .ok()
        .and_then(|degree| Some((degree, total.checked_sub(degree.checked_add(1)?)?)))?;
    if control_count <= degree || knots.first() >= knots.last() {
        return None;
    }

    let mut expanded = Vec::new();

    for (knot, multiplicity) in knots.iter().zip(multiplicities) {
        let Ok(count) = usize::try_from(*multiplicity) else {
            return None;
        };
        expanded.extend(std::iter::repeat_with(|| *knot).take(count));
    }
    (expanded.len() == total).then_some((expanded, control_count))
}

fn radius_scaled_right_handed(
    axis_u: [f64; 3],
    axis_v: [f64; 3],
    axis_w: [f64; 3],
    radius: f64,
) -> bool {
    let length = |row: [f64; 3]| (row[0] * row[0] + row[1] * row[1] + row[2] * row[2]).sqrt();
    if !relative_close(length(axis_u), radius, SPHERE_CHART_RELATIVE)
        || !relative_close(length(axis_v), radius, SPHERE_CHART_RELATIVE)
        || !relative_close(length(axis_w), radius, SPHERE_CHART_RELATIVE)
    {
        return false;
    }
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    let squared = radius * radius;
    if dot(axis_u, axis_v).abs() > SPHERE_CHART_RELATIVE * squared
        || dot(axis_v, axis_w).abs() > SPHERE_CHART_RELATIVE * squared
        || dot(axis_w, axis_u).abs() > SPHERE_CHART_RELATIVE * squared
    {
        return false;
    }
    let cross = [
        axis_u[1] * axis_v[2] - axis_u[2] * axis_v[1],
        axis_u[2] * axis_v[0] - axis_u[0] * axis_v[2],
        axis_u[0] * axis_v[1] - axis_u[1] * axis_v[0],
    ];
    let expected = [axis_w[0] * radius, axis_w[1] * radius, axis_w[2] * radius];
    relative_close(cross[0], expected[0], SPHERE_CHART_RELATIVE)
        && relative_close(cross[1], expected[1], SPHERE_CHART_RELATIVE)
        && relative_close(cross[2], expected[2], SPHERE_CHART_RELATIVE)
}

fn e5_sphere(data: &[u8], record: E5Record) -> Option<(SurfaceGeometry, [FiniteReal; 2])> {
    use crate::layout::e5_sphere as sphere;
    // The shorter record ends before the chart origin.
    if record.size != sphere::LEN && record.size != sphere::CHART_ORIGIN {
        return None;
    }
    let payload = data.get(record.pos + 13..record.end())?;
    if payload.get(sphere::LEAD) != Some(&sphere::LEAD_VALUE) {
        return None;
    }
    let center = read_f64_array::<3>(payload, sphere::CENTER)?;
    let axis_u = read_f64_array::<3>(payload, sphere::AXIS_U)?;
    let axis_v = read_f64_array::<3>(payload, sphere::AXIS_V)?;
    let axis_w = read_f64_array::<3>(payload, sphere::AXIS_W)?;
    let radius = read_f64_array::<1>(payload, sphere::RADIUS)?[0].get();
    let azimuth = read_f64_array::<2>(payload, sphere::AZIMUTH)?;
    let latitude = read_f64_array::<2>(payload, sphere::LATITUDE)?;
    let construction = read_f64_array::<1>(payload, sphere::CONSTRUCTION_RADIUS)?[0].get();
    let radius_len = PositiveLength::new(radius)?;
    let axis = |row: [FiniteReal; 3]| [row[0].get(), row[1].get(), row[2].get()];
    let axis_u = axis(axis_u);
    let axis_v = axis(axis_v);
    let axis_w = axis(axis_w);
    if !radius_scaled_right_handed(axis_u, axis_v, axis_w, radius) {
        return None;
    }
    let azimuth = [azimuth[0].get(), azimuth[1].get()];
    let latitude = [latitude[0].get(), latitude[1].get()];
    if !(azimuth[0] < azimuth[1] && latitude[0] < latitude[1]) {
        return None;
    }
    if !relative_close(construction, radius, SPHERE_CHART_RELATIVE) {
        return None;
    }
    if record.size == sphere::LEN {
        let chart_origin = f64_le(payload, sphere::CHART_ORIGIN)?.get();
        let chart = radius * ((azimuth[0] + azimuth[1]) * 0.5 - std::f64::consts::PI);
        if !relative_close(chart_origin, chart, SPHERE_CHART_RELATIVE) {
            return None;
        }
    }
    let pole = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
        axis_w[0], axis_w[1], axis_w[2],
    ))?;
    let reference = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(
        axis_u[0], axis_u[1], axis_u[2],
    ))?;
    let frame = OrthonormalFrame3::from_units(pole, reference)?;
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::new(
            FinitePoint3::from_coordinates(center[0], center[1], center[2]),
            frame,
            cadmpeg_ir::scalar::NonZeroLength::from(radius_len),
        ),
    ));
    let scale = FiniteReal::new(1.0 / radius)?;
    Some((geometry, [scale, scale]))
}

/// The axis about which `frame_u` turns toward `frame_v`, when the three
/// stored rows are unit and orthogonal.
pub(super) fn turn_axis(frame_u: Vector3, frame_v: Vector3, axis: Vector3) -> Option<UnitVector3> {
    let turn = UnitVector3::new(frame_u.cross(frame_v))?;
    let admitted = UnitVector3::new(frame_u).is_some()
        && UnitVector3::new(frame_v).is_some()
        && frame_u.dot(frame_v).abs() <= E5_PLANE_AXIS_TOLERANCE
        && turn.as_raw().dot(axis).abs() >= 1.0 - E5_PLANE_AXIS_TOLERANCE;
    admitted.then_some(turn)
}

fn orthogonal_unit_rows(frame_u: [FiniteReal; 3], frame_v: [FiniteReal; 3]) -> bool {
    let row = |values: [FiniteReal; 3]| [values[0].get(), values[1].get(), values[2].get()];
    let frame_u = row(frame_u);
    let frame_v = row(frame_v);
    let length = |row: [f64; 3]| (row[0] * row[0] + row[1] * row[1] + row[2] * row[2]).sqrt();
    let dot = frame_u[0] * frame_v[0] + frame_u[1] * frame_v[1] + frame_u[2] * frame_v[2];
    (length(frame_u) - 1.0).abs() <= E5_PLANE_AXIS_TOLERANCE
        && (length(frame_v) - 1.0).abs() <= E5_PLANE_AXIS_TOLERANCE
        && dot.abs() <= E5_PLANE_AXIS_TOLERANCE
}

/// A 129-byte chart, or the same chart followed by one scalar that is not
/// part of the cylinder (137 bytes). Another length has no chart, and the
/// prefix read still applies.
fn e5_cylinder_chart_admits(data: &[u8], pos: usize) -> bool {
    use crate::layout::e5_cylinder_payload as chart;
    let Some(size) = View::u16_le_at(data, pos + 5).map(usize::from) else {
        return true;
    };
    if size != chart::LEN && size != chart::LEN + 8 {
        return true;
    }
    let Some(payload) = data.get(pos + 13..pos + 13 + size) else {
        return false;
    };
    e5_cylinder_payload_admits(payload)
}

/// A 129-byte or 137-byte cylinder payload with orthogonal unit frames and
/// strictly increasing UV ranges.
pub(super) fn e5_cylinder_payload_admits(payload: &[u8]) -> bool {
    use crate::layout::e5_cylinder_payload as chart;
    if payload.len() != chart::LEN && payload.len() != chart::LEN + 8 {
        return false;
    }
    if payload.get(chart::LEAD) != Some(&chart::LEAD_VALUE) {
        return false;
    }
    let (Some(frame_u), Some(frame_v)) = (
        read_f64_array::<3>(payload, chart::FRAME_U),
        read_f64_array::<3>(payload, chart::FRAME_V),
    ) else {
        return false;
    };
    let (Some(u_range), Some(v_range), Some(radius)) = (
        read_f64_array::<2>(payload, chart::U_RANGE),
        read_f64_array::<2>(payload, chart::V_RANGE),
        read_f64_array::<1>(payload, chart::RADIUS),
    ) else {
        return false;
    };
    read_f64_array::<3>(payload, chart::ORIGIN).is_some()
        && read_f64_array::<1>(payload, chart::MARK_U).is_some()
        && read_f64_array::<1>(payload, chart::MARK_V).is_some()
        && orthogonal_unit_rows(frame_u, frame_v)
        && radius[0].get().is_finite()
        && radius[0].get() > 0.0
        && u_range[0].get() < u_range[1].get()
        && v_range[0].get() < v_range[1].get()
}

fn e5_cylinder(data: &[u8], pos: usize) -> Option<(SurfaceGeometry, PositiveLength)> {
    use crate::layout::e5_cylinder_payload as chart;
    if !e5_cylinder_chart_admits(data, pos) {
        return None;
    }
    let mut c = crate::wire::cursor::Cursor::new_at(data, pos + 13 + chart::ORIGIN)?;
    let origin = c.point3()?;
    let (geometry, radius) = crate::analytic::cylinder_uvr(&mut c, origin)?;
    Some((geometry, radius))
}

/// Radians of the azimuth for one radius of native U. A payload of another
/// length stores no chart, and its U is the arc length.
fn e5_cylinder_angle_mark(data: &[u8], record: E5Record) -> Option<PositiveReal> {
    use crate::layout::e5_cylinder_payload as chart;
    if record.size != chart::LEN && record.size != chart::LEN + 8 {
        return Some(PositiveReal::ONE);
    }
    PositiveReal::new(f64_le(record.read(data)?.1, chart::MARK_U)?.get())
}

/// The major and the minor radius that scale the native chart of a torus.
fn e5_torus_chart_radii(data: &[u8], record: E5Record) -> Option<[f64; 2]> {
    use crate::layout::e5_torus_payload as chart;
    let (_, payload) = record.read(data)?;
    if payload.len() != chart::LEN {
        return None;
    }
    let [major, minor] = read_f64_array::<2>(payload, chart::CHART_MAJOR_RADIUS)?;
    Some([
        PositiveReal::new(major.get())?.get(),
        PositiveReal::new(minor.get())?.get(),
    ])
}

/// Whether the frame of a 201-byte torus chart is left-handed.
fn e5_torus_chart_left_handed(data: &[u8], record: E5Record) -> Option<bool> {
    use crate::layout::e5_torus_payload as chart;
    let (_, payload) = record.read(data)?;
    if payload.len() != chart::LEN {
        return None;
    }
    left_handed_frame(
        read_f64_array::<3>(payload, chart::FRAME_U)?,
        read_f64_array::<3>(payload, chart::FRAME_V)?,
        read_f64_array::<3>(payload, chart::AXIS)?,
    )
}

fn e5_cone(data: &[u8], pos: usize) -> Option<(SurfaceGeometry, PositiveAngle)> {
    let mut c = crate::wire::cursor::Cursor::new_at(data, pos + 14)?;
    let (geometry, _, half_angle) = crate::analytic::cone_ozra(&mut c)?;
    Some((geometry, half_angle))
}

/// Whether `axis · (frame_u × frame_v)` is negative, for orthogonal unit rows.
fn left_handed_frame(
    frame_u: [FiniteReal; 3],
    frame_v: [FiniteReal; 3],
    axis: [FiniteReal; 3],
) -> Option<bool> {
    if !orthogonal_unit_rows(frame_u, frame_v) {
        return None;
    }
    let row = |values: [FiniteReal; 3]| [values[0].get(), values[1].get(), values[2].get()];
    let frame_u = row(frame_u);
    let frame_v = row(frame_v);
    let axis = row(axis);
    let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let dot = |left: [f64; 3], right: [f64; 3]| {
        left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
    };
    if (length - 1.0).abs() > E5_PLANE_AXIS_TOLERANCE
        || dot(axis, frame_u).abs() > E5_PLANE_AXIS_TOLERANCE
        || dot(axis, frame_v).abs() > E5_PLANE_AXIS_TOLERANCE
    {
        return None;
    }
    let cross = [
        frame_u[1] * frame_v[2] - frame_u[2] * frame_v[1],
        frame_u[2] * frame_v[0] - frame_u[0] * frame_v[2],
        frame_u[0] * frame_v[1] - frame_u[1] * frame_v[0],
    ];
    Some(dot(axis, cross) < 0.0)
}

/// A 185-byte cone chart. `frame_u`, `frame_v`, and `axis` are orthogonal unit
/// rows. The stored frame is left-handed when `axis · (frame_u × frame_v)` is
/// negative.
fn e5_cone_chart_left_handed(data: &[u8], pos: usize) -> Option<bool> {
    use crate::layout::e5_cone_payload as chart;
    let size = View::u16_le_at(data, pos + 5).map(usize::from)?;
    if size != chart::LEN {
        return None;
    }
    let payload = data.get(pos + 13..pos + 13 + size)?;
    if payload.get(chart::LEAD) != Some(&chart::LEAD_VALUE) {
        return None;
    }
    if f64_le(payload, chart::ZERO)?.get() != 0.0 {
        return None;
    }
    let frame_u = read_f64_array::<3>(payload, chart::FRAME_U)?;
    let frame_v = read_f64_array::<3>(payload, chart::FRAME_V)?;
    let axis = read_f64_array::<3>(payload, chart::AXIS)?;
    let (Some(u_range), Some(v_range)) = (
        read_f64_array::<2>(payload, chart::U_RANGE),
        read_f64_array::<2>(payload, chart::V_RANGE),
    ) else {
        return None;
    };
    if !(u_range[0].get() < u_range[1].get() && v_range[0].get() < v_range[1].get()) {
        return None;
    }
    left_handed_frame(frame_u, frame_v, axis)
}

fn e5_torus(data: &[u8], pos: usize) -> Option<(SurfaceGeometry, PositiveLength, PositiveLength)> {
    let mut c = crate::wire::cursor::Cursor::new_at(data, pos + 14)?;
    let (geometry, major_radius, minor_radius) = crate::analytic::torus_ozrr(&mut c)?;
    Some((geometry, major_radius, minor_radius))
}

use super::graph::E5Edge;

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{
        e5_cone, e5_cylinder, e5_rolling_ball_jets, e5_surface_wrappers, e5_surfaces, e5_torus,
    };
    use crate::test_support::test_e5::append_e5_record;

    const TEST_F64_TOLERANCE: f64 = 1e-12;

    fn cone_record() -> Vec<u8> {
        let mut bytes = crate::test_support::test_e5::e5_torus_stream();
        bytes[3] = 0xca;
        bytes[110..118].copy_from_slice(&std::f64::consts::FRAC_PI_4.to_le_bytes());
        bytes[118..126].copy_from_slice(&2.0_f64.to_le_bytes());
        bytes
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
    fn e5_cylinder_admits_both_payload_lengths() {
        let u_range = [0.0, 1.0];
        let frame_u = [1.0, 0.0, 0.0];
        for long in [false, true] {
            let bytes = cylinder_record(long, u_range, frame_u);
            let (geometry, radius) = e5_cylinder(&bytes, 0).expect("cylinder chart");
            assert_eq!(radius.get(), 2.5);
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) = geometry
            else {
                panic!("expected a cylinder");
            };
            assert_eq!(cylinder.origin().get().x, 1.0);
            assert_eq!(cylinder.origin().get().y, 2.0);
            assert_eq!(cylinder.origin().get().z, 3.0);
            assert_eq!(cylinder.frame().axis().as_raw().x, 0.0);
            assert_eq!(cylinder.frame().axis().as_raw().y, 0.0);
            assert_eq!(cylinder.frame().axis().as_raw().z, 1.0);
        }
    }

    #[test]
    fn e5_cylinder_admits_a_non_finite_trailing_scalar() {
        use crate::layout::e5_cylinder_payload as chart;
        let mut bytes = cylinder_record(true, [0.0, 1.0], [1.0, 0.0, 0.0]);
        let at = 13 + chart::LEN;
        bytes[at..at + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        let (_geometry, radius) =
            e5_cylinder(&bytes, 0).expect("trailing scalar is not the cylinder");
        assert_eq!(radius.get(), 2.5);
    }

    #[test]
    fn e5_cylinder_refuses_a_reversed_u_range() {
        let bytes = cylinder_record(false, [2.0, 1.0], [1.0, 0.0, 0.0]);
        assert!(e5_cylinder(&bytes, 0).is_none());
    }

    #[test]
    fn e5_cylinder_refuses_a_non_unit_frame_row() {
        let bytes = cylinder_record(false, [0.0, 1.0], [2.0, 0.0, 0.0]);
        assert!(e5_cylinder(&bytes, 0).is_none());
    }

    #[test]
    fn e5_cone_admits_positive_radius_and_acute_half_angle() {
        let bytes = cone_record();
        assert!(
            matches!(e5_cone(&bytes, 0), Some((_, angle)) if angle.get() == std::f64::consts::FRAC_PI_4)
        );
    }

    #[test]
    fn e5_cone_admits_zero_radius() {
        let mut bytes = cone_record();
        bytes[118..126].copy_from_slice(&0.0_f64.to_le_bytes());
        let (geometry, angle) = e5_cone(&bytes, 0).expect("apex cone");
        assert_eq!(angle.get(), std::f64::consts::FRAC_PI_4);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = geometry else {
            panic!("expected a cone");
        };
        assert_eq!(cone.radius().get(), 0.0);
    }

    #[test]
    fn e5_cone_refuses_negative_radius() {
        let mut bytes = cone_record();
        bytes[118..126].copy_from_slice(&(-1.0_f64).to_le_bytes());
        assert!(e5_cone(&bytes, 0).is_none());
    }

    #[test]
    fn e5_cone_refuses_nonpositive_half_angle() {
        let mut bytes = cone_record();
        bytes[110..118].copy_from_slice(&std::f64::consts::FRAC_PI_2.to_le_bytes());
        assert!(e5_cone(&bytes, 0).is_none());
    }

    #[test]
    fn e5_cone_refuses_half_angle_at_or_above_half_pi() {
        let mut bytes = cone_record();
        bytes[110..118].copy_from_slice(&0.0_f64.to_le_bytes());
        assert!(e5_cone(&bytes, 0).is_none());
    }

    #[test]
    fn e5_cone_right_handed_frame_keeps_positive_u_scale() {
        let payload = cone_payload([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 2.0);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        let surfaces = crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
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
        let surfaces = crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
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
            let surfaces = crate::test_support::with_service_context(|_ctx| {
                e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
            })
            .expect("service resource budget");
            assert_eq!(surfaces.len(), 1);
            assert_eq!(surfaces[0].uv_scale[0].get(), u_scale);
            assert_eq!(surfaces[0].uv_scale[1].get(), 0.5);
            assert_eq!(surfaces[0].reverses_native_chart(), side < 0.0);
        }
    }

    #[test]
    fn e5_cone_refuses_a_non_unit_frame_v() {
        let payload = cone_payload([0.0, 2.0, 0.0], [0.0, 0.0, 1.0], 2.0);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        assert!(crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
        })
        .expect("service resource budget")
        .is_empty());
    }

    #[test]
    fn e5_cone_refuses_a_reversed_u_range() {
        use crate::layout::e5_cone_payload as chart;
        let mut payload = cone_payload([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 2.0);
        payload[chart::U_RANGE..chart::U_RANGE + 8].copy_from_slice(&2.0_f64.to_le_bytes());
        payload[chart::U_RANGE + 8..chart::U_RANGE + 16].copy_from_slice(&1.0_f64.to_le_bytes());
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        assert!(crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
        })
        .expect("service resource budget")
        .is_empty());
    }

    #[test]
    fn e5_cone_refuses_a_reversed_v_range() {
        use crate::layout::e5_cone_payload as chart;
        let mut payload = cone_payload([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 2.0);
        payload[chart::V_RANGE..chart::V_RANGE + 8].copy_from_slice(&4.0_f64.to_le_bytes());
        payload[chart::V_RANGE + 8..chart::V_RANGE + 16].copy_from_slice(&0.0_f64.to_le_bytes());
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xca, 7, &payload);
        assert!(crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
        })
        .expect("service resource budget")
        .is_empty());
    }

    #[test]
    fn e5_torus_refuses_zero_minor_radius() {
        let mut bytes = crate::test_support::test_e5::e5_torus_stream();
        bytes[118..126].copy_from_slice(&0.0_f64.to_le_bytes());
        assert!(e5_torus(&bytes, 0).is_none());
    }

    #[test]
    fn e5_torus_refuses_negative_minor_radius() {
        let mut bytes = crate::test_support::test_e5::e5_torus_stream();
        bytes[118..126].copy_from_slice(&(-2.0_f64).to_le_bytes());
        assert!(e5_torus(&bytes, 0).is_none());
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= TEST_F64_TOLERANCE);
    }

    fn assert_point_close(actual: Point3, expected: Point3) {
        assert_close(actual.x, expected.x);
        assert_close(actual.y, expected.y);
        assert_close(actual.z, expected.z);
    }

    fn assert_vector_close(actual: Vector3, expected: Vector3) {
        assert_close(actual.x, expected.x);
        assert_close(actual.y, expected.y);
        assert_close(actual.z, expected.z);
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

    #[test]
    fn d8_record_decodes_the_quintic_rolling_ball_jet() {
        let bytes = crate::test_support::test_e5::e5_d8_rolling_ball_stream();

        let jets = e5_rolling_ball_jets(&bytes);
        assert_eq!(jets.len(), 1);
        let jet = &jets[0];
        assert_eq!(jet.record_id, 42);
        assert_eq!(jet.stations.len(), 2);
        assert_close(jet.stations[0].knot.get(), 2.0);
        assert_close(jet.stations[1].knot.get(), 5.0);
        assert_eq!(
            jet.stations
                .iter()
                .map(|station| station.multiplicity)
                .collect::<Vec<_>>(),
            [6, 6]
        );
        assert_eq!(jet.sense, crate::families::e5::graph::Sign::Negative);
        assert_point_close(
            jet.stations[0].site.first_limit.get(),
            Point3::new(2.0, 0.0, 0.0),
        );
        assert_point_close(
            jet.stations[1].site.center.get(),
            Point3::new(1.0, 0.0, 0.0),
        );
        assert_close(
            jet.stations[0].site.angle.get(),
            std::f64::consts::FRAC_PI_2,
        );
        assert_vector_close(
            jet.stations[0].site.first_derivative.center.get(),
            Vector3::new(0.7, 0.8, 0.9),
        );
        assert_vector_close(
            jet.stations[0].site.second_derivative.center.get(),
            Vector3::new(2.7, 2.8, 2.9),
        );
        assert_close(jet.stations[1].site.second_derivative.angle.get(), 4.0);
        assert!(matches!(
            (jet.definition())

                .expect("valid rolling-ball jet fixture"),
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(jet)
                if jet.degree() == 5
                && jet.stations().len() == 2
                && jet.stations().iter().map(|station| station.multiplicity).collect::<Vec<_>>()
                == [6, 6]));
    }

    #[test]
    fn d8_record_rejects_wrong_tail_marker() {
        let mut payload = crate::test_support::test_e5::e5_d8_rolling_ball_stream();
        let last = payload.len() - 3;
        payload[last] = 0;
        assert!(e5_rolling_ball_jets(&payload).is_empty());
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
    fn e5_width_coded_reference_widens_before_shifting() {
        let mut at = 0;
        assert_eq!(
            crate::wire::tokens::object_ref(&[0x10, 0xff], &mut at),
            Some(0xff00)
        );
        assert_eq!(at, 2);
    }

    #[test]
    fn e7_nurbs_surface_decodes_polynomial_and_rational_modes() {
        for mode in [0, 1] {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, &nurbs_surface_payload(mode));
            let surfaces = e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
                .expect("decode the E5 surfaces");
            let [surface] = surfaces.as_slice() else {
                panic!("E7 surface did not decode");
            };
            let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
                panic!("E7 surface was not NURBS");
            };
            assert_eq!(nurbs.u_degree(), 1);
            assert_eq!(nurbs.v_degree(), 1);
            assert_eq!(nurbs.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(nurbs.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(nurbs.u_count(), 2);
            assert_eq!(nurbs.v_count(), 2);
            assert_eq!(nurbs.poles().len(), 4);
            assert_eq!(nurbs.weights().is_some(), mode == 1);
        }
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
        // Only the span from 0 to 2 holds the local limit 2.
        for (first_arc, admitted) in [(1, true), (0, false), (2, false), (3, false), (-1, false)] {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, &payload(first_arc));
            let surfaces = e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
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
    fn e7_nurbs_surface_requires_its_fixed_trailing_lane() {
        let mut payload = nurbs_surface_payload(0);
        payload.pop();
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xe7, 116, &payload);
        assert!(
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
                .expect("decode the E5 surfaces")
                .is_empty()
        );
    }

    #[test]
    fn e7_nurbs_surface_abstains_on_unadmitted_limit_programs() {
        let payload = nurbs_surface_payload(0);
        let tail = payload.len() - super::super::limit_program::SurfaceLimits::LEN;
        for (offset, bytes) in [
            (0, vec![0, 0]),
            (6, vec![2, 0]),
            (16, f64::NAN.to_le_bytes().to_vec()),
        ] {
            let mut invalid = payload.clone();
            invalid[tail + offset..tail + offset + bytes.len()].copy_from_slice(&bytes);
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, &invalid);
            assert!(
                crate::test_support::with_service_context(|_ctx| e5_surfaces(
                    &bytes,
                    &|at| at,
                    &mut crate::nurbs::LaneRefusals::new()
                ))
                .expect("service resource budget")
                .is_empty()
            );
        }
    }

    #[test]
    fn e7_nurbs_surface_keeps_its_stored_poles_in_every_form() {
        let settled = nurbs_surface_payload(0);
        let read = |payload: &[u8]| {
            let mut bytes = Vec::new();
            append_e5_record(&mut bytes, 0xe7, 116, payload);
            let surfaces = e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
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

    #[test]
    fn f1_surface_wrapper_reads_its_five_reference_lane() {
        let mut payload = vec![0x85];
        for reference in [0x0102_0304, 0x0506, 0x0708, 0x090a, 0x0b0c] {
            if reference > 0xff {
                payload.push(0x18);
                payload.extend_from_slice(
                    &(u16::try_from(reference & 0xffff)
                        .expect("fixture stores the low 16 reference bits"))
                    .to_le_bytes(),
                );
            } else {
                payload.push(0x80 + u8::try_from(reference).expect("fixture value fits u8"));
            }
        }
        payload.extend_from_slice(&[0; 28]);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xf1, 0x0102_0305, &payload);

        let wrappers = e5_surface_wrappers(&bytes);
        assert_eq!(wrappers.len(), 1);
        assert_eq!(wrappers[0].record_id, 0x0102_0305);
        assert_eq!(
            wrappers[0].references,
            [0x0304, 0x0506, 0x0708, 0x090a, 0x0b0c]
        );
        assert_eq!(wrappers[0].underlying_surface(), 0x0304);
        assert_eq!(wrappers[0].kind, 0);
    }

    #[test]
    fn f1_surface_wrapper_reads_a_wider_reference_lane() {
        let mut payload = vec![0x85];
        for reference in [0x11u32, 0x22, 0x33, 0x44, 0x55] {
            payload.push(0x38);
            payload.extend_from_slice(&reference.to_le_bytes()[..3]);
        }
        let mut tail = vec![0u8; 28];
        tail[..2].copy_from_slice(&2u16.to_le_bytes());
        payload.extend_from_slice(&tail);
        assert_ne!(payload.len(), 44);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xf1, 9, &payload);
        let wrappers = e5_surface_wrappers(&bytes);
        assert_eq!(wrappers.len(), 1);
        assert_eq!(wrappers[0].references, [0x11, 0x22, 0x33, 0x44, 0x55]);
        assert_eq!(wrappers[0].kind, 2);
    }

    #[test]
    fn f1_surface_wrapper_rejects_wrong_reference_count_or_tail_size() {
        let mut bytes = Vec::new();
        let mut wrong_count = vec![0x84, 0x81, 0x82, 0x83, 0x84];
        wrong_count.extend_from_slice(&[0; 39]);
        append_e5_record(&mut bytes, 0xf1, 1, &wrong_count);
        let mut wrong_tail = vec![0x85, 0x81, 0x82, 0x83, 0x84, 0x85];
        wrong_tail.extend_from_slice(&[0; 27]);
        append_e5_record(&mut bytes, 0xf1, 2, &wrong_tail);
        let mut long_tail = vec![0x85, 0x81, 0x82, 0x83, 0x84, 0x85];
        long_tail.extend_from_slice(&[0; 38]);
        append_e5_record(&mut bytes, 0xf1, 3, &long_tail);
        assert!(e5_surface_wrappers(&bytes).is_empty());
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
    fn e5_sphere_reads_a_right_handed_radius_scaled_chart() {
        let payload = sphere_payload(2.0, false);
        assert_eq!(payload.len(), 153);
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xcb, 7, &payload);
        let surfaces = crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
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
            let short = crate::test_support::with_service_context(|_ctx| {
                e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
            })
            .expect("service resource budget");
            assert_eq!(short.len(), usize::from(admitted));
            if let Some(short) = short.first() {
                assert_eq!(short.geometry, surfaces[0].geometry);
            }
        }
        let mut bytes = Vec::new();
        append_e5_record(&mut bytes, 0xcb, 7, &sphere_payload(2.0, true));
        assert!(crate::test_support::with_service_context(|_ctx| {
            e5_surfaces(&bytes, &|at| at, &mut crate::nurbs::LaneRefusals::new())
        })
        .expect("service resource budget")
        .is_empty());
    }
}
