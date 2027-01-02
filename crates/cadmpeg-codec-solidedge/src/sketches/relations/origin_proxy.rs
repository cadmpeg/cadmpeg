// SPDX-License-Identifier: Apache-2.0
//! Sketch frame-origin proxy resolution (`docs/formats/solidedge.md` §5.5).
//!
//! Resolves `CLSID_JMTopologyProxy` operands that reference either:
//! - a `CLSID_JMCoordinateSystem` (`0x06 vv C0 02` header, selector `0x40`)
//!   whose world origin projects onto the sketch frame origin `(0, 0)`,
//! - a `CLSID_JMCoordinateSystem` (`0x02 vv 43 02` header, selector `0x1`,
//!   standard or extended header with duplicated source slots near its end
//!   matching `hdr + 5`) whose world origin projects onto
//!   `(0, 0)` of the sketch frame or, for an unlisted coordinate system at the
//!   world origin, onto the projected principal origin, or
//! - a `ReferencePlaneObject` (`0x04 vv 48 00` header, selector `0x20`,
//!   legacy offsets `368`/`396` or standard/extended header with duplicated
//!   source slots near its end) perpendicular to the sketch
//!   plane whose stored origin projects onto the sketch frame origin `(0, 0)`.
//!
//! It also reads the projected curve that a proxy embeds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, PrincipalEntity, Witness,
};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FinitePoint3, PositiveLength, UnitVector3};

use super::{point_position, PointKind};
use crate::feature_list::{ListedIndex, CSYS_CLASS};
use crate::layout::embedded_spline_2d;
use crate::layout::topology_proxy::MARKER_VALUE;
use crate::placement::placement;
use crate::proxy::monikers::is_read_variant;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, TypeTable};
use crate::reference_planes;
use crate::sketches::current_members::curve_ends;
use crate::sketches::spline_record::spline_body;
use crate::sketches::{increasing, CLOCKWISE, COUNTERCLOCKWISE};
use crate::slots::{typed_one_slot, unit_axis};
use crate::units::MM_PER_M;

const REF_PLANE_CLASS: &str = "ReferencePlaneObject";
const PROFILE_CLASS: &str = "CLSID_JProfile";
const PROFILE_SET_CLASS: &str = "CLSID_JProfileSet";

const HEADER_OFFSET: usize = 16;
const EXTENDED_HEADER_OFFSET: usize = 20;
const EXTENDED_HEADER_FLAG: u32 = 0x8000_0000;
/// Bytes of a proxy header: the root marker and the first node's prefix.
const HEADER_BYTES: usize = 5;
/// Kind and tag bytes of a proxy header, without its variant byte.
pub(super) type ProxyHeader = [u8; 3];
const CSYS_PROXY_HEADER: ProxyHeader = [0x06, 0xC0, 0x02];
const CSYS_AXIS_PROXY_HEADER: ProxyHeader = [0x02, 0x43, 0x02];
const EDGE_PROXY_HEADER: ProxyHeader = [0x02, 0x42, 0x02];
const EDGE_PROXY_ALT_HEADER: ProxyHeader = [0x02, 0x47, 0x02];
const PROFILE_PROXY_HEADER: ProxyHeader = [0x04, 0x49, 0x02];
const PROFILE_SET_PROXY_HEADER: ProxyHeader = [0x04, 0x41, 0x06];
const PIERCE_PROXY_HEADER: ProxyHeader = [0x0E, 0x20, 0x00];
const REF_PLANE_PROXY_HEADER: ProxyHeader = [0x04, 0x48, 0x00];
/// Further headers of proxies that embed the source of a projected curve.
const LINK_PROXY_HEADERS: [ProxyHeader; 11] = [
    [0x02, 0x46, 0x02],
    [0x02, 0x42, 0x00],
    [0x02, 0x42, 0xFF],
    [0x04, 0x49, 0x00],
    [0x04, 0x48, 0x01],
    [0x04, 0x48, 0x02],
    [0x04, 0x48, 0x03],
    [0x0B, 0x07, 0x00],
    [0x0B, 0x03, 0x00],
    [0x0B, 0x05, 0x00],
    [0x0B, 0x09, 0x00],
];

/// The tags of the proxies that hold a projected curve.
const TAGS: [ProxyHeader; 13] = [
    [0x02, 0x42, 0x02],
    [0x02, 0x43, 0x02],
    [0x02, 0x46, 0x02],
    [0x02, 0x47, 0x02],
    [0x02, 0x4E, 0x02],
    [0x04, 0x41, 0x06],
    [0x04, 0x48, 0x00],
    [0x04, 0x49, 0x02],
    [0x04, 0x49, 0x00],
    [0x0B, 0x07, 0x00],
    [0x0B, 0x03, 0x00],
    [0x0B, 0x05, 0x00],
    [0x0B, 0x09, 0x00],
];

/// The same tags as older saves store them, with another fifth byte.
const OLDER_TAGS: [ProxyHeader; 7] = [
    [0x02, 0x42, 0xFF],
    [0x02, 0x46, 0xFF],
    [0x04, 0x48, 0x01],
    [0x04, 0x48, 0x02],
    [0x04, 0x48, 0x03],
    [0x04, 0x49, 0x01],
    [0x0B, 0x07, 0xFF],
];

/// The kind and fourth byte in each tag of a reference plane.
const PLANE_TAG: [u8; 2] = [0x04, 0x48];

/// Where the bytes start that the markers of all embedded curve classes share.
const MARKER_FAMILY: usize = 6;

/// Embedded 2D projected curve class markers inside `CLSID_JMTopologyProxy` (§5.5).
pub(super) const G2D_LINE_MARKER: [u8; 19] = [
    0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
pub(super) const G2D_CIRCLE_MARKER: [u8; 19] = [
    0x02, 0x80, 0xD2, 0x2A, 0x90, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
pub(super) const G2D_ARC_MARKER: [u8; 19] = [
    0x02, 0x00, 0x0A, 0x65, 0x9D, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
const G2D_POINT_MARKER: [u8; 19] = [
    0x02, 0x10, 0xBC, 0xF8, 0x98, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];

/// Selector bit for a `CLSID_JMCoordinateSystem` origin proxy (§5.5).
const SEL_CSYS_ORIGIN: u32 = 0x40;
/// Selector bit for a `CLSID_JMCoordinateSystem` start/origin edge proxy (§5.5).
const SEL_CSYS_AXIS_START: u32 = super::SEL_START;
/// Selector bit for a `ReferencePlaneObject` midpoint/origin proxy (§5.5).
const SEL_REF_PLANE_MIDPOINT: u32 = super::SEL_MIDPOINT;

/// Source object reference slots inside `CLSID_JMTopologyProxy`.
const CSYS_SOURCE_FIRST: usize = 384;
const CSYS_SOURCE_SECOND: usize = 412;
const REF_PLANE_SOURCE_FIRST: usize = 368;
const REF_PLANE_SOURCE_SECOND: usize = 396;
/// Distances from the first of the duplicated source slots of a
/// `ReferencePlaneObject` or `CLSID_JMCoordinateSystem` proxy to its end
/// (§5.5).
const SOURCE_SLOT_FROM_END: [usize; 4] = [176, 172, 164, 160];
const SOURCE_SLOT_STRIDE: usize = 28;

/// Distance from the end of a `CLSID_JMCoordinateSystem` object (base or user)
/// to its 13-`f64` world transform (`9 R + 3 t + 1.0`) (§8.2).
const CSYS_TRANSFORM_FROM_END: usize = 111;

const EPS_ORIGIN_MM: f64 = 1e-3;
const EPS_PERP_DOT: f64 = 1e-4;
const EPS_LINE_LEN_MM: f64 = 1e-4;
const EPS_LINE_PARALLEL: f64 = 1e-5;

/// The unbounded line of a proxy operand in sketch coordinates
/// (`nx * u + ny * v = d`, in millimetres): a perpendicular reference plane seen
/// edge-on, or the line of a projected curve.
pub(super) struct RefPlaneLine {
    pub(super) nx: f64,
    pub(super) ny: f64,
    pub(super) d: f64,
    pub(super) operand: Operand<Planar>,
}

impl RefPlaneLine {
    /// The line through two points of the sketch.
    pub(super) fn between(
        start: (f64, f64),
        end: (f64, f64),
        operand: Operand<Planar>,
    ) -> Option<Self> {
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let len = dx.hypot(dy);
        if len <= EPS_LINE_LEN_MM {
            return None;
        }
        let (nx, ny) = (-dy / len, dx / len);
        Some(Self {
            nx,
            ny,
            d: nx * start.0 + ny * start.1,
            operand,
        })
    }

    pub(super) fn straight(&self) -> Straight {
        Straight::new(
            Vector3::new(self.nx * self.d, self.ny * self.d, 0.0),
            Vector3::new(-self.ny, self.nx, 0.0),
        )
    }

    pub(super) fn signed_distance(&self, (u, v): (f64, f64)) -> f64 {
        self.nx * u + self.ny * v - self.d
    }

    pub(super) fn line_parallel(&self, (u0, v0): (f64, f64), (u1, v1): (f64, f64)) -> bool {
        let (dx, dy) = (u1 - u0, v1 - v0);
        let len = dx.portable_hypot(dy);
        len > EPS_LINE_LEN_MM && ((dx * self.nx + dy * self.ny) / len).abs() <= EPS_LINE_PARALLEL
    }
}

/// Projected sketch coordinates and neutral operand for a resolved origin proxy.
pub(super) struct OriginPoint {
    pub(super) u: f64,
    pub(super) v: f64,
    pub(super) operand: Operand<Planar>,
}

fn header_offset(bytes: &[u8]) -> Option<usize> {
    let flags = View::u32_le_at(bytes, 8)?;
    Some(if flags & EXTENDED_HEADER_FLAG != 0 {
        EXTENDED_HEADER_OFFSET
    } else {
        HEADER_OFFSET
    })
}

/// The kind and tag bytes of the proxy header at `at`, and its variant byte.
fn stored_header(bytes: &[u8], at: usize) -> Option<(ProxyHeader, u8)> {
    let &[MARKER_VALUE, kind, variant, tag, layout] =
        bytes.get(at..at.checked_add(HEADER_BYTES)?)?
    else {
        return None;
    };
    Some(([kind, tag, layout], variant))
}

/// The kind and tag bytes of the proxy header at `at`, for any read variant.
fn proxy_header(bytes: &[u8], at: usize) -> Option<ProxyHeader> {
    let (header, variant) = stored_header(bytes, at)?;
    is_read_variant(variant).then_some(header)
}

fn slotted_source_id(bytes: &[u8], expected_header: ProxyHeader) -> Option<(usize, u32)> {
    let hdr_off = header_offset(bytes)?;
    if proxy_header(bytes, hdr_off)? != expected_header {
        return None;
    }
    SOURCE_SLOT_FROM_END.iter().find_map(|&from_end| {
        let slot = bytes.len().checked_sub(from_end)?;
        let first = typed_one_slot(bytes, slot)?;
        let second = typed_one_slot(bytes, slot.checked_add(SOURCE_SLOT_STRIDE)?)?;
        (first != 0 && first == second).then_some((hdr_off, first))
    })
}

fn ref_plane_source_id(bytes: &[u8]) -> Option<u32> {
    slotted_source_id(bytes, REF_PLANE_PROXY_HEADER).map(|(_, id)| id)
}

pub(super) fn resolve_ref_plane_line(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    owner_object: u32,
    frame: &FrameValue,
    member_id: u32,
) -> Option<RefPlaneLine> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    let rp_id = ref_plane_source_id(proxy.bytes)?;
    let (target, rp_plane, _) =
        reference_planes::plane_pick_target(cluster, types, listed_index, owner_object, rp_id)?;
    let rp_n = *rp_plane.normal.as_raw();
    if rp_n.dot(*frame.z_axis.as_raw()).abs() > EPS_PERP_DOT {
        return None;
    }
    let raw_nx = rp_n.dot(*frame.x_axis.as_raw());
    let raw_ny = rp_n.dot(*frame.y_axis.as_raw());
    let across = *unit_axis(Vector3::new(raw_nx, raw_ny, 0.0), EPS_PERP_DOT)?.as_raw();
    let (nx, ny) = (across.x, across.y);
    let rp_o = rp_plane.origin.get();
    let sk_o = frame.origin.get();
    let delta = Vector3::new(rp_o.x - sk_o.x, rp_o.y - sk_o.y, rp_o.z - sk_o.z);
    let d = delta.dot(rp_n);
    if !d.is_finite() {
        return None;
    }
    let operand = if d.abs() <= EPS_ORIGIN_MM && nx.abs() <= EPS_PERP_DOT {
        Operand::Frame(PrincipalEntity::XAxis)
    } else if d.abs() <= EPS_ORIGIN_MM && ny.abs() <= EPS_PERP_DOT {
        Operand::Frame(PrincipalEntity::YAxis)
    } else {
        Operand::Model(Box::new(OrderedSelection::one(
            Anchor::Input,
            Picked::new(target),
        )))
    };
    Some(RefPlaneLine { nx, ny, d, operand })
}

fn project_to_sketch(frame: &FrameValue, world_point_mm: Vector3) -> (f64, f64) {
    let origin = frame.origin.get();
    let delta = Vector3::new(
        world_point_mm.x - origin.x,
        world_point_mm.y - origin.y,
        world_point_mm.z - origin.z,
    );
    (
        delta.dot(*frame.x_axis.as_raw()),
        delta.dot(*frame.y_axis.as_raw()),
    )
}

fn projects_to_sketch_origin(frame: &FrameValue, world_point_mm: Vector3) -> bool {
    let (u, v) = project_to_sketch(frame, world_point_mm);
    u.abs() <= EPS_ORIGIN_MM && v.abs() <= EPS_ORIGIN_MM
}

fn csys_origin_mm(bytes: &[u8]) -> Option<Vector3> {
    let base = bytes.len().checked_sub(CSYS_TRANSFORM_FROM_END)?;
    let stored = placement(bytes, base, base.checked_add(72)?, base.checked_add(96)?).ok()?;
    Some(stored.translation().get())
}

fn frame_origin_point() -> OriginPoint {
    OriginPoint {
        u: 0.0,
        v: 0.0,
        operand: Operand::Frame(PrincipalEntity::Origin),
    }
}

pub(super) fn resolve_origin_point(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    frame: &FrameValue,
    member_id: u32,
    selector: u32,
) -> Option<OriginPoint> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    let bytes = proxy.bytes;
    let hdr_off = header_offset(bytes)?;
    let header = proxy_header(bytes, hdr_off)?;
    if selector == SEL_CSYS_ORIGIN && hdr_off == HEADER_OFFSET && header == CSYS_PROXY_HEADER {
        let first = View::u32_le_at(bytes, CSYS_SOURCE_FIRST)?;
        let second = View::u32_le_at(bytes, CSYS_SOURCE_SECOND)?;
        if first == 0 || first != second {
            return None;
        }
        let csys = cluster.object_of_class(types, first, CSYS_CLASS)?;
        let origin = csys_origin_mm(csys.bytes)?;
        return projects_to_sketch_origin(frame, origin).then(frame_origin_point);
    }
    if selector == SEL_CSYS_AXIS_START && header == CSYS_AXIS_PROXY_HEADER {
        let (off, csys_id) = slotted_source_id(bytes, CSYS_AXIS_PROXY_HEADER)?;
        if View::u32_le_at(bytes, off.checked_add(HEADER_BYTES)?) != Some(csys_id) {
            return None;
        }
        let csys = cluster.object_of_class(types, csys_id, CSYS_CLASS)?;
        let origin = csys_origin_mm(csys.bytes)?;
        let (u, v) = project_to_sketch(frame, origin);
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        if projects_to_sketch_origin(frame, origin) {
            return Some(frame_origin_point());
        }
        if origin.norm() <= EPS_ORIGIN_MM && listed_index.kind(csys_id).is_none() {
            return Some(OriginPoint {
                u,
                v,
                operand: Operand::Model(Box::new(OrderedSelection::one(
                    Anchor::Input,
                    Picked::new(PickTarget::Principal {
                        entity: PrincipalEntity::Origin,
                        container: None,
                    }),
                ))),
            });
        }
        return None;
    }
    if selector == SEL_REF_PLANE_MIDPOINT && header == REF_PLANE_PROXY_HEADER {
        let rp_id = ref_plane_source_id(bytes).or_else(|| {
            if hdr_off != HEADER_OFFSET {
                return None;
            }
            let first = View::u32_le_at(bytes, REF_PLANE_SOURCE_FIRST)?;
            let second = View::u32_le_at(bytes, REF_PLANE_SOURCE_SECOND)?;
            (first != 0 && first == second).then_some(first)
        })?;
        let plane_obj = cluster.object_of_class(types, rp_id, REF_PLANE_CLASS)?;
        let construction = reference_planes::plane(&plane_obj).ok()?;
        let resolved = construction.resolved?;
        if resolved.normal.as_raw().dot(*frame.z_axis.as_raw()).abs() > EPS_PERP_DOT {
            return None;
        }
        let pt = resolved.origin.get();
        return projects_to_sketch_origin(frame, Vector3::new(pt.x, pt.y, pt.z))
            .then(frame_origin_point);
    }
    None
}

enum MarkerHit {
    None,
    One(usize),
    Multiple,
}

fn find_marker_after(bytes: &[u8], marker: &[u8]) -> MarkerHit {
    let mut found = None;
    for (at, window) in bytes.windows(marker.len()).enumerate() {
        if window != marker {
            continue;
        }
        let Some(after) = at.checked_add(marker.len()) else {
            return MarkerHit::Multiple;
        };
        if found.is_some() {
            return MarkerHit::Multiple;
        }
        found = Some(after);
    }
    found.map_or(MarkerHit::None, MarkerHit::One)
}

pub(super) enum ProjectedCurve2d {
    Line {
        start: (f64, f64),
        end: (f64, f64),
    },
    Circle {
        center: (f64, f64),
        radius: f64,
    },
    Arc {
        center: (f64, f64),
        radius: f64,
        start: Angle,
        end: Angle,
        cw: bool,
    },
    Spline(PcurveNurbs),
    Point {
        coords: (f64, f64),
    },
}

fn is_projected_curve_header(header: ProxyHeader, allow_offset_headers: bool) -> bool {
    header == EDGE_PROXY_HEADER
        || header == PROFILE_SET_PROXY_HEADER
        || (allow_offset_headers
            && (header == CSYS_AXIS_PROXY_HEADER
                || header == EDGE_PROXY_ALT_HEADER
                || header == PROFILE_PROXY_HEADER
                || header == REF_PLANE_PROXY_HEADER
                || LINK_PROXY_HEADERS.contains(&header)))
}

/// The markers of a line, a circle, an arc, a point and a spline in `bytes`.
fn curve_markers(bytes: &[u8]) -> [MarkerHit; 5] {
    [
        find_marker_after(bytes, &G2D_LINE_MARKER),
        find_marker_after(bytes, &G2D_CIRCLE_MARKER),
        find_marker_after(bytes, &G2D_ARC_MARKER),
        find_marker_after(bytes, &G2D_POINT_MARKER),
        find_marker_after(bytes, &embedded_spline_2d::MARKER_VALUE),
    ]
}

/// The one line, circle, arc or spline that a proxy holds in sketch coordinates.
fn embedded_curve_2d(bytes: &[u8]) -> Option<ProjectedCurve2d> {
    use MarkerHit as Hit;

    match curve_markers(bytes) {
        [Hit::One(at), Hit::None, Hit::None, Hit::None, Hit::None] => {
            let [u0, v0, u1, v1] = View::finite_f64s_le_at::<4>(bytes, at)?;
            let start = (u0 * MM_PER_M, v0 * MM_PER_M);
            let end = (u1 * MM_PER_M, v1 * MM_PER_M);
            ((end.0 - start.0).portable_hypot(end.1 - start.1) > EPS_LINE_LEN_MM)
                .then_some(ProjectedCurve2d::Line { start, end })
        }
        [Hit::None, Hit::One(at), Hit::None, Hit::None, Hit::None] => {
            let [cu, cv, r] = View::finite_f64s_le_at::<3>(bytes, at)?;
            let radius = r * MM_PER_M;
            (radius.is_finite() && radius > EPS_ORIGIN_MM).then_some(ProjectedCurve2d::Circle {
                center: (cu * MM_PER_M, cv * MM_PER_M),
                radius,
            })
        }
        [Hit::None, Hit::None, Hit::One(at), Hit::None, Hit::None] => {
            let [cu, cv, r] = View::finite_f64s_le_at::<3>(bytes, at)?;
            let radius = r * MM_PER_M;
            if !radius.is_finite() || radius <= EPS_ORIGIN_MM {
                return None;
            }
            let &direction = bytes.get(at.checked_add(24)?)?;
            let cw = match direction {
                CLOCKWISE => true,
                COUNTERCLOCKWISE => false,
                _ => return None,
            };
            let [first, last] = View::finite_f64s_le_at::<2>(bytes, at.checked_add(25)?)?;
            let first = Angle::new(first)?;
            let last = Angle::new(last)?;
            let [start, end] = increasing(if cw { [last, first] } else { [first, last] })?;
            Some(ProjectedCurve2d::Arc {
                center: (cu * MM_PER_M, cv * MM_PER_M),
                radius,
                start,
                end,
                cw,
            })
        }
        [Hit::None, Hit::None, Hit::None, Hit::None, Hit::One(at)] => {
            spline_body(bytes.get(at..)?).map(ProjectedCurve2d::Spline)
        }
        _ => None,
    }
}

/// The curve that a proxy holds in sketch coordinates.
pub(super) struct Embedded {
    pub(super) curve: ProjectedCurve2d,
    /// Whether the fifth byte or the variant byte of the tag is that of an
    /// older save.
    pub(super) older_tag: bool,
    /// Whether the tag is that of a reference plane.
    pub(super) plane: bool,
}

/// Whether `bytes` holds one marker of an embedded curve, of any class.
fn has_one_marker(bytes: &[u8]) -> bool {
    let mut markers = bytes.windows(G2D_LINE_MARKER.len()).filter(|window| {
        window.first() == G2D_LINE_MARKER.first()
            && window.get(MARKER_FAMILY..) == G2D_LINE_MARKER.get(MARKER_FAMILY..)
    });
    markers.next().is_some() && markers.next().is_none()
}

/// The projected curve of a proxy with one of the known tags, for each variant
/// byte (§5.5).
pub(super) fn embedded(bytes: &[u8]) -> Option<Embedded> {
    let (tag, variant) = stored_header(bytes, header_offset(bytes)?)?;
    let older_layout = OLDER_TAGS.contains(&tag);
    if !(older_layout || TAGS.contains(&tag)) || !has_one_marker(bytes) {
        return None;
    }
    Some(Embedded {
        curve: embedded_curve_2d(bytes)?,
        older_tag: older_layout || !is_read_variant(variant),
        plane: tag.starts_with(&PLANE_TAG),
    })
}

/// Whether the header of the proxy `member_id` has the variant byte of an older
/// save, for which only the embedded curve is known (§5.5).
pub(super) fn has_older_variant(cluster: &Cluster<'_>, types: &TypeTable, member_id: u32) -> bool {
    cluster
        .object_of_class(types, member_id, PROXY_CLASS)
        .is_some_and(|proxy| is_older_variant(proxy.bytes))
}

fn is_older_variant(bytes: &[u8]) -> bool {
    header_offset(bytes)
        .and_then(|at| stored_header(bytes, at))
        .is_some_and(|(_, variant)| !is_read_variant(variant))
}

fn projected_curve_2d(bytes: &[u8], allow_offset_headers: bool) -> Option<ProjectedCurve2d> {
    let hdr_off = header_offset(bytes)?;
    let header = proxy_header(bytes, hdr_off)?;
    if is_projected_curve_header(header, allow_offset_headers) {
        return embedded_curve_2d(bytes);
    }
    if header != PIERCE_PROXY_HEADER {
        return None;
    }
    let [MarkerHit::None, MarkerHit::None, MarkerHit::None, MarkerHit::One(at), _] =
        curve_markers(bytes)
    else {
        return None;
    };
    let [u, v] = View::finite_f64s_le_at::<2>(bytes, at)?;
    Some(ProjectedCurve2d::Point {
        coords: (u * MM_PER_M, v * MM_PER_M),
    })
}

fn world_point_from_sketch(frame: &FrameValue, (u, v): (f64, f64)) -> Option<FinitePoint3> {
    let origin = frame.origin.get();
    let x = *frame.x_axis.as_raw();
    let y = *frame.y_axis.as_raw();
    FinitePoint3::new(Point3::new(
        origin.x + u * x.x + v * y.x,
        origin.y + u * x.y + v * y.y,
        origin.z + u * x.z + v * y.z,
    ))
}

fn world_direction_from_sketch(
    frame: &FrameValue,
    start: (f64, f64),
    end: (f64, f64),
) -> Option<UnitVector3> {
    let du = end.0 - start.0;
    let dv = end.1 - start.1;
    let x = *frame.x_axis.as_raw();
    let y = *frame.y_axis.as_raw();
    UnitVector3::normalized(Vector3::new(
        du * x.x + dv * y.x,
        du * x.y + dv * y.y,
        du * x.z + dv * y.z,
    ))
}

fn native_selection(witness: Witness) -> OrderedSelection {
    OrderedSelection::one(
        Anchor::Input,
        Picked {
            witness: Some(witness),
            ..Picked::new(PickTarget::Native { within: None })
        },
    )
}

fn model_operand(witness: Witness) -> Operand<Planar> {
    Operand::Model(Box::new(native_selection(witness)))
}

fn arc_point((cu, cv): (f64, f64), radius: f64, angle: f64) -> (f64, f64) {
    let point = on_circle(Point2::new(cu, cv), radius, angle);
    (point.u, point.v)
}

fn circle_witness(
    frame: &FrameValue,
    center: (f64, f64),
    radius: f64,
    endpoints: Option<[(f64, f64); 2]>,
) -> Option<Witness> {
    let center_3d = world_point_from_sketch(frame, center)?;
    let circle = CircleCurve::try_new(
        center_3d.get(),
        *frame.z_axis.as_raw(),
        *frame.x_axis.as_raw(),
        radius,
    )
    .ok()?;
    let endpoints = match endpoints {
        Some([a, b]) => Some([
            world_point_from_sketch(frame, a)?,
            world_point_from_sketch(frame, b)?,
        ]),
        None => None,
    };
    Some(Witness {
        point: Some(center_3d),
        endpoints,
        curves: vec![InlineCurve::Circle(circle)],
        ..Witness::default()
    })
}

/// The witness of a spline. It states the ends that the first and the last pole
/// give, and none for a spline that these poles do not bound.
fn spline_witness(frame: &FrameValue, curve: &PlanarCurve) -> Option<Witness> {
    let PlanarCurve::Nurbs(spline) = curve else {
        return None;
    };
    let in_model = |(u, v)| world_point_from_sketch(frame, (u, v));
    let poles = spline
        .pole_rows()
        .raw_points()
        .into_iter()
        .map(|pole| in_model((pole.u, pole.v)))
        .collect::<Option<Vec<_>>>()?;
    let knots = spline.knots().clone();
    let model = NurbsCurve::from_lanes(spline.degree(), knots, poles, None, false).ok()?;
    let endpoints = match curve_ends(curve).ok().flatten() {
        Some([start, end]) => Some([in_model(start)?, in_model(end)?]),
        None => None,
    };
    Some(Witness {
        endpoints,
        curves: vec![InlineCurve::Nurbs(model)],
        ..Witness::default()
    })
}

pub(super) struct ProjectedOffsetCurve {
    pub(super) curve: PlanarCurve,
    pub(super) source: OrderedSelection,
}

/// The curve that the source proxy of a link or of an offset holds.
pub(super) fn resolve_projected_curve(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    member_id: u32,
) -> Option<ProjectedOffsetCurve> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    let curve = if is_older_variant(proxy.bytes) {
        embedded(proxy.bytes)?.curve
    } else {
        projected_curve_2d(proxy.bytes, true)?
    };
    curve_operand(frame, curve)
}

/// `curve` as a planar curve, and the native selection that it witnesses.
pub(super) fn curve_operand(
    frame: &FrameValue,
    curve: ProjectedCurve2d,
) -> Option<ProjectedOffsetCurve> {
    match curve {
        ProjectedCurve2d::Line { start, end } => {
            let p0_2d = FinitePoint2::new(Point2::new(start.0, start.1))?;
            let p1_2d = FinitePoint2::new(Point2::new(end.0, end.1))?;
            let p0 = world_point_from_sketch(frame, start)?;
            let p1 = world_point_from_sketch(frame, end)?;
            let direction = world_direction_from_sketch(frame, start, end)?;
            Some(ProjectedOffsetCurve {
                curve: PlanarCurve::Line {
                    start: p0_2d,
                    end: p1_2d,
                },
                source: native_selection(Witness {
                    direction: Some(direction),
                    endpoints: Some([p0, p1]),
                    ..Witness::default()
                }),
            })
        }
        ProjectedCurve2d::Circle { center, radius } => {
            let c_2d = FinitePoint2::new(Point2::new(center.0, center.1))?;
            let r_2d = PositiveLength::new(radius)?;
            let witness = circle_witness(frame, center, radius, None)?;
            Some(ProjectedOffsetCurve {
                curve: PlanarCurve::Circle {
                    center: c_2d,
                    radius: r_2d,
                },
                source: native_selection(witness),
            })
        }
        ProjectedCurve2d::Arc {
            center,
            radius,
            start,
            end,
            ..
        } => {
            let c_2d = FinitePoint2::new(Point2::new(center.0, center.1))?;
            let r_2d = PositiveLength::new(radius)?;
            let a0 = arc_point(center, radius, start.get());
            let a1 = arc_point(center, radius, end.get());
            let witness = circle_witness(frame, center, radius, Some([a0, a1]))?;
            Some(ProjectedOffsetCurve {
                curve: PlanarCurve::Arc {
                    center: c_2d,
                    radius: r_2d,
                    start,
                    end,
                },
                source: native_selection(witness),
            })
        }
        ProjectedCurve2d::Spline(spline) => {
            let curve = PlanarCurve::Nurbs(spline);
            let source = native_selection(spline_witness(frame, &curve)?);
            Some(ProjectedOffsetCurve { curve, source })
        }
        ProjectedCurve2d::Point { .. } => None,
    }
}

fn profile_set_point_2d(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    bytes: &[u8],
) -> Option<(f64, f64)> {
    let (hdr_off, profile_id) = slotted_source_id(bytes, CSYS_PROXY_HEADER)?;
    let set_id = View::u32_le_at(bytes, hdr_off.checked_add(HEADER_BYTES)?)?;
    cluster.object_of_class(types, set_id, PROFILE_SET_CLASS)?;
    cluster.object_of_class(types, profile_id, PROFILE_CLASS)?;
    match curve_markers(bytes) {
        [MarkerHit::None, MarkerHit::None, MarkerHit::None, MarkerHit::One(at), _] => {
            let [u, v] = View::finite_f64s_le_at::<2>(bytes, at)?;
            Some((u * MM_PER_M, v * MM_PER_M))
        }
        _ => None,
    }
}

pub(super) fn resolve_projected_point(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    member_id: u32,
    selector: u32,
) -> Option<OriginPoint> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    if let Some(coords) = profile_set_point_2d(cluster, types, proxy.bytes) {
        if selector != SEL_CSYS_ORIGIN {
            return None;
        }
        let pt_3d = world_point_from_sketch(frame, coords)?;
        return Some(OriginPoint {
            u: coords.0,
            v: coords.1,
            operand: model_operand(Witness {
                point: Some(pt_3d),
                ..Witness::default()
            }),
        });
    }
    point_operand(frame, projected_curve_2d(proxy.bytes, false)?, selector)
}

/// The point of `curve` that `selector` names.
pub(super) fn point_operand(
    frame: &FrameValue,
    curve: ProjectedCurve2d,
    selector: u32,
) -> Option<OriginPoint> {
    match curve {
        ProjectedCurve2d::Line { start, end } => {
            let (u, v) = match selector {
                super::SEL_START => start,
                super::SEL_END => end,
                super::SEL_MIDPOINT => ((start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5),
                _ => return None,
            };
            let p0 = world_point_from_sketch(frame, start)?;
            let p1 = world_point_from_sketch(frame, end)?;
            let pt = world_point_from_sketch(frame, (u, v))?;
            let direction = world_direction_from_sketch(frame, start, end)?;
            Some(OriginPoint {
                u,
                v,
                operand: model_operand(Witness {
                    point: Some(pt),
                    direction: Some(direction),
                    endpoints: Some([p0, p1]),
                    ..Witness::default()
                }),
            })
        }
        ProjectedCurve2d::Circle { center, radius } => {
            if selector != super::SEL_CENTER {
                return None;
            }
            let witness = circle_witness(frame, center, radius, None)?;
            Some(OriginPoint {
                u: center.0,
                v: center.1,
                operand: model_operand(witness),
            })
        }
        ProjectedCurve2d::Arc {
            center,
            radius,
            start,
            end,
            cw,
        } => {
            let a0 = arc_point(center, radius, start.get());
            let a1 = arc_point(center, radius, end.get());
            let (u, v) = match selector {
                super::SEL_CENTER => center,
                super::SEL_START if cw => a1,
                super::SEL_START => a0,
                super::SEL_END if cw => a0,
                super::SEL_END => a1,
                super::SEL_MIDPOINT => arc_point(center, radius, 0.5 * (start.get() + end.get())),
                _ => return None,
            };
            let mut witness = circle_witness(frame, center, radius, Some([a0, a1]))?;
            witness.point = Some(world_point_from_sketch(frame, (u, v))?);
            Some(OriginPoint {
                u,
                v,
                operand: model_operand(witness),
            })
        }
        ProjectedCurve2d::Spline(spline) => {
            let kind = match selector {
                super::SEL_START => PointKind::Start,
                super::SEL_END => PointKind::End,
                super::SEL_MIDPOINT => PointKind::Midpoint,
                _ => return None,
            };
            let curve = PlanarCurve::Nurbs(spline);
            let (u, v) = point_position(&curve, kind)?;
            let mut witness = spline_witness(frame, &curve)?;
            witness.point = Some(world_point_from_sketch(frame, (u, v))?);
            Some(OriginPoint {
                u,
                v,
                operand: model_operand(witness),
            })
        }
        ProjectedCurve2d::Point { coords } => {
            if selector != SEL_CSYS_ORIGIN {
                return None;
            }
            let pt_3d = world_point_from_sketch(frame, coords)?;
            Some(OriginPoint {
                u: coords.0,
                v: coords.1,
                operand: model_operand(Witness {
                    point: Some(pt_3d),
                    ..Witness::default()
                }),
            })
        }
    }
}

#[cfg(test)]
mod tests;
