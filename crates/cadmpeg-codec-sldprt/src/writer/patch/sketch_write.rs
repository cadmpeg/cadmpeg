//! Sketch record patching in native streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::{design::ids::SketchId, geometry::analytic::OrderedMajorRadius};
use std::collections::BTreeMap;
use std::io::Write;

use crate::brep::patch::{same_point, StreamPatch};
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::design_read::DesignRead;
use crate::stored::IR_TO_NATIVE;

pub(super) fn patch_line_profile(
    read: &DesignRead,
    previous: &[(usize, SketchGeometry)],
    id: &SketchId,
    native: &mut crate::native::SldprtNative,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: Option<&crate::container::ContainerScan<'_>>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut requested = BTreeMap::<(usize, u32), (Point3, Point3)>::new();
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
    let mut request = |reference: &str, old: Point2, new: Point2| {
        let (stream, attr) = parse_point_ref(reference)?;
        let old = lift_point(old, origin.get(), u_axis.get(), v_axis);
        let new = lift_point(new, origin.get(), u_axis.get(), v_axis);
        match requested.insert((stream, attr), (old, new)) {
            Some((prev_old, prev_new))
                if !same_point(prev_new, new) || !same_point(prev_old, old) =>
            {
                Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT shared sketch point {reference} has conflicting positions"
                )))
            }
            _ => Ok(()),
        }
    };
    for (at, entity) in read
        .sketch_entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| entity.sketch == sketch.id)
    {
        let lacks_references = || {
            cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT sketch entity {} lacks its endpoint references",
                entity.id()
            ))
        };
        let old_geometry = previous
            .iter()
            .find(|(index, _)| *index == at)
            .map_or(&entity.geometry, |(_, geometry)| geometry);
        let geometry = entity.geometry.definition();
        if let (
            SketchGeometryDefinition::Point { position },
            SketchGeometryDefinition::Point {
                position: old_position,
            },
        ) = (geometry, old_geometry.definition())
        {
            let point = entity.endpoint_refs.first().ok_or_else(lacks_references)?;
            request(point, old_position.get(), position.get())?;
            continue;
        }
        let [start, end] = entity.endpoint_refs.as_slice() else {
            return Err(lacks_references());
        };
        let (old, geometry) = match (old_geometry.definition(), geometry) {
            (
                SketchGeometryDefinition::Line {
                    start: old_start,
                    end: old_end,
                },
                SketchGeometryDefinition::Line {
                    start: start_point,
                    end: end_point,
                },
            ) => {
                request(start, old_start.get(), start_point.get())?;
                request(end, old_end.get(), end_point.get())?;
                continue;
            }
            _ => (
                PatchCurve::try_from(old_geometry)?,
                PatchCurve::try_from(&entity.geometry)?,
            ),
        };
        let geometry_ref = entity.geometry_ref.as_deref().ok_or_else(|| {
            cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch curve lacks native carrier provenance".into(),
            )
        })?;
        let (stream, carrier_attr) = parse_point_ref(geometry_ref)?;
        if let (Some([old_start, old_end]), Some([start_point, end_point])) =
            (old_geometry.edge_ends(), entity.geometry.edge_ends())
        {
            request(start, old_start, start_point)?;
            request(end, old_end, end_point)?;
        }
        streams.entry(stream).or_default().curves.push(CurvePatch {
            carrier_attr,
            old,
            geometry,
            origin,
            u_axis,
            v_axis,
        });
    }
    for ((stream, attr), (old, new)) in requested {
        streams
            .entry(stream)
            .or_default()
            .points
            .push((attr, old, new));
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
        let end = at.checked_add(4).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("SLDPRT sketch frame size offset overflow")
        })?;
        let slot = payload.get_mut(at..end).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("SLDPRT sketch frame size is missing")
        })?;
        slot.copy_from_slice(&size.to_le_bytes());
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

#[derive(Default)]
struct StreamPatches {
    points: Vec<(u32, Point3, Point3)>,
    curves: Vec<CurvePatch>,
}

enum PatchCurve {
    Circle {
        center: FinitePoint2,
        radius: PositiveLength,
    },
    Ellipse(PatchEllipse),
    Nurbs(cadmpeg_ir::geometry::pcurve::PcurveNurbs),
}

struct PatchEllipse {
    center: FinitePoint2,
    major_angle: Angle,
    radii: OrderedMajorRadius,
}

impl TryFrom<&SketchGeometry> for PatchCurve {
    type Error = cadmpeg_core::CodecError;

    fn try_from(geometry: &SketchGeometry) -> Result<Self, Self::Error> {
        match geometry.definition() {
            SketchGeometryDefinition::Circle { center, radius }
            | SketchGeometryDefinition::Arc { center, radius, .. } => Ok(Self::Circle {
                center: *center,
                radius: *radius,
            }),
            SketchGeometryDefinition::Ellipse {
                center,
                major_angle,
                radii,
                ..
            } => Ok(Self::Ellipse(PatchEllipse {
                center: *center,
                major_angle: *major_angle,
                radii: OrderedMajorRadius::new(radii.major(), radii.minor()).ok_or_else(|| {
                    CodecError::malformed("SLDPRT sketch ellipse radii are out of order")
                })?,
            })),
            SketchGeometryDefinition::Nurbs { curve } => Ok(Self::Nurbs(curve.clone())),
            _ => Err(cadmpeg_core::CodecError::NotImplemented(
                "SLDPRT sketch write-back does not support this curve family".into(),
            )),
        }
    }
}

struct CurvePatch {
    carrier_attr: u32,
    old: PatchCurve,
    geometry: PatchCurve,
    origin: cadmpeg_ir::scalar::FinitePoint3,
    u_axis: cadmpeg_ir::scalar::FiniteVector3,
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

fn lift_circle(
    request: &CurvePatch,
    frame: cadmpeg_ir::scalar::OrthonormalFrame3,
    center_2d: FinitePoint2,
    radius: PositiveLength,
) -> Result<CurveGeometry, cadmpeg_core::CodecError> {
    let center = cadmpeg_ir::scalar::FinitePoint3::new(lift_point(
        center_2d.get(),
        request.origin.get(),
        request.u_axis.get(),
        request.v_axis,
    ))
    .ok_or_else(|| cadmpeg_core::CodecError::malformed("CircleCurve.center must be finite"))?;
    Ok(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::new(center, frame, radius),
    )))
}

fn patch_direct_curve_body(
    patch: &mut StreamPatch<'_>,
    request: &CurvePatch,
) -> Result<(), cadmpeg_core::CodecError> {
    let (center_2d, radius, old_center, old_radius) = match (&request.geometry, &request.old) {
        (
            PatchCurve::Circle { center, radius },
            PatchCurve::Circle {
                center: old_center,
                radius: old_radius,
            },
        ) => (*center, *radius, *old_center, *old_radius),
        (PatchCurve::Ellipse(ellipse), PatchCurve::Ellipse(old)) => {
            return patch_direct_ellipse(patch, request, old, ellipse);
        }
        (PatchCurve::Nurbs(curve), _) => return patch_direct_nurbs(patch, request, curve),
        _ => {
            return Err(cadmpeg_core::CodecError::Malformed(
                "SLDPRT sketch carrier family changed".into(),
            ));
        }
    };
    let frame = match patch.curve(request.carrier_attr) {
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
    let old_curve = lift_circle(request, frame, old_center, old_radius)?;
    let curve = lift_circle(request, frame, center_2d, radius)?;
    let values = cadmpeg_parasolid::xt::encode::curve_values(
        &curve,
        IR_TO_NATIVE,
        crate::writer::XT_PRODUCT_LABEL,
    )?;
    if !patch.curve_values(request.carrier_attr, &old_curve, &values) {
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
        let mut patch = StreamPatch::new(bytes);
        for (attr, old, new) in &patches.points {
            if !patch.point(*attr, *old, *new) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT sketch point {attr} is missing or changed"
                )));
            }
        }
        patches
            .curves
            .iter()
            .try_for_each(|request| patch_direct_curve_body(&mut patch, request))
    };

    let span = match &stream.carrier {
        StreamCarrier::Direct => {
            let start = stream.offset;
            let end = stream
                .offset
                .checked_add(stream.payload.len())
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "SLDPRT direct sketch stream offset overflow",
                    )
                })?;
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
            let body_start = frame
                .start
                .checked_add(crate::layout::parasolid_chain_frame_header::LEN)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "SLDPRT sketch frame header offset overflow",
                    )
                })?;
            body_start..frame.end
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
        let at = frame
            .start
            .checked_add(crate::layout::parasolid_chain_frame_header::ZLIB_MEMBER_SIZE)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("SLDPRT sketch frame size offset overflow")
            })?;
        if at
            .checked_add(4)
            .and_then(|end| payload.get(at..end))
            .is_none()
        {
            return Err(cadmpeg_core::CodecError::malformed(
                "SLDPRT sketch frame size is missing",
            ));
        }
        edits.sizes.insert(at, size);
        if let Some(at) = *chain_len_at {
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
    patch: &mut StreamPatch<'_>,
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
    if !patch.nurbs(request.carrier_attr, &curve)? {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch NURBS edit changes native storage shape".into(),
        ));
    }
    Ok(())
}

fn lift_ellipse(
    request: &CurvePatch,
    axis: cadmpeg_ir::scalar::UnitVector3,
    ellipse: &PatchEllipse,
) -> Result<CurveGeometry, cadmpeg_core::CodecError> {
    let PatchEllipse {
        center,
        major_angle,
        radii,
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
    let frame = cadmpeg_ir::scalar::UnitVector3::new(major_direction)
        .and_then(|major_direction| {
            cadmpeg_ir::scalar::OrthonormalFrame3::from_units(axis, major_direction)
        })
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "EllipseCurve.axis/major_direction must form an orthonormal frame",
            )
        })?;
    let center_3d = cadmpeg_ir::scalar::FinitePoint3::new(center_3d)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("EllipseCurve.center must be finite"))?;
    Ok(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::new(center_3d, frame, radii),
    )))
}

fn patch_direct_ellipse(
    patch: &mut StreamPatch<'_>,
    request: &CurvePatch,
    old: &PatchEllipse,
    ellipse: &PatchEllipse,
) -> Result<(), cadmpeg_core::CodecError> {
    let axis = match patch.curve(request.carrier_attr) {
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
    let old_curve = lift_ellipse(request, axis, old)?;
    let curve = lift_ellipse(request, axis, ellipse)?;
    let values = cadmpeg_parasolid::xt::encode::curve_values(
        &curve,
        IR_TO_NATIVE,
        crate::writer::XT_PRODUCT_LABEL,
    )?;
    if !patch.curve_values(request.carrier_attr, &old_curve, &values) {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT sketch ellipse carrier cannot be patched".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::patch_line_profile;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use crate::design_read::DesignRead;
    use crate::test_support::parasolid::{parasolid_with_body, triangle_body, BODY_SCHEMA};
    use crate::test_support::records::feature_lane;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn a_free_point_with_its_one_reference_does_not_refuse_the_sketch() {
        let entity = |id: &str, geometry, points: &[u32]| {
            SketchEntity::new(
                mint(id),
                mint("synthetic:test:sketch#free-point"),
                SketchGeometry::try_from(geometry).unwrap(),
            )
            .with_endpoint_refs(points.iter().map(|at| format!("0:point#{at}")).collect())
        };
        let read = DesignRead {
            sketches: vec![Sketch {
                id: mint("synthetic:test:sketch#free-point"),
                name: None,
                configuration: None,
                placement: SketchPlacement::try_resolved(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                profiles: SketchProfiles::try_from(Vec::new()).unwrap(),
                native_ref: Some("lane#0".into()),
            }],
            sketch_entities: vec![
                entity(
                    "synthetic:test:entity#line",
                    SketchGeometryDefinition::Line {
                        start: Point2::new(250.0, 0.0),
                        end: Point2::new(1000.0, 0.0),
                    },
                    &[60, 61],
                ),
                entity(
                    "synthetic:test:entity#point",
                    SketchGeometryDefinition::Point {
                        position: Point2::new(0.0, 1000.0),
                    },
                    &[62],
                ),
            ],
            ..DesignRead::default()
        };
        let payload = parasolid_with_body("feature input sketch", BODY_SCHEMA, &triangle_body());
        let mut native = crate::native::SldprtNative {
            feature_input_lanes: vec![feature_lane("lane#0", payload)],
            ..Default::default()
        };
        let previous = [(
            0,
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(1000.0, 0.0),
            })
            .unwrap(),
        )];
        patch_line_profile(
            &read,
            &previous,
            &read.sketches[0].id,
            &mut native,
            &cadmpeg_core::decode::test_support::service_decode_context(),
            None,
        )
        .unwrap();
        let written = &native.feature_input_lanes[0].native_payload;
        assert!(written
            .windows(8)
            .any(|bytes| bytes == 0.25_f64.to_be_bytes()));
    }
}
