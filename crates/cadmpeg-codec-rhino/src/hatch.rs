// SPDX-License-Identifier: Apache-2.0
//! Bounded hatch payload decoding.

use crate::loss::Diagnostics;
use std::ops::Range;

use crate::mesh::MeshExpand;

use crate::chunks::{checked_count_bytes, chunk_at, ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::{
    parse_class_wrapper, userdata_records, ClassUserdata, UserdataDescriptor, UserdataSource,
};
use crate::curves::DecodedGeometry;
use crate::decoded_curve::DecodedCurve;
use crate::geometry_error::GeometryError;
use crate::settings::{scaled_coordinate, MillimeterScale, Plane};
use crate::wire::Uuid;
use cadmpeg_core::decode::collect::ExactVec;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

pub(crate) const CLASS: Uuid = Uuid::from_canonical([
    0x05, 0x59, 0x73, 0x3b, 0x53, 0x32, 0x49, 0xd1, 0xa9, 0x36, 0x05, 0x32, 0xac, 0x76, 0xad, 0xe5,
]);
// resource-cap: MAX_LOOPS = 2
const MAX_LOOPS: usize = 1 << 20;
pub(crate) const V5_HATCH_EXTRA: Uuid = Uuid::from_canonical([
    0x3f, 0xf7, 0x00, 0x7c, 0x3d, 0x04, 0x46, 0x3f, 0x84, 0xe3, 0x13, 0x2a, 0xce, 0xb9, 0x10, 0x62,
]);
pub(crate) const GRADIENT_COLOR_DATA: Uuid = Uuid::from_canonical([
    0x0c, 0x1a, 0xd6, 0x13, 0x4e, 0xfa, 0x4f, 0x47, 0xa1, 0x47, 0x4d, 0x79, 0xd7, 0x7f, 0xcb, 0x0c,
]);
const ANONYMOUS: u32 = 0x4000_8000;
// resource-cap: MAX_GRADIENT_STOPS = 2
const MAX_GRADIENT_STOPS: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopKind {
    Outer,
    Inner,
}

#[derive(Debug, Clone)]
pub(crate) struct HatchLoop {
    pub(crate) kind: LoopKind,
    pub(crate) curve: DecodedCurve,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GradientColorStop {
    pub(crate) color: [u8; 4],
    pub(crate) position: FiniteReal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GradientKind {
    None,
    Linear,
    Radial,
    LinearDisabled,
    RadialDisabled,
}

impl GradientKind {
    pub(crate) fn value(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Linear => 1,
            Self::Radial => 2,
            Self::LinearDisabled => 3,
            Self::RadialDisabled => 4,
        }
    }

    fn from_value(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Linear),
            2 => Some(Self::Radial),
            3 => Some(Self::LinearDisabled),
            4 => Some(Self::RadialDisabled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gradient {
    pub(crate) kind: GradientKind,
    pub(crate) start: Option<[FiniteReal; 3]>,
    pub(crate) end: Option<[FiniteReal; 3]>,
    pub(crate) repeat: FiniteReal,
    pub(crate) colors: Vec<GradientColorStop>,
}

#[derive(Debug, Clone)]
pub(crate) struct Hatch {
    pub(crate) plane: Plane,
    pub(crate) pattern_scale: PositiveReal,
    pub(crate) pattern_rotation: FiniteReal,
    pub(crate) pattern_index: i32,
    pub(crate) loops: Vec<HatchLoop>,
    pub(crate) basepoint: Option<[FiniteReal; 2]>,
    pub(crate) gradient: Option<Gradient>,
    pub(crate) warnings: Diagnostics,
}

pub(crate) fn decode(
    expand: MeshExpand<'_>,
    range: Range<usize>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Hatch, GeometryError> {
    let data = expand.data();
    let mut body = expand
        .root()
        .child(range.start, range.end)
        .ok_or_else(|| GeometryError::malformed(range.start, "hatch body out of range"))?;

    let version_offset = body.position();
    let version = body.req_u8()?;
    let (major, minor) = (version >> 4, version & 0x0f);
    if major != 1 {
        return Err(GeometryError::UnsupportedVersion {
            offset: version_offset,
            message: format!("unsupported hatch version {major}.{minor}"),
        });
    }
    let mut reader = BoundedReader::new(data, body.position(), range.end)?;
    let plane = crate::settings::plane(&mut reader)?;
    body.skip(reader.position() - body.position())
        .ok_or_else(|| GeometryError::malformed(body.position(), "hatch plane overruns body"))?;
    let scale_offset = body.position();
    let pattern_scale = FiniteReal::new(body.req_f64_le()?).ok_or_else(|| {
        GeometryError::malformed(scale_offset, "hatch pattern scale is not finite")
    })?;
    let pattern_scale = PositiveReal::from_finite(pattern_scale).ok_or_else(|| {
        GeometryError::malformed(scale_offset, "hatch pattern scale is not positive")
    })?;
    let rotation_offset = body.position();
    let pattern_rotation = FiniteReal::new(body.req_f64_le()?).ok_or_else(|| {
        GeometryError::malformed(rotation_offset, "hatch pattern rotation is not finite")
    })?;
    let pattern_index = body.req_i32_le()?;

    let count_offset = body.position();
    let signed_count = body.req_i32_le()?;
    let Ok(count) = usize::try_from(signed_count) else {
        return Err(FramingError::Overflow {
            offset: count_offset,
        }
        .into());
    };
    if count > MAX_LOOPS {
        return Err(GeometryError::undecoded(
            count_offset,
            "hatch loop count exceeds cap",
        ));
    }
    let loop_bound = body
        .counted(cadmpeg_core::decode::u64_from_index(count), 5)
        .ok_or_else(|| {
            GeometryError::malformed(count_offset, "hatch loop count exceeds remaining window")
        })?;
    let mut loops = ExactVec::<HatchLoop>::new(loop_bound);
    let mut warnings = Diagnostics::new();
    for loop_index in 0..count {
        let loop_offset = body.position();
        let loop_version = body.req_u8()?;
        if loop_version >> 4 != 1 {
            return Err(GeometryError::UnsupportedVersion {
                offset: loop_offset,
                message: format!(
                    "unsupported hatch loop {loop_index} of {count} version {}.{}",
                    loop_version >> 4,
                    loop_version & 0x0f
                ),
            });
        }
        let kind = match body.req_i32_le()? {
            0 => LoopKind::Outer,
            1 => LoopKind::Inner,
            _ => {
                return Err(GeometryError::malformed(
                    loop_offset + 1,
                    "invalid hatch loop type",
                ))
            }
        };
        let wrapper_offset = body.position();
        let wrapper = chunk_at(data, wrapper_offset, range.end, archive, false)?;
        let mut loop_warnings = Diagnostics::new();
        let class = parse_class_wrapper(
            data,
            wrapper_offset..wrapper.next_offset(),
            archive,
            &mut loop_warnings,
        )?;
        body.skip(wrapper.next_offset() - wrapper_offset)
            .ok_or_else(|| GeometryError::malformed(body.position(), "hatch loop overruns body"))?;
        let decoded = crate::curves::decode_2d(
            expand.ctx(),
            data,
            class.class_uuid,
            class.class_data_range,
            archive,
        )?;
        let DecodedGeometry::Curve { curve } = decoded else {
            return Err(GeometryError::malformed(
                wrapper_offset,
                "hatch loop object is not a curve",
            ));
        };
        if let Err(error) = loops.push(HatchLoop { kind, curve }) {
            return Err(GeometryError::allocation_refused(
                body.position(),
                "hatch",
                &error,
            ));
        }
        warnings.append(&mut loop_warnings);
    }
    let basepoint = if minor >= 2 {
        let offset = body.position();
        Some([
            scaled_coordinate(body.req_f64_le()?, scale).map_err(|unscaled| {
                unscaled.charge(GeometryError::malformed(
                    offset,
                    "scaled hatch basepoint is invalid",
                ))
            })?,
            scaled_coordinate(body.req_f64_le()?, scale).map_err(|unscaled| {
                unscaled.charge(GeometryError::malformed(
                    offset,
                    "scaled hatch basepoint is invalid",
                ))
            })?,
        ])
    } else {
        None
    };
    body.skip(body.remaining())
        .ok_or_else(|| GeometryError::malformed(body.position(), "hatch suffix is out of range"))?;
    let loops = match loops.finish() {
        Ok(loops) => loops,
        Err(error) => {
            return Err(GeometryError::allocation_refused(
                body.position(),
                "hatch",
                &error,
            ))
        }
    };
    Ok(Hatch {
        plane,
        pattern_scale,
        pattern_rotation,
        pattern_index,
        loops,
        basepoint,
        gradient: None,
        warnings,
    })
}

pub(crate) fn apply_userdata(
    data: &[u8],
    userdata: &[UserdataDescriptor],
    scale: MillimeterScale,
    archive: ArchiveVersion,
    hatch: &mut Hatch,
) -> Result<(), Vec<GeometryError>> {
    let mut last_basepoint = None;
    let mut errors = Vec::new();
    let mut first_gradient = None;
    for extra in userdata_records(
        userdata,
        V5_HATCH_EXTRA,
        V5_HATCH_EXTRA,
        UserdataSource::Any,
    ) {
        match parse_userdata(data, extra, archive, scale) {
            Ok(basepoint) => last_basepoint = Some(basepoint),
            Err(error) => errors.push(error),
        }
    }
    if let Some(extra) = userdata_records(
        userdata,
        GRADIENT_COLOR_DATA,
        GRADIENT_COLOR_DATA,
        UserdataSource::Any,
    )
    .next()
    {
        match parse_gradient_userdata(data, extra, scale, archive) {
            Ok(gradient) => {
                first_gradient = Some(gradient);
            }
            Err(error) => errors.push(error),
        }
    }
    if let Some(basepoint) = last_basepoint {
        hatch.basepoint = Some(basepoint);
    }
    if let Some(gradient) = first_gradient {
        hatch.gradient = Some(gradient);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn parse_gradient_userdata(
    data: &[u8],
    extra: &ClassUserdata,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Gradient, GeometryError> {
    let outer = chunk_at(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
        false,
    )?;
    if outer.typecode != ANONYMOUS || outer.short() {
        return Err(GeometryError::malformed(
            outer.header_start,
            "gradient userdata payload is not an anonymous chunk",
        ));
    }
    let mut reader = crate::chunks::BoundedReader::new(data, outer.body().start, outer.body().end)?;
    let version_offset = reader.position();
    let major = reader.i32()?;
    let minor = reader.i32()?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: version_offset,
            message: format!("unsupported gradient userdata version {major}.{minor}"),
        });
    }
    let gradient_type_offset = reader.position();
    let gradient_type = GradientKind::from_value(reader.i32()?)
        .ok_or_else(|| GeometryError::malformed(gradient_type_offset, "invalid gradient type"))?;
    let start = gradient_point(&mut reader, scale, "gradient start point")?;
    let end = gradient_point(&mut reader, scale, "gradient end point")?;
    let repeat_offset = reader.position();
    let repeat = FiniteReal::new(reader.f64()?)
        .ok_or_else(|| GeometryError::malformed(repeat_offset, "gradient repeat is not finite"))?;
    let count_offset = reader.position();
    let count = reader.i32()?;
    checked_count_bytes(
        count,
        1,
        reader.remaining(),
        MAX_GRADIENT_STOPS,
        count_offset,
    )?;
    let count = usize::try_from(count).map_err(|_| FramingError::Overflow {
        offset: count_offset,
    })?;
    let mut colors = Vec::new();
    for index in 0..count {
        let stop_offset = reader.position();
        let stop = chunk_at(data, stop_offset, outer.body().end, archive, false)?;
        if stop.typecode != ANONYMOUS || stop.short() {
            return Err(GeometryError::malformed(
                stop_offset,
                format!("gradient color stop {index} is not an anonymous chunk"),
            ));
        }
        let mut stop_reader =
            crate::chunks::BoundedReader::new(data, stop.body().start, stop.body().end)?;
        let stop_version_offset = stop_reader.position();
        let stop_major = stop_reader.i32()?;
        let stop_minor = stop_reader.i32()?;
        if stop_major != 1 || stop_minor < 0 {
            return Err(GeometryError::UnsupportedVersion {
                offset: stop_version_offset,
                message: format!(
                    "unsupported gradient color stop version {stop_major}.{stop_minor}"
                ),
            });
        }
        let color = stop_reader.array::<4>()?;
        let position_offset = stop_reader.position();
        let position = FiniteReal::new(stop_reader.f64()?).ok_or_else(|| {
            GeometryError::malformed(
                position_offset,
                "gradient color stop position is not finite",
            )
        })?;
        stop_reader.skip_remaining()?;
        reader.skip(stop.next_offset() - reader.position())?;
        colors.push(GradientColorStop { color, position });
    }
    reader.skip_remaining()?;
    Ok(Gradient {
        kind: gradient_type,
        start,
        end,
        repeat,
        colors,
    })
}

fn gradient_point(
    reader: &mut crate::chunks::BoundedReader<'_>,
    scale: MillimeterScale,
    label: &str,
) -> Result<Option<[FiniteReal; 3]>, GeometryError> {
    let offset = reader.position();
    let values = [reader.f64()?, reader.f64()?, reader.f64()?];
    if values.into_iter().any(crate::wire::is_unset) {
        return Ok(None);
    }
    let invalid = || GeometryError::malformed(offset, format!("{label} is invalid"));
    let [x, y, z] = values.map(|value| crate::settings::scaled_coordinate(value, scale));
    Ok(Some([
        x.map_err(|unscaled| unscaled.charge(invalid()))?,
        y.map_err(|unscaled| unscaled.charge(invalid()))?,
        z.map_err(|unscaled| unscaled.charge(invalid()))?,
    ]))
}

fn parse_userdata(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    scale: MillimeterScale,
) -> Result<[FiniteReal; 2], GeometryError> {
    let payload = chunk_at(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
        false,
    )?;
    if payload.typecode != ANONYMOUS || payload.short() {
        return Err(GeometryError::malformed(
            payload.header_start,
            "V5 hatch userdata payload is not an anonymous chunk",
        ));
    }
    let mut reader =
        crate::chunks::BoundedReader::new(data, payload.body().start, payload.body().end)?;
    let major = reader.i32()?;
    let minor = reader.i32()?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: payload.body().start,
            message: format!("unsupported V5 hatch-extra version {major}.{minor}"),
        });
    }
    reader.take(16)?;
    let basepoint = [
        crate::settings::scaled_coordinate(reader.f64()?, scale).map_err(|unscaled| {
            unscaled.charge(GeometryError::malformed(
                reader.position() - 8,
                "invalid V5 hatch base point",
            ))
        })?,
        crate::settings::scaled_coordinate(reader.f64()?, scale).map_err(|unscaled| {
            unscaled.charge(GeometryError::malformed(
                reader.position() - 8,
                "invalid V5 hatch base point",
            ))
        })?,
    ];
    reader.skip_remaining()?;
    Ok(basepoint)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        apply_userdata, decode, GradientKind, LoopKind, GRADIENT_COLOR_DATA, V5_HATCH_EXTRA,
    };
    use crate::chunks::ArchiveVersion;
    use crate::class_wrapper::{ClassUserdata, UserdataDescriptor};
    use crate::settings::MillimeterScale;
    use crate::test_support::test_archive::{class_wrapper, polyline_payload, POLYLINE_CLASS};
    use crate::wire::Uuid;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::scalar::FiniteReal;

    fn plane_bytes() -> Vec<u8> {
        [
            10.0, 20.0, 30.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, -30.0,
        ]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect()
    }

    pub(crate) fn version_two_hatch_payload() -> Vec<u8> {
        let mut loop_payload = polyline_payload(
            &[
                [0.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
            ],
            &[0.0, 1.0, 2.0, 3.0],
        );
        let end = loop_payload.len();
        loop_payload[end - 4..].copy_from_slice(&2_i32.to_le_bytes());

        let mut payload = vec![0x12];
        payload.extend(plane_bytes());
        payload.extend(2.5_f64.to_le_bytes());
        payload.extend(0.25_f64.to_le_bytes());
        payload.extend(7_i32.to_le_bytes());
        payload.extend(1_i32.to_le_bytes());
        payload.push(0x11);
        payload.extend(0_i32.to_le_bytes());
        payload.extend(class_wrapper(POLYLINE_CLASS, &loop_payload));
        payload.extend(3.0_f64.to_le_bytes());
        payload.extend(4.0_f64.to_le_bytes());
        payload
    }

    pub(crate) fn hatch_record(archive: ArchiveVersion) -> Vec<u8> {
        crate::test_support::test_dump::object_record_with_payload(
            archive,
            0x0001_0000,
            super::CLASS.to_wire(),
            &version_two_hatch_payload(),
        )
    }

    pub(crate) fn assert_stored_frame(
        plane: Option<&cadmpeg_ir::design::options::NativeOption>,
        origin: [f64; 3],
    ) {
        use cadmpeg_ir::math::{Point3, Vector3};
        let Some(cadmpeg_ir::design::options::NativeOption::Frame(frame)) = plane else {
            panic!("a frame: {plane:?}");
        };
        assert_eq!(
            frame.origin.get(),
            Point3::new(origin[0], origin[1], origin[2])
        );
        assert_eq!(*frame.x_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
        assert_eq!(*frame.y_axis.as_raw(), Vector3::new(-1.0, 0.0, 0.0));
        assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn a_hatch_states_its_plane_as_a_frame_in_millimetres() {
        use crate::test_support::{length_option, native_feature, native_option};
        for unit in [1.0, 25.4, 1000.0] {
            let mut scan = crate::test_support::test_dump::scan_with_objects(&[hatch_record(
                ArchiveVersion::V5,
            )]);
            crate::test_support::test_dump::set_test_units(&mut scan, unit);
            let result = crate::decode::decode_for_test(&scan);
            let hatch = native_feature(result.ir(), "hatch");
            assert_stored_frame(
                native_option(hatch, "plane"),
                [10.0 * unit, 20.0 * unit, 30.0 * unit],
            );
            for (key, stored) in [("basepoint.x", 3.0), ("basepoint.y", 4.0)] {
                assert_eq!(
                    native_option(hatch, key),
                    Some(&length_option(stored * unit))
                );
            }
        }
    }

    fn gradient_userdata_payload(gradient_type: i32, outer_suffix: &[u8]) -> Vec<u8> {
        let mut first_stop = Vec::new();
        first_stop.extend([255, 0, 0, 0]);
        first_stop.extend(0.0_f64.to_le_bytes());
        first_stop.extend([0xaa, 0xbb]);
        let first_stop =
            crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V8, 0, &first_stop);

        let mut second_stop = Vec::new();
        second_stop.extend([0, 0, 255, 0]);
        second_stop.extend(1.0_f64.to_le_bytes());
        let second_stop =
            crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V8, 0, &second_stop);

        let mut body = Vec::new();
        body.extend(gradient_type.to_le_bytes());
        for value in [1.0_f64, 2.0, 3.0, 4.0, 5.0, 6.0, 1.5] {
            body.extend(value.to_le_bytes());
        }
        body.extend(2_i32.to_le_bytes());
        body.extend(first_stop);
        body.extend(second_stop);
        body.extend(outer_suffix);
        crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V8, 0, &body)
    }

    fn gradient_descriptor(payload: &[u8]) -> UserdataDescriptor {
        UserdataDescriptor::Known(ClassUserdata {
            range: 0..payload.len(),
            version: (2, 2),
            class_uuid: GRADIENT_COLOR_DATA,
            item_uuid: GRADIENT_COLOR_DATA,
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: 0..payload.len(),
        })
    }

    #[test]
    fn v5_hatch_extra_supplies_scaled_base_point() {
        let mut payload = version_two_hatch_payload();
        payload[0] = 0x11;
        payload.truncate(payload.len() - 16);
        crate::decode::with_expand_bytes(&payload, |expand| {
            let mut hatch = decode(
                expand,
                0..payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V5,
            )
            .expect("hatch");
            let mut body = Vec::new();
            body.extend([0; 16]);
            body.extend(2.0_f64.to_le_bytes());
            body.extend(3.0_f64.to_le_bytes());
            let extra =
                crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V5, 0, &body);
            let descriptor = UserdataDescriptor::Known(ClassUserdata {
                range: 0..extra.len(),
                version: (2, 2),
                class_uuid: V5_HATCH_EXTRA,
                item_uuid: V5_HATCH_EXTRA,
                copy_count: 0,
                transform_range: 0..0,
                application_uuid: None,
                save_context: None,
                payload_range: 0..extra.len(),
            });
            apply_userdata(
                &extra,
                std::slice::from_ref(&descriptor),
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V5,
                &mut hatch,
            )
            .expect("hatch extra");
            assert_eq!(
                hatch.basepoint.map(|point| point.map(FiniteReal::get)),
                Some([20.0, 30.0])
            );

            let mut wrong_item_descriptor = descriptor.clone();
            let UserdataDescriptor::Known(ClassUserdata { item_uuid, .. }) =
                &mut wrong_item_descriptor
            else {
                panic!("expected known userdata");
            };
            *item_uuid = Uuid::nil();
            let mut wrong_item_hatch = decode(
                expand,
                0..payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V5,
            )
            .expect("hatch");
            apply_userdata(
                &extra,
                std::slice::from_ref(&wrong_item_descriptor),
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V5,
                &mut wrong_item_hatch,
            )
            .expect("wrong hatch-extra item UUID is ignored");
            assert_eq!(wrong_item_hatch.basepoint, None);

            let mut second_body = Vec::new();
            second_body.extend([0; 16]);
            second_body.extend(4.0_f64.to_le_bytes());
            second_body.extend(5.0_f64.to_le_bytes());
            let second = crate::test_support::test_dump::anonymous_chunk(
                ArchiveVersion::V5,
                0,
                &second_body,
            );
            let second_start = extra.len();
            let mut combined = extra.clone();
            combined.extend(second);
            let mut second_descriptor = descriptor.clone();
            let UserdataDescriptor::Known(ClassUserdata {
                range,
                payload_range,
                ..
            }) = &mut second_descriptor
            else {
                panic!("expected known userdata");
            };
            *range = second_start..combined.len();
            *payload_range = second_start..combined.len();
            apply_userdata(
                &combined,
                &[descriptor, second_descriptor],
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V5,
                &mut hatch,
            )
            .expect("duplicate hatch extensions");
            assert_eq!(
                hatch.basepoint.map(|point| point.map(FiniteReal::get)),
                Some([40.0, 50.0])
            );
        });
    }

    #[test]
    fn decodes_version_two_loop_geometry_and_pattern_state() {
        let payload = version_two_hatch_payload();
        let hatch = crate::decode::with_expand_bytes(&payload, |expand| {
            decode(
                expand,
                0..payload.len(),
                crate::test_support::millimeter_scale(10.0),
                ArchiveVersion::V8,
            )
        })
        .expect("required invariant");
        assert_eq!(hatch.pattern_index, 7);
        assert_eq!(hatch.pattern_scale.get(), 2.5);
        assert_eq!(hatch.pattern_rotation.get(), 0.25);
        assert_eq!(
            hatch.basepoint.map(|point| point.map(FiniteReal::get)),
            Some([30.0, 40.0])
        );
        assert_eq!(hatch.loops.len(), 1);
        assert_eq!(hatch.loops[0].kind, LoopKind::Outer);
        assert!(matches!(
            hatch.loops[0].curve.reported_geometry(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        ));
    }

    #[test]
    fn gradient_userdata_reads_source_fields_and_skips_bounded_suffixes() {
        let payload = gradient_userdata_payload(1, &[0xaa, 0xbb]);
        let hatch_payload = version_two_hatch_payload();
        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("hatch");
            apply_userdata(
                &payload,
                &[gradient_descriptor(&payload)],
                crate::test_support::millimeter_scale(2.0),
                ArchiveVersion::V8,
                &mut hatch,
            )
            .expect("gradient userdata");
            let gradient = hatch.gradient.expect("gradient");
            assert_eq!(gradient.kind, GradientKind::Linear);
            assert_eq!(
                gradient.start.map(|point| point.map(FiniteReal::get)),
                Some([2.0, 4.0, 6.0])
            );
            assert_eq!(
                gradient.end.map(|point| point.map(FiniteReal::get)),
                Some([8.0, 10.0, 12.0])
            );
            assert_eq!(gradient.repeat, crate::test_support::finite(1.5));
            assert_eq!(gradient.colors.len(), 2);
            assert_eq!(gradient.colors[0].color, [255, 0, 0, 0]);
            assert_eq!(
                gradient.colors[0].position,
                crate::test_support::finite(0.0)
            );
            assert_eq!(gradient.colors[1].color, [0, 0, 255, 0]);
            assert_eq!(
                gradient.colors[1].position,
                crate::test_support::finite(1.0)
            );
        });
    }

    #[test]
    fn an_unset_gradient_point_is_absent_in_every_unit() {
        let mut payload = gradient_userdata_payload(1, &[]);
        let stored = payload
            .windows(8)
            .position(|window| window == 1.0_f64.to_le_bytes())
            .expect("the start point");
        for coordinate in 0..3 {
            let offset = stored + 8 * coordinate;
            payload[offset..offset + 8]
                .copy_from_slice(&(-1.234_321_012_343_21e308_f64).to_le_bytes());
        }
        let extra = gradient_descriptor(&payload);
        let UserdataDescriptor::Known(extra) = extra else {
            panic!("known userdata");
        };
        for unit in [1.0, 25.4, 1000.0] {
            let gradient = super::parse_gradient_userdata(
                &payload,
                &extra,
                crate::test_support::millimeter_scale(unit),
                ArchiveVersion::V8,
            )
            .expect("gradient");
            assert_eq!(gradient.start, None);
            assert!(gradient.end.is_some());
        }
    }

    #[test]
    fn gradient_userdata_rejects_an_unknown_gradient_type() {
        let payload = gradient_userdata_payload(5, &[]);
        let hatch_payload = version_two_hatch_payload();
        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("hatch");
            assert!(apply_userdata(
                &payload,
                &[gradient_descriptor(&payload)],
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
                &mut hatch,
            )
            .is_err());
            assert!(hatch.gradient.is_none());
        });
    }

    #[test]
    fn gradient_userdata_first_serialized_item_owns_state() {
        let malformed = gradient_userdata_payload(5, &[]);
        let valid = gradient_userdata_payload(1, &[]);
        let hatch_payload = version_two_hatch_payload();

        // Malformed first, valid second: first item owns the state, so no
        // gradient is admitted from the duplicate.
        let mut malformed_first = malformed.clone();
        malformed_first.extend_from_slice(&valid);
        let first_desc = {
            let mut d = gradient_descriptor(&malformed);
            if let UserdataDescriptor::Known(ClassUserdata {
                range,
                payload_range,
                ..
            }) = &mut d
            {
                *range = 0..malformed.len();
                *payload_range = 0..malformed.len();
            }
            d
        };
        let second_desc = {
            let mut d = gradient_descriptor(&valid);
            if let UserdataDescriptor::Known(ClassUserdata {
                range,
                payload_range,
                ..
            }) = &mut d
            {
                *range = malformed.len()..malformed_first.len();
                *payload_range = malformed.len()..malformed_first.len();
            }
            d
        };

        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("hatch");
            assert!(apply_userdata(
                &malformed_first,
                &[first_desc, second_desc],
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
                &mut hatch,
            )
            .is_err());
            assert!(hatch.gradient.is_none());
        });

        // Valid first, malformed second: first item owns the state and supplies
        // the typed gradient; the duplicate is ignored.
        let mut valid_first = valid.clone();
        valid_first.extend_from_slice(&malformed);
        let first_desc = {
            let mut d = gradient_descriptor(&valid);
            if let UserdataDescriptor::Known(ClassUserdata {
                range,
                payload_range,
                ..
            }) = &mut d
            {
                *range = 0..valid.len();
                *payload_range = 0..valid.len();
            }
            d
        };
        let second_desc = {
            let mut d = gradient_descriptor(&malformed);
            if let UserdataDescriptor::Known(ClassUserdata {
                range,
                payload_range,
                ..
            }) = &mut d
            {
                *range = valid.len()..valid_first.len();
                *payload_range = valid.len()..valid_first.len();
            }
            d
        };

        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("hatch");
            assert!(apply_userdata(
                &valid_first,
                &[first_desc, second_desc],
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
                &mut hatch,
            )
            .is_ok());
            assert_eq!(
                hatch.gradient.as_ref().map(|g| g.kind),
                Some(GradientKind::Linear)
            );
        });
    }

    #[test]
    fn hatch_extra_rejects_unsupported_version_variant() {
        let mut body = Vec::new();
        body.extend([0; 16]);
        body.extend(1.0_f64.to_le_bytes());
        body.extend(2.0_f64.to_le_bytes());
        let extra = crate::test_support::test_dump::versioned_anonymous_chunk(
            ArchiveVersion::V5,
            2,
            0,
            &body,
        );
        let desc = UserdataDescriptor::Known(ClassUserdata {
            range: 0..extra.len(),
            version: (2, 2),
            class_uuid: V5_HATCH_EXTRA,
            item_uuid: V5_HATCH_EXTRA,
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: 0..extra.len(),
        });
        let hatch_payload = version_two_hatch_payload();
        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V5,
            )
            .expect("hatch");
            let errors = apply_userdata(
                &extra,
                &[desc],
                MillimeterScale::IDENTITY,
                ArchiveVersion::V5,
                &mut hatch,
            )
            .expect_err("major 2 rejected");
            assert!(
                matches!(
                    errors.as_slice(),
                    [crate::geometry_error::GeometryError::UnsupportedVersion { .. }]
                ),
                "{errors:?}"
            );
        });
    }

    #[test]
    fn gradient_userdata_rejects_negative_minor_version() {
        let mut body = Vec::new();
        body.extend(1_i32.to_le_bytes());
        for value in [1.0_f64, 2.0, 3.0, 4.0, 5.0, 6.0, 1.5] {
            body.extend(value.to_le_bytes());
        }
        body.extend(0_i32.to_le_bytes());
        let payload = crate::test_support::test_dump::versioned_anonymous_chunk(
            ArchiveVersion::V8,
            1,
            -1,
            &body,
        );
        let hatch_payload = version_two_hatch_payload();
        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("hatch");
            let errors = apply_userdata(
                &payload,
                &[gradient_descriptor(&payload)],
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
                &mut hatch,
            )
            .expect_err("negative minor rejected");
            assert!(
                matches!(
                    errors.as_slice(),
                    [crate::geometry_error::GeometryError::UnsupportedVersion { .. }]
                ),
                "{errors:?}"
            );
        });
    }

    #[test]
    fn duplicate_gradient_userdata_charges_duplicate_record_resolved() {
        let archive = ArchiveVersion::V8;
        let first = crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
            archive,
            GRADIENT_COLOR_DATA.to_wire(),
            GRADIENT_COLOR_DATA.to_wire(),
            80,
            0,
            &gradient_userdata_payload(1, &[]),
        );
        let second = crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
            archive,
            GRADIENT_COLOR_DATA.to_wire(),
            GRADIENT_COLOR_DATA.to_wire(),
            80,
            0,
            &gradient_userdata_payload(2, &[]),
        );
        let mut userdata = first;
        userdata.extend(second);
        let record = crate::test_support::test_dump::object_record_with_class_userdata(
            archive,
            1,
            super::CLASS.to_wire(),
            &version_two_hatch_payload(),
            &userdata,
        );
        let mut scan = crate::test_support::test_dump::scan_with_objects(&[record]);
        crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
        let result = crate::decode::decode_for_test(&scan);
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()
            }),
            "{:?}",
            result.report().losses
        );
    }

    #[test]
    fn gradient_userdata_requires_matching_item_uuid() {
        let archive = ArchiveVersion::V8;
        let payload = gradient_userdata_payload(1, &[]);
        let wrong_item =
            crate::test_support::test_dump::class_userdata_v2_with_class_and_item_direct_payload(
                archive,
                GRADIENT_COLOR_DATA.to_wire(),
                [0x55; 16],
                GRADIENT_COLOR_DATA.to_wire(),
                80,
                0,
                &payload,
            );
        let matching = crate::test_support::test_dump::class_userdata_v2_with_direct_payload(
            archive,
            GRADIENT_COLOR_DATA.to_wire(),
            GRADIENT_COLOR_DATA.to_wire(),
            80,
            0,
            &payload,
        );

        let hatch_payload = version_two_hatch_payload();
        let wrong_desc = UserdataDescriptor::Known(ClassUserdata {
            range: 0..payload.len(),
            version: (2, 2),
            class_uuid: GRADIENT_COLOR_DATA,
            item_uuid: Uuid::from_wire([0x55; 16]),
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: 0..payload.len(),
        });
        crate::decode::with_expand_bytes(&hatch_payload, |expand| {
            let mut hatch = decode(
                expand,
                0..hatch_payload.len(),
                MillimeterScale::IDENTITY,
                archive,
            )
            .expect("hatch");
            apply_userdata(
                &payload,
                &[wrong_desc],
                MillimeterScale::IDENTITY,
                archive,
                &mut hatch,
            )
            .expect("mismatched item UUID ignored");
            assert!(hatch.gradient.is_none());
        });

        let mut userdata = wrong_item;
        userdata.extend(matching);
        let record = crate::test_support::test_dump::object_record_with_class_userdata(
            archive,
            1,
            super::CLASS.to_wire(),
            &hatch_payload,
            &userdata,
        );
        let mut scan = crate::test_support::test_dump::scan_with_objects(&[record]);
        crate::test_support::test_dump::set_test_units(&mut scan, 1.0);
        let result = crate::decode::decode_for_test(&scan);
        assert!(
            !result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::DuplicateRecordResolved.kind()
            }),
            "{:?}",
            result.report().losses
        );
    }
}
