//! Sketch record patching in native streams.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::{design::ids::SketchId, geometry::analytic::OrderedMajorRadius};
use cadmpeg_parasolid::xt::encode::metres;
use std::collections::BTreeMap;
use std::io::Write;

use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::design_read::DesignRead;

const EPS_SKETCH_WRITE_GEOMETRY: f64 = 1.0e-9;

/// Writes the entities of the planar sketch `id` of `read` to the records of
/// `native` that hold them.
pub(crate) fn patch_line_profile(
    read: &DesignRead,
    id: &SketchId,
    native: &mut crate::native::SldprtNative,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: Option<&crate::container::ContainerScan<'_>>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut requested = BTreeMap::<(usize, u32), Point3>::new();
    let mut streams = BTreeMap::<usize, StreamPatches>::new();
    let sketch = read
        .sketches
        .iter()
        .find(|sketch| sketch.id == *id)
        .ok_or_else(|| CodecError::malformed(format_args!("SLDPRT sketch {id} is missing")))?;
    let lane_id = sketch.native_ref.as_ref().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch write-back requires native sketch provenance".into(),
        )
    })?;
    let (origin, normal, u_axis) = sketch.resolved_placement().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(format!(
            "SLDPRT sketch write-back requires resolved placement for {}",
            sketch.id.as_str()
        ))
    })?;
    let v_axis = normal.get().cross(u_axis.get());
    let mut request = |reference: &str, point: Point2| {
        let (stream, attr) = parse_point_ref(reference)?;
        let point = lift_point(point, origin.get(), u_axis.get(), v_axis);
        match requested.insert((stream, attr), point) {
            Some(previous) if Point3::distance(previous, point) > EPS_SKETCH_WRITE_GEOMETRY => {
                Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT shared sketch point {reference} has conflicting positions"
                )))
            }
            _ => Ok(()),
        }
    };
    for entity in read
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
    {
        let [start, end] = entity.endpoint_refs.as_slice() else {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch entity {} lacks two endpoint references",
                entity.id()
            )));
        };
        let geometry = match entity.geometry.definition() {
            SketchGeometryDefinition::Point { position } => {
                request(start, position.get())?;
                continue;
            }
            SketchGeometryDefinition::Line {
                start: start_point,
                end: end_point,
            } => {
                request(start, start_point.get())?;
                request(end, end_point.get())?;
                continue;
            }
            _ => PatchCurve::try_from(&entity.geometry)?,
        };
        let geometry_ref = entity.geometry_ref.as_deref().ok_or_else(|| {
            cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch curve lacks native carrier provenance".into(),
            )
        })?;
        let (stream, carrier_attr) = parse_point_ref(geometry_ref)?;
        if let Some([start_point, end_point]) = geometry.ends() {
            request(start, start_point)?;
            request(end, end_point)?;
        }
        streams.entry(stream).or_default().curves.push(CurvePatch {
            carrier_attr,
            geometry,
            origin,
            u_axis,
            v_axis,
        });
    }
    for ((stream, attr), point) in requested {
        streams
            .entry(stream)
            .or_default()
            .points
            .push((attr, point_metres(point)));
    }
    if streams.is_empty() {
        return Ok(());
    }
    let lane = native
        .feature_input_lanes
        .iter_mut()
        .find(|lane| lane.id == *lane_id)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch lane {lane_id} is missing"
            ))
        })?;
    let ordinal = lane_id
        .rsplit_once('#')
        .and_then(|(_, ordinal)| ordinal.parse().ok());
    let existing = source.and_then(|source| {
        source.sections().find(|member| {
            Some(member.ordinal()) == ordinal && member.payload() == lane.native_payload.as_slice()
        })
    });
    let mut edits = LaneEdits::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        let extracted;
        let held = if let Some(member) = existing {
            member.ps_streams()
        } else {
            ctx.charge_input(
                cadmpeg_core::decode::u64_from_index(lane.native_payload.len()),
                "SLDPRT sketch lane payload",
            )?;
            extracted = crate::parasolid::extract_streams_with_offsets(&lane.native_payload, ctx)?;
            &extracted.streams
        };
        for (ordinal, patches) in streams.into_iter().rev() {
            let stream = held.get(ordinal).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("SLDPRT sketch stream is missing")
            })?;
            edit_stream(&lane.native_payload, stream, &patches, &mut edits)?;
        }
        Ok::<_, cadmpeg_core::CodecError>(())
    })?;
    edits.ranges.sort_unstable_by_key(|(span, _)| span.start);
    let mut end = 0;
    for (span, _) in &edits.ranges {
        if span.start < end || lane.native_payload.get(span.clone()).is_none() {
            return Err(cadmpeg_core::CodecError::malformed(
                "SLDPRT sketch stream ranges overlap or leave their lane",
            ));
        }
        end = span.end;
    }
    let payload = &mut lane.native_payload;
    for (at, size) in edits.sizes {
        payload[at..at + 4].copy_from_slice(&size.to_le_bytes());
    }
    if edits
        .ranges
        .iter()
        .all(|(span, bytes)| span.len() == bytes.len())
    {
        for (span, bytes) in edits.ranges {
            payload[span].copy_from_slice(&bytes);
        }
    } else if edits.ranges.len() == 1 {
        for (span, bytes) in edits.ranges {
            payload.splice(span, bytes);
        }
    } else {
        // Changing several compressed lengths must not shift the tail once per frame.
        let mut rebuilt = Vec::with_capacity(payload.len());
        let mut start = 0;
        for (span, bytes) in edits.ranges {
            rebuilt.extend_from_slice(&payload[start..span.start]);
            rebuilt.extend_from_slice(&bytes);
            start = span.end;
        }
        rebuilt.extend_from_slice(&payload[start..]);
        **payload = rebuilt;
    }
    Ok(())
}

/// The edits of one stream: its points in metres, then its curves in
/// sketch order.
#[derive(Default)]
struct StreamPatches {
    points: Vec<(u32, [f64; 3])>,
    curves: Vec<CurvePatch>,
}

enum PatchCurve {
    Circle {
        center: FinitePoint2,
        radius: PositiveLength,
    },
    Arc {
        center: FinitePoint2,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    },
    Ellipse(PatchEllipse),
    Nurbs(cadmpeg_ir::geometry::pcurve::PcurveNurbs),
}

struct PatchEllipse {
    center: FinitePoint2,
    major_angle: Angle,
    radii: OrderedMajorRadius,
    bounds: Option<[Angle; 2]>,
}

impl TryFrom<&SketchGeometry> for PatchCurve {
    type Error = cadmpeg_core::CodecError;

    fn try_from(geometry: &SketchGeometry) -> Result<Self, Self::Error> {
        match geometry.definition() {
            SketchGeometryDefinition::Circle { center, radius } => Ok(Self::Circle {
                center: *center,
                radius: *radius,
            }),
            SketchGeometryDefinition::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Ok(Self::Arc {
                center: *center,
                radius: *radius,
                start_angle: *start_angle,
                end_angle: *end_angle,
            }),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                bounds,
            } => Ok(Self::Ellipse(PatchEllipse {
                center: *center,
                major_angle: *major_angle,
                radii: OrderedMajorRadius::new(radii.major(), radii.minor()).ok_or_else(|| {
                    CodecError::malformed("SLDPRT sketch ellipse radii are out of order")
                })?,
                bounds: *bounds,
            })),
            SketchGeometryDefinition::Nurbs { curve } => Ok(Self::Nurbs(curve.clone())),
            _ => Err(cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch write-back does not support this curve family".into(),
            )),
        }
    }
}

impl PatchCurve {
    /// The points where the edge of the curve starts and ends. A periodic
    /// NURBS curve gives none.
    fn ends(&self) -> Option<[Point2; 2]> {
        match self {
            Self::Circle { center, radius } => {
                Some([offset_point(center.get(), polar(radius.get(), 0.0)); 2])
            }
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => Some(
                [start_angle, end_angle]
                    .map(|angle| offset_point(center.get(), polar(radius.get(), angle.get()))),
            ),
            Self::Ellipse(ellipse) => Some(
                ellipse
                    .bounds
                    .map_or([0.0; 2], |bounds| bounds.map(Angle::get))
                    .map(|parameter| ellipse.point(parameter)),
            ),
            Self::Nurbs(curve) => {
                let poles = curve.control_points();
                match (curve.periodic(), poles.first(), poles.last()) {
                    (false, Some(first), Some(last)) => Some([first.get(), last.get()]),
                    _ => None,
                }
            }
        }
    }
}

impl PatchEllipse {
    fn point(&self, parameter: f64) -> Point2 {
        let (sin, cos) = self.major_angle.get().sin_cos();
        let major = self.radii.major().get() * parameter.cos();
        let minor = self.radii.minor().get() * parameter.sin();
        offset_point(
            self.center.get(),
            Point2::new(cos * major - sin * minor, sin * major + cos * minor),
        )
    }
}

struct CurvePatch {
    carrier_attr: u32,
    geometry: PatchCurve,
    origin: cadmpeg_ir::units::FinitePoint3,
    u_axis: cadmpeg_ir::units::FiniteVector3,
    v_axis: Vector3,
}

fn parse_point_ref(reference: &str) -> Result<(usize, u32), cadmpeg_core::CodecError> {
    let (stream, id) = reference.split_once(':').ok_or_else(|| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "invalid SLDPRT sketch endpoint reference {reference}"
        ))
    })?;
    let attr = id.rsplit('#').next().and_then(|value| value.parse().ok());
    match (stream.parse().ok(), attr) {
        (Some(stream), Some(attr)) => Ok((stream, attr)),
        _ => Err(cadmpeg_core::CodecError::malformed(format_args!(
            "invalid SLDPRT sketch endpoint reference {reference}"
        ))),
    }
}

fn lift_point(point: Point2, origin: Point3, u_axis: Vector3, v_axis: Vector3) -> Point3 {
    Point3::new(
        origin.x + point.u * u_axis.x + point.v * v_axis.x,
        origin.y + point.u * u_axis.y + point.v * v_axis.y,
        origin.z + point.u * u_axis.z + point.v * v_axis.z,
    )
}

/// The XT metre coordinates of the millimetre point `point`.
fn point_metres(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z].map(|value| metres(value, 0.001))
}

fn patch_direct_curve_body(
    body: &mut [u8],
    request: &CurvePatch,
) -> Result<(), cadmpeg_core::CodecError> {
    let (center_2d, radius) = match &request.geometry {
        PatchCurve::Circle { center, radius } | PatchCurve::Arc { center, radius, .. } => {
            (*center, *radius)
        }
        PatchCurve::Ellipse(ellipse) => return patch_direct_ellipse(body, request, ellipse),
        PatchCurve::Nurbs(curve) => return patch_direct_nurbs(body, request, curve),
    };
    let frame = match crate::brep::patch::curve_by_xmt(body, request.carrier_attr) {
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))) => {
            *circle_curve.frame()
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))) => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch carrier family changed".into(),
            ));
        }
        _ => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch analytic carrier is missing".into(),
            ));
        }
    };
    let center = cadmpeg_ir::units::FinitePoint3::new(lift_point(
        center_2d.get(),
        request.origin.get(),
        request.u_axis.get(),
        request.v_axis,
    ))
    .ok_or_else(|| cadmpeg_core::CodecError::malformed("CircleCurve.center must be finite"))?;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::new(center, frame, radius),
    ));
    let (_, values) = cadmpeg_parasolid::xt::encode::curve_values(
        &curve,
        0.001,
        crate::writer::XT_PRODUCT_LABEL,
    )?;
    if !crate::brep::patch::patch_curve_values(body, request.carrier_attr, &values) {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT sketch circle carrier cannot be patched".into(),
        ));
    }
    Ok(())
}

#[derive(Default)]
struct LaneEdits {
    ranges: Vec<(std::ops::Range<usize>, Vec<u8>)>,
    sizes: BTreeMap<usize, u32>,
}

fn edit_stream(
    payload: &[u8],
    stream: &crate::parasolid::ExtractedStream,
    patches: &StreamPatches,
    edits: &mut LaneEdits,
) -> Result<(), cadmpeg_core::CodecError> {
    use crate::parasolid::StreamCarrier;
    let edit_stream_bytes = |bytes: &mut [u8]| {
        for (attr, xyz_m) in &patches.points {
            if !crate::brep::patch::patch_point(bytes, *attr, *xyz_m) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT sketch point {attr} is missing"
                )));
            }
        }
        patches
            .curves
            .iter()
            .try_for_each(|request| patch_direct_curve_body(bytes, request))
    };

    let span = match &stream.carrier {
        StreamCarrier::Direct => {
            let start = stream.offset;
            let end = stream.offset + stream.payload.len();
            let bytes = payload.get(start..end).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("SLDPRT direct sketch stream leaves its lane")
            })?;
            let mut edited = bytes.to_vec();
            edit_stream_bytes(&mut edited)?;
            edits.ranges.push((start..end, edited));
            return Ok(());
        }
        StreamCarrier::Zlib(span) => span.clone(),
        StreamCarrier::Wrapped { frame, .. } => {
            frame.start + crate::layout::parasolid_chain_frame_header::LEN..frame.end
        }
        StreamCarrier::Unwritable => {
            return Err(cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch stream has no independently writable frame".into(),
            ));
        }
    };
    let mut inflated = stream.payload.clone();
    edit_stream_bytes(&mut inflated)?;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&inflated)?;
    let compressed = encoder.finish()?;

    if let StreamCarrier::Wrapped {
        frame,
        chain_len_at,
    } = &stream.carrier
    {
        let size = u32::try_from(compressed.len()).map_err(|_| {
            cadmpeg_core::CodecError::malformed(
                "SLDPRT sketch compressed member exceeds its size field",
            )
        })?;
        let at = frame.start + crate::layout::parasolid_chain_frame_header::ZLIB_MEMBER_SIZE;
        if payload.get(at..at + 4).is_none() {
            return Err(cadmpeg_core::CodecError::malformed(
                "SLDPRT sketch frame size is missing",
            ));
        }
        edits.sizes.insert(at, size);
        if let Some(at) = *chain_len_at {
            // Several frames can contribute to the same chain length.
            let old = edits
                .sizes
                .get(&at)
                .copied()
                .or_else(|| cadmpeg_core::decode::View::u32_le_at(payload, at))
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("SLDPRT sketch chain length is missing")
                })?;
            let length = u64::from(old)
                .checked_sub(cadmpeg_core::decode::u64_from_index(span.len()))
                .and_then(|len| len.checked_add(u64::from(size)))
                .and_then(|len| u32::try_from(len).ok())
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "SLDPRT sketch chain exceeds its length field",
                    )
                })?;
            edits.sizes.insert(at, length);
        }
    }
    edits.ranges.push((span, compressed));
    Ok(())
}

fn patch_direct_nurbs(
    body: &mut [u8],
    request: &CurvePatch,
    curve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
) -> Result<(), cadmpeg_core::CodecError> {
    let curve = curve
        .lift(|point| {
            lift_point(
                point,
                request.origin.get(),
                request.u_axis.get(),
                request.v_axis,
            )
        })
        .map_err(|error| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch NURBS lift is invalid: {error}"
            ))
        })?;
    if !crate::brep::patch::patch_nurbs_by_xmt(body, request.carrier_attr, &curve)? {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch NURBS edit changes native storage shape".into(),
        ));
    }
    Ok(())
}

fn patch_direct_ellipse(
    body: &mut [u8],
    request: &CurvePatch,
    ellipse: &PatchEllipse,
) -> Result<(), cadmpeg_core::CodecError> {
    let axis = match crate::brep::patch::curve_by_xmt(body, request.carrier_attr) {
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))) => {
            *ellipse_curve.frame().axis()
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))) => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch carrier family changed".into(),
            ));
        }
        _ => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch analytic carrier is missing".into(),
            ));
        }
    };
    let PatchEllipse {
        center,
        major_angle,
        radii,
        ..
    } = *ellipse;
    let center_3d = lift_point(
        center.get(),
        request.origin.get(),
        request.u_axis.get(),
        request.v_axis,
    );
    let major_angle_value = major_angle.get();
    let u_axis = request.u_axis.get();
    let major_direction = Vector3::new(
        u_axis.x * major_angle_value.cos() + request.v_axis.x * major_angle_value.sin(),
        u_axis.y * major_angle_value.cos() + request.v_axis.y * major_angle_value.sin(),
        u_axis.z * major_angle_value.cos() + request.v_axis.z * major_angle_value.sin(),
    );
    let frame = cadmpeg_ir::units::UnitVector3::new(major_direction)
        .and_then(|major_direction| {
            cadmpeg_ir::units::OrthonormalFrame3::from_units(axis, major_direction)
        })
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "EllipseCurve.axis/major_direction must form an orthonormal frame",
            )
        })?;
    let center_3d = cadmpeg_ir::units::FinitePoint3::new(center_3d)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("EllipseCurve.center must be finite"))?;
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::new(center_3d, frame, radii),
    ));
    let (_, values) = cadmpeg_parasolid::xt::encode::curve_values(
        &curve,
        0.001,
        crate::writer::XT_PRODUCT_LABEL,
    )?;
    if !crate::brep::patch::patch_curve_values(body, request.carrier_attr, &values) {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT sketch ellipse carrier cannot be patched".into(),
        ));
    }
    Ok(())
}

fn polar(radius: f64, angle: f64) -> Point2 {
    Point2::new(radius * angle.cos(), radius * angle.sin())
}

fn offset_point(origin: Point2, delta: Point2) -> Point2 {
    Point2::new(origin.u + delta.u, origin.v + delta.v)
}
