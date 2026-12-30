// SPDX-License-Identifier: Apache-2.0
//! Modern Rhino dimension payload decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod pmi;

pub(crate) use pmi::{project, Site};

use crate::loss::Diagnostics;
use std::ops::Range;

use crate::chunks::{ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::{
    next_class_wrapper, userdata_records, ClassUserdata, UserdataDescriptor, UserdataSource,
};
use crate::settings::{
    plane, read_scaled_length, scaled_coordinate, utf16_retained, CoordinateLane, MillimeterScale,
    Plane,
};
use crate::wire::{read_finite_array, uuid, Uuid};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveAngle, PositiveReal};

pub(crate) const V5_DIM_EXTRA: Uuid = Uuid::from_canonical([
    0x8a, 0xd5, 0xb9, 0xfc, 0x0d, 0x5c, 0x47, 0xfb, 0xad, 0xfd, 0x74, 0xc2, 0x8b, 0x6f, 0x66, 0x1e,
]);
pub(crate) const V5_ANGULAR_EXTRA: Uuid = Uuid::from_canonical([
    0xa6, 0x8b, 0x15, 0x1f, 0xc7, 0x78, 0x4a, 0x6e, 0xbc, 0xb4, 0x23, 0xdd, 0xd1, 0x83, 0x56, 0x77,
]);
pub(crate) const LINEAR: Uuid = Uuid::from_canonical([
    0xe5, 0x50, 0x88, 0x2b, 0xf4, 0x4d, 0x41, 0x54, 0xa1, 0xef, 0x6e, 0x50, 0xcb, 0xbb, 0xf5, 0x43,
]);
pub(crate) const ANGULAR: Uuid = Uuid::from_canonical([
    0xd4, 0x17, 0x78, 0x6b, 0xf6, 0xcd, 0x4f, 0x12, 0x9e, 0x1f, 0x06, 0x3f, 0x41, 0x4d, 0xbe, 0xb6,
]);
const RADIAL: Uuid = Uuid::from_canonical([
    0xfc, 0x74, 0x9c, 0x2f, 0x4c, 0x00, 0x41, 0xfd, 0x98, 0x40, 0x26, 0xd9, 0x4f, 0x04, 0x7a, 0xd3,
]);
pub(crate) const V5_LINEAR: Uuid = Uuid::from_canonical([
    0xbd, 0x57, 0xf3, 0x3b, 0xa1, 0xb2, 0x46, 0xe9, 0x9c, 0x6e, 0xaf, 0x09, 0xd3, 0x0f, 0xfd, 0xde,
]);
pub(crate) const V5_RADIAL: Uuid = Uuid::from_canonical([
    0xb2, 0xb6, 0x83, 0xfc, 0x79, 0x64, 0x4e, 0x96, 0xb1, 0xf9, 0x9b, 0x35, 0x6a, 0x76, 0xb0, 0x8b,
]);
pub(crate) const V5_ANGULAR: Uuid = Uuid::from_canonical([
    0x84, 0x1b, 0xc4, 0x0b, 0xa9, 0x71, 0x4a, 0x8e, 0x94, 0xe5, 0xbb, 0xa2, 0x6d, 0x67, 0x34, 0x8e,
]);
const ORDINATE: Uuid = Uuid::from_canonical([
    0x03, 0x12, 0x48, 0x28, 0x4c, 0x9b, 0x4d, 0x28, 0x9a, 0x82, 0x66, 0x4d, 0xdd, 0xe7, 0xa1, 0x4f,
]);
pub(crate) const V5_ORDINATE: Uuid = Uuid::from_canonical([
    0xc8, 0x28, 0x8d, 0x69, 0x5b, 0xd8, 0x4f, 0x50, 0x9b, 0xaf, 0x52, 0x5a, 0x00, 0x86, 0xb0, 0xc3,
]);
const CENTERMARK: Uuid = Uuid::from_canonical([
    0xd4, 0x67, 0x67, 0xba, 0x7e, 0x8f, 0x4d, 0x9d, 0x9a, 0x92, 0x66, 0x05, 0x02, 0x19, 0xa5, 0xb9,
]);
pub(crate) const V2_ANNOTATION: Uuid = Uuid::from_canonical([
    0xab, 0xaf, 0x58, 0x73, 0x41, 0x45, 0x11, 0xd4, 0x80, 0x0f, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const V2_LINEAR: Uuid = Uuid::from_canonical([
    0x5d, 0xe6, 0xb2, 0x0d, 0x48, 0x6b, 0x11, 0xd4, 0x80, 0x14, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const V2_RADIAL: Uuid = Uuid::from_canonical([
    0x5d, 0xe6, 0xb2, 0x0e, 0x48, 0x6b, 0x11, 0xd4, 0x80, 0x14, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const V2_ANGULAR: Uuid = Uuid::from_canonical([
    0x5d, 0xe6, 0xb2, 0x0f, 0x48, 0x6b, 0x11, 0xd4, 0x80, 0x14, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const V2_TEXT_OBJECT: Uuid = Uuid::from_canonical([
    0x5d, 0xe6, 0xb2, 0x10, 0x48, 0x6b, 0x11, 0xd4, 0x80, 0x14, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const V2_LEADER: Uuid = Uuid::from_canonical([
    0x5d, 0xe6, 0xb2, 0x11, 0x48, 0x6b, 0x11, 0xd4, 0x80, 0x14, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const V2_REALLY_BIG_NUMBER: f64 = 1.0e150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrdinateAxis {
    X,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Definition {
    Linear {
        definition_point: CoordinateLane<2>,
        dimension_line_point: CoordinateLane<2>,
    },
    Angular {
        first_direction: CoordinateLane<2>,
        second_direction: CoordinateLane<2>,
        first_extension_offset: FiniteReal,
        second_extension_offset: FiniteReal,
        dimension_line_point: CoordinateLane<2>,
    },
    Radial {
        radius_point: CoordinateLane<2>,
        dimension_line_point: CoordinateLane<2>,
        diameter: bool,
    },
    Ordinate {
        definition_point: CoordinateLane<2>,
        leader_point: CoordinateLane<2>,
        measured_direction: OrdinateAxis,
        kink_offsets: [FiniteReal; 2],
    },
    CenterMark {
        radius: NonNegativeReal,
    },
}

impl Definition {
    /// The measured value in the dimension plane, before a distance scale.
    fn measurement(&self) -> f64 {
        match self {
            Self::Linear {
                definition_point, ..
            } => definition_point[0].abs(),
            Self::Angular {
                first_direction,
                second_direction,
                ..
            } => angular_measurement(first_direction.get(), second_direction.get()),
            Self::Radial {
                radius_point,
                diameter,
                ..
            } => {
                radius_point[0].portable_hypot(radius_point[1]) * if *diameter { 2.0 } else { 1.0 }
            }
            Self::Ordinate {
                definition_point,
                measured_direction,
                ..
            } => definition_point[usize::from(*measured_direction == OrdinateAxis::Y)].abs(),
            Self::CenterMark { .. } => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum DimensionFamily {
    Legacy {
        dimstyle_index: i32,
        text_display_mode: i32,
        text_height: NonNegativeReal,
        justification: i32,
    },
    V2 {
        default_text: String,
        points: Vec<FiniteVector<2>>,
        angular_radius: Option<PositiveReal>,
    },
    Modern {
        dimstyle_id: Uuid,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dimension {
    pub(crate) source_range: Range<usize>,
    annotation_type: i32,
    rich_text: String,
    user_text: String,
    family: DimensionFamily,
    plane: Plane,
    horizontal_direction: CoordinateLane<2>,
    allow_text_scaling: bool,
    use_default_text_point: bool,
    user_text_point: CoordinateLane<2>,
    flip_arrows: [bool; 2],
    arrow_position: i32,
    pub(crate) detail_measured: Uuid,
    distance_scale: PositiveReal,
    definition: Definition,
    measurement: f64,
    pub(crate) style_override: Option<crate::presentation::DimStyleOverride>,
    pub(crate) override_dropped: Option<String>,
    pub(crate) warnings: Diagnostics,
}

pub(crate) struct Annotation {
    pub(crate) rich_text: String,
    pub(crate) text_rectangle_width: FiniteReal,
    pub(crate) text_rotation_radians: FiniteReal,
    pub(crate) horizontal_alignment: i32,
    pub(crate) vertical_alignment: i32,
    pub(crate) wrapped: bool,
    pub(crate) dimstyle_id: Uuid,
    pub(crate) plane: Plane,
    pub(crate) kind: i32,
    pub(crate) horizontal_direction: CoordinateLane<2>,
    pub(crate) allow_text_scaling: bool,
    style_override: Option<crate::presentation::DimStyleOverride>,
    override_dropped: Option<String>,
    pub(crate) warnings: Diagnostics,
}

struct TextContent {
    rich_text: String,
    rectangle_width: FiniteReal,
    rotation_radians: FiniteReal,
    horizontal_alignment: i32,
    vertical_alignment: i32,
    wrapped: bool,
}

pub(crate) fn supported_class(class: Uuid) -> bool {
    matches!(
        class,
        LINEAR
            | ANGULAR
            | RADIAL
            | ORDINATE
            | CENTERMARK
            | V5_LINEAR
            | V5_ANGULAR
            | V5_RADIAL
            | V5_ORDINATE
            | V2_LINEAR
            | V2_ANGULAR
            | V2_RADIAL
    )
}

fn anonymous(
    data: &[u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
) -> Result<(BoundedReader<'_>, usize, i32), FramingError> {
    let (chunk, reader, (major, version)) = crate::chunks::open_versioned_anonymous(
        data,
        offset,
        end,
        archive,
        "expected dimension anonymous chunk",
    )?;
    if major != 1 {
        return Err(FramingError::unsupported(
            chunk.body().start,
            "unsupported dimension chunk major version",
        ));
    }
    if version < 0 {
        return Err(FramingError::structural(
            chunk.body().start.checked_add(4).ok_or_else(|| {
                FramingError::structural(chunk.body().start, "dimension chunk body offset overflow")
            })?,
            "negative dimension content version",
        ));
    }
    Ok((reader, chunk.next_offset(), version))
}

fn point2(reader: &mut BoundedReader<'_>) -> Result<FiniteVector<2>, FramingError> {
    Ok(FiniteVector::from(read_finite_array::<2, FiniteReal>(
        reader,
        "dimension point",
    )?))
}

fn text_content(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<TextContent, FramingError> {
    let (mut text, next, _version) = anonymous(data, reader.position(), reader.end(), archive)?;
    let rich_text = utf16_retained(ctx, &mut text, "Rhino dimension rich text")?;
    plane(&mut text)?;
    let [rectangle_width, rotation_radians] =
        read_finite_array::<2, FiniteReal>(&mut text, "text layout")?;
    let horizontal_alignment = text.i32()?;
    let vertical_alignment = text.i32()?;
    let _obsolete_text_height = crate::wire::read_finite(&mut text, "obsolete text height")?;
    let wrapped = text.bool()?;
    text.skip_remaining()?;
    let skip = next.checked_sub(reader.position()).ok_or_else(|| {
        FramingError::structural(reader.position(), "chunk end precedes reader position")
    })?;
    reader.skip(skip)?;
    Ok(TextContent {
        rich_text,
        rectangle_width,
        rotation_radians,
        horizontal_alignment,
        vertical_alignment,
        wrapped,
    })
}

pub(crate) fn annotation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    scale: MillimeterScale,
) -> Result<Annotation, FramingError> {
    let (mut annotation, next, version) =
        anonymous(data, reader.position(), reader.end(), archive)?;
    let text = text_content(ctx, data, &mut annotation, archive)?;
    let dimstyle_id = uuid(&mut annotation)?;
    let plane = plane(&mut annotation)?;
    let annotation_type = if version >= 1 { annotation.i32()? } else { 0 };
    let mut style_override = None;
    let mut override_dropped = None;
    let mut warnings = Diagnostics::new();
    if version >= 2 {
        let (mut overrides, override_next, _override_version) =
            anonymous(data, annotation.position(), annotation.end(), archive)?;
        if overrides.bool()? {
            let wrapper_offset = overrides.position();
            match crate::loss::admit_non_resource(next_class_wrapper(
                data,
                &mut overrides,
                archive,
                &mut warnings,
            ))? {
                Err(error) => {
                    override_dropped = Some(format!("override wrapper invalid: {error}"));
                }
                Ok(_) if dimstyle_id.is_nil() => {
                    override_dropped =
                        Some("override wrapper has no base dimension style UUID".to_owned());
                }
                Ok(wrapper) if wrapper.class_uuid != crate::presentation::DIMSTYLE => {
                    override_dropped = Some(format!(
                        "override wrapper class {} is not ON_DimStyle",
                        wrapper.class_uuid
                    ));
                }
                Ok(wrapper) => {
                    match crate::loss::admit_non_resource(
                        crate::presentation::parse_dimension_style_override(
                            ctx,
                            data,
                            wrapper.class_data_range,
                            crate::presentation::DimensionStyleStamp {
                                archive,
                                writer_version,
                            },
                            scale,
                            wrapper_offset,
                            &mut warnings,
                        ),
                    )? {
                        Ok(parsed) => style_override = Some(parsed),
                        Err(error) => {
                            override_dropped = Some(format!("override style unreadable: {error}"));
                        }
                    }
                }
            }
        }
        overrides.skip_remaining()?;
        let override_skip = override_next
            .checked_sub(annotation.position())
            .ok_or_else(|| {
                FramingError::structural(
                    annotation.position(),
                    "override end precedes reader position",
                )
            })?;
        annotation.skip(override_skip)?;
    }
    let horizontal_direction = if version >= 3 {
        CoordinateLane::Admitted(point2(&mut annotation)?)
    } else {
        CoordinateLane::Admitted([FiniteReal::ONE, FiniteReal::ZERO].into())
    };
    let allow_text_scaling = version < 4 || annotation.bool()?;
    annotation.skip_remaining()?;
    let skip = next.checked_sub(reader.position()).ok_or_else(|| {
        FramingError::structural(reader.position(), "chunk end precedes reader position")
    })?;
    reader.skip(skip)?;
    Ok(Annotation {
        rich_text: text.rich_text,
        text_rectangle_width: text.rectangle_width,
        text_rotation_radians: text.rotation_radians,
        horizontal_alignment: text.horizontal_alignment,
        vertical_alignment: text.vertical_alignment,
        wrapped: text.wrapped,
        dimstyle_id,
        plane,
        kind: annotation_type,
        horizontal_direction,
        allow_text_scaling,
        style_override,
        override_dropped,
        warnings,
    })
}

pub(crate) fn scaled_point(
    value: FiniteVector<2>,
    scale: MillimeterScale,
    offset: usize,
) -> Result<FiniteVector<2>, FramingError> {
    Ok([
        scaled_coordinate(value[0], scale).map_err(|unscaled| {
            unscaled.charge(FramingError::structural(
                offset,
                "scaled dimension point is invalid",
            ))
        })?,
        scaled_coordinate(value[1], scale).map_err(|unscaled| {
            unscaled.charge(FramingError::structural(
                offset,
                "scaled dimension point is invalid",
            ))
        })?,
    ]
    .into())
}

fn field_offset(position: usize, width: usize) -> usize {
    position.checked_sub(width).unwrap_or(position)
}

fn angular_measurement(first: [f64; 2], second: [f64; 2]) -> f64 {
    let first = first[1].portable_atan2(first[0]);
    f64::rem_euclid(
        second[1].portable_atan2(second[0]) - first,
        std::f64::consts::TAU,
    )
}

pub(crate) struct LegacyAnnotation {
    pub(crate) kind: i32,
    pub(crate) text_display_mode: i32,
    pub(crate) plane: Plane,
    pub(crate) points: Vec<FiniteVector<2>>,
    pub(crate) rich_text: String,
    pub(crate) user_text: String,
    pub(crate) user_positioned_text: bool,
    pub(crate) dimstyle_index: i32,
    pub(crate) allow_text_scaling: bool,
    pub(crate) text_height: NonNegativeReal,
    pub(crate) justification: i32,
}

pub(crate) fn legacy_annotation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<LegacyAnnotation, FramingError> {
    let (mut annotation, next, minor) = anonymous(data, reader.position(), reader.end(), archive)?;
    let value = legacy_annotation_fields(ctx, &mut annotation, scale, minor, false)?;
    annotation.skip_remaining()?;
    let skip = next.checked_sub(reader.position()).ok_or_else(|| {
        FramingError::structural(reader.position(), "chunk end precedes reader position")
    })?;
    reader.skip(skip)?;
    Ok(value)
}

pub(crate) fn legacy_annotation_direct(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<LegacyAnnotation, FramingError> {
    let version = reader.u8()?;
    if version >> 4 != 1 || version & 0x0f != 0 {
        return Err(FramingError::unsupported(
            field_offset(reader.position(), 1),
            "unsupported direct legacy annotation version",
        ));
    }
    let value = legacy_annotation_fields(ctx, reader, scale, 0, true)?;
    reader.skip_remaining()?;
    Ok(value)
}

fn legacy_annotation_fields(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    annotation: &mut BoundedReader<'_>,
    scale: MillimeterScale,
    minor: i32,
    direct_legacy: bool,
) -> Result<LegacyAnnotation, FramingError> {
    let kind = annotation.i32()?;
    let text_display_mode = annotation.i32()?;
    let plane_offset = annotation.position();
    let plane = plane(annotation)?.scaled(
        scale,
        plane_offset,
        "scaled dimension plane is invalid",
        "scaled dimension plane is invalid",
    )?;
    let point_count = annotation.checked_count(16, 1 << 16)?;
    let mut points = Vec::new();
    for _ in 0..point_count {
        let offset = annotation.position();
        points.push(scaled_point(point2(annotation)?, scale, offset)?);
    }
    let rich_text = utf16_retained(ctx, annotation, "Rhino legacy annotation rich text")?;
    let user_positioned_text = match annotation.i32()? {
        0 => false,
        1 => true,
        _ => {
            return Err(FramingError::structural(
                field_offset(annotation.position(), 4),
                "invalid legacy user-positioned-text flag",
            ))
        }
    };
    let initial_style_index = annotation.i32()?;
    let text_height = read_scaled_length(annotation, scale, "legacy text height")?;
    let text_height = NonNegativeReal::from_finite(text_height).ok_or_else(|| {
        FramingError::structural(
            field_offset(annotation.position(), 8),
            "invalid legacy annotation text height",
        )
    })?;
    let justification = if direct_legacy { 0 } else { annotation.i32()? };
    let stored_text_scaling = (!direct_legacy && minor >= 1)
        .then(|| annotation.bool())
        .transpose()?;
    let allow_text_scaling = legacy_text_scaling(stored_text_scaling);
    let user_text = if !direct_legacy && minor >= 2 {
        utf16_retained(ctx, annotation, "Rhino legacy annotation user text")?
    } else {
        rich_text.clone()
    };
    let dimstyle_index = if !direct_legacy && minor >= 3 {
        let text_style_index = annotation.i32()?;
        let dimension_style_index = annotation.i32()?;
        if kind == 7 {
            [text_style_index, initial_style_index, dimension_style_index]
                .into_iter()
                .find(|index| *index >= 0)
                .unwrap_or(initial_style_index)
        } else {
            [dimension_style_index, initial_style_index]
                .into_iter()
                .find(|index| *index >= 0)
                .unwrap_or(initial_style_index)
        }
    } else {
        initial_style_index
    };
    let (plane, justification) = if kind == 7 && justification == 0 {
        (
            shifted_plane(plane, [0.0, text_height.get()]),
            (1 << 18) | 1,
        )
    } else {
        (plane, justification)
    };
    Ok(LegacyAnnotation {
        kind,
        text_display_mode,
        plane,
        points,
        rich_text,
        user_text,
        user_positioned_text,
        dimstyle_index,
        allow_text_scaling,
        text_height,
        justification,
    })
}

fn modern_annotation_type(legacy: i32) -> i32 {
    match legacy {
        1 => 5,
        2 => 1,
        3 => 2,
        4 => 3,
        5 => 4,
        6 => 10,
        7 => 9,
        8 => 6,
        _ => 0,
    }
}

fn legacy_text_scaling(stored: Option<bool>) -> bool {
    stored.unwrap_or(false)
}

fn shifted_plane(mut plane: Plane, point: [f64; 2]) -> Plane {
    let mut origin = plane.origin.get();
    for (index, coordinate) in origin.iter_mut().enumerate() {
        *coordinate += point[0] * plane.xaxis[index] + point[1] * plane.yaxis[index];
    }
    plane.origin = crate::settings::CoordinateLane::Derived(origin);
    let mut equation = plane.equation.get();
    equation[3] = -(equation[0] * origin[0] + equation[1] * origin[1] + equation[2] * origin[2]);
    plane.equation = crate::settings::CoordinateLane::Derived(equation);
    plane
}

fn difference(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn world_horizontal_in_plane(plane: &Plane) -> [f64; 2] {
    // ON_DimLinear::Create projects plane.origin + world X onto the plane.
    // Plane axes are orthonormal, so the plane coordinates are these dot products.
    [plane.xaxis[0], plane.yaxis[0]]
}

fn ordinate_direction(stored: i32, definition: [f64; 2], leader: [f64; 2]) -> Option<OrdinateAxis> {
    match stored {
        0 => Some(OrdinateAxis::X),
        1 => Some(OrdinateAxis::Y),
        -1 => Some(inferred_ordinate_direction(definition, leader)),
        _ => None,
    }
}

fn inferred_ordinate_direction(definition: [f64; 2], leader: [f64; 2]) -> OrdinateAxis {
    if (leader[0] - definition[0]).abs() <= (leader[1] - definition[1]).abs() {
        OrdinateAxis::X
    } else {
        OrdinateAxis::Y
    }
}

pub(crate) struct V2Annotation {
    pub(crate) kind: i32,
    pub(crate) plane: Plane,
    pub(crate) points: Vec<FiniteVector<2>>,
    pub(crate) user_text: String,
    pub(crate) default_text: String,
    pub(crate) user_positioned_text: bool,
}

pub(crate) fn v2_annotation_direct(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<V2Annotation, FramingError> {
    let version_offset = reader.position();
    if reader.u8()? >> 4 != 1 {
        return Err(FramingError::unsupported(
            version_offset,
            "unsupported direct V2 annotation version",
        ));
    }
    let kind = reader.i32()?;
    let plane_offset = reader.position();
    let raw_plane = plane(reader)?;
    if raw_plane
        .origin
        .iter()
        .any(|value| value.abs() > V2_REALLY_BIG_NUMBER)
    {
        return Err(FramingError::structural(
            plane_offset,
            "V2 annotation plane origin is outside the source bound",
        ));
    }
    let plane = raw_plane.scaled(
        scale,
        plane_offset,
        "scaled dimension plane is invalid",
        "scaled dimension plane is invalid",
    )?;
    let point_count = reader.checked_count(16, 1 << 20)?;
    let mut points = Vec::new();
    for _ in 0..point_count {
        let point_offset = reader.position();
        let raw_point = point2(reader)?;
        if raw_point
            .iter()
            .any(|value| value.abs() > V2_REALLY_BIG_NUMBER)
        {
            return Err(FramingError::structural(
                point_offset,
                "V2 annotation point is outside the source bound",
            ));
        }
        points.push(scaled_point(raw_point, scale, point_offset)?);
    }
    let user_text = utf16_retained(ctx, reader, "Rhino V2 annotation user text")?;
    let default_text = utf16_retained(ctx, reader, "Rhino V2 annotation default text")?;
    let user_positioned_text = reader.i32()? != 0;
    Ok(V2Annotation {
        kind,
        plane,
        points,
        user_text,
        default_text,
        user_positioned_text,
    })
}

pub(crate) fn v2_effective_text(annotation: &V2Annotation) -> String {
    let text = if annotation.user_text.is_empty() {
        &annotation.default_text
    } else {
        &annotation.user_text
    };
    text.trim_matches(|character: char| character.is_whitespace() || character.is_control())
        .to_owned()
}

/// The plane of an old linear dimension, moved to its first point, and its
/// definition from there.
fn linear_from_points(plane: Plane, points: &[FiniteVector<2>]) -> (Plane, Definition) {
    let origin = points[0].get();
    let arrow_midpoint = [
        (points[1][0] + points[3][0]) * 0.5,
        (points[1][1] + points[3][1]) * 0.5,
    ];
    (
        shifted_plane(plane, origin),
        Definition::Linear {
            definition_point: CoordinateLane::Derived(difference(points[2].get(), origin)),
            dimension_line_point: CoordinateLane::Derived(difference(arrow_midpoint, origin)),
        },
    )
}

/// The plane of an old radial dimension, moved to its first point, and its
/// definition from there.
fn radial_from_points(
    plane: Plane,
    points: &[FiniteVector<2>],
    diameter: bool,
) -> (Plane, Definition) {
    let origin = points[0].get();
    (
        shifted_plane(plane, origin),
        Definition::Radial {
            radius_point: CoordinateLane::Derived(difference(points[1].get(), origin)),
            dimension_line_point: CoordinateLane::Derived(difference(points[2].get(), origin)),
            diameter,
        },
    )
}

/// The point of an old angular dimension line at half of the angle.
fn angular_line_point(angle: f64, radius: f64) -> CoordinateLane<2> {
    let half = 0.5 * angle;
    CoordinateLane::Derived([radius * half.portable_cos(), radius * half.portable_sin()])
}

/// The text point of an old dimension, from its first point. V2 may omit it.
fn old_text_point(points: &[FiniteVector<2>], index: usize) -> CoordinateLane<2> {
    CoordinateLane::Derived(
        points
            .get(index)
            .map_or([0.0, 0.0], |point| difference(point.get(), points[0].get())),
    )
}

enum LegacyDimensionFields {
    Linear,
    Radial,
    Angular {
        angle: NonNegativeReal,
        radius: FiniteReal,
    },
    Ordinate {
        direction: i32,
        kink_offsets: [FiniteReal; 2],
    },
}

fn decode_legacy(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    class: Uuid,
    range: Range<usize>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
) -> Result<Dimension, FramingError> {
    // V2–V4 linear, radial, and angular classes call the common writer
    // directly; their ordinate class still has the always-present outer 1.1
    // family wrapper.
    // Every V5+ class uses the bounded anonymous family wrapper.
    // The openNURBS archive-50 framing gate (`opennurbs_internal_V2_annotation.cpp:1062`:
    // `Archive3dmVersion() >= 5 && ArchiveOpenNURBSVersion() >= 200710180`) does not
    // apply here because `container.rs` refuses raw archive 5 and direct packed legacy
    // reading runs only for `ArchiveVersion::V2..=V4`.
    let direct_legacy_common = matches!(
        archive,
        ArchiveVersion::V2 | ArchiveVersion::V3 | ArchiveVersion::V4
    );
    let direct_legacy_family = direct_legacy_common && class != V5_ORDINATE;
    let (mut outer, minor, mut annotation) = if direct_legacy_family {
        let mut reader = BoundedReader::new(data, range.start, range.end)?;
        let version = reader.u8()?;
        if version >> 4 != 1 || version & 0x0f != 0 {
            return Err(FramingError::unsupported(
                range.start,
                "unsupported direct legacy dimension version",
            ));
        }
        let annotation = legacy_annotation_fields(ctx, &mut reader, scale, 0, true)?;
        (reader, 0, annotation)
    } else {
        let (mut outer, _next, minor) = anonymous(data, range.start, range.end, archive)?;
        let annotation = if class == V5_ORDINATE {
            let (mut wrapper, wrapper_next, _wrapper_minor) =
                anonymous(data, outer.position(), outer.end(), archive)?;
            let annotation = if direct_legacy_common {
                legacy_annotation_direct(ctx, &mut wrapper, scale)?
            } else {
                legacy_annotation(ctx, data, &mut wrapper, scale, archive)?
            };
            wrapper.skip_remaining()?;
            let wrapper_skip = wrapper_next.checked_sub(outer.position()).ok_or_else(|| {
                FramingError::structural(outer.position(), "wrapper end precedes reader position")
            })?;
            outer.skip(wrapper_skip)?;
            annotation
        } else {
            legacy_annotation(ctx, data, &mut outer, scale, archive)?
        };
        (outer, minor, annotation)
    };
    // The V5 radial writer appends a fifth copy of the dimension-line point
    // for old readers; the source reader removes exactly that fifth point.
    if class == V5_RADIAL && annotation.points.len() == 5 {
        annotation.points.truncate(4);
    }
    let fields = if class == V5_LINEAR {
        LegacyDimensionFields::Linear
    } else if class == V5_RADIAL {
        LegacyDimensionFields::Radial
    } else if class == V5_ANGULAR {
        let angle_offset = outer.position();
        let angle = outer.f64()?;
        let radius = read_scaled_length(&mut outer, scale, "legacy angular radius")?;
        let Some(angle) = NonNegativeReal::new(angle) else {
            return Err(FramingError::structural(
                angle_offset,
                "invalid legacy angular angle",
            ));
        };
        LegacyDimensionFields::Angular { angle, radius }
    } else {
        let direction = outer.i32()?;
        let kink_offsets = if minor >= 1 {
            [
                read_scaled_length(&mut outer, scale, "legacy ordinate kink offset")?,
                read_scaled_length(&mut outer, scale, "legacy ordinate kink offset")?,
            ]
        } else {
            [FiniteReal::ZERO; 2]
        };
        LegacyDimensionFields::Ordinate {
            direction,
            kink_offsets,
        }
    };
    outer.skip_remaining()?;
    let (plane, definition, user_text_point, measurement) = match fields {
        LegacyDimensionFields::Linear => {
            if !matches!(annotation.kind, 1 | 2) || annotation.points.len() != 5 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid legacy linear definition",
                ));
            }
            let (plane, definition) = linear_from_points(annotation.plane, &annotation.points);
            (
                plane,
                definition,
                old_text_point(&annotation.points, 4),
                definition.measurement(),
            )
        }
        LegacyDimensionFields::Radial => {
            if !matches!(annotation.kind, 4 | 5) || annotation.points.len() != 4 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid legacy radial definition",
                ));
            }
            let (plane, definition) =
                radial_from_points(annotation.plane, &annotation.points, annotation.kind == 4);
            (
                plane,
                definition,
                old_text_point(&annotation.points, 2),
                definition.measurement(),
            )
        }
        LegacyDimensionFields::Angular { angle, radius } => {
            if annotation.kind != 3 || annotation.points.len() != 4 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid legacy angular definition",
                ));
            }
            let first_direction = [1.0, 0.0];
            let second_direction = [angle.get().portable_cos(), angle.get().portable_sin()];
            (
                annotation.plane,
                Definition::Angular {
                    first_direction: CoordinateLane::Derived(first_direction),
                    second_direction: CoordinateLane::Derived(second_direction),
                    // ON_OBSOLETE_V5_DimAngular returns -1 when its optional
                    // ON_AngularDimension2Extra userdata is absent.
                    first_extension_offset: FiniteReal::NEG_ONE,
                    second_extension_offset: FiniteReal::NEG_ONE,
                    dimension_line_point: angular_line_point(angle.get(), radius.get()),
                },
                CoordinateLane::Admitted(annotation.points[0]),
                angle.get(),
            )
        }
        LegacyDimensionFields::Ordinate {
            direction: stored_direction,
            kink_offsets,
        } => {
            if annotation.kind != 8 || annotation.points.len() != 2 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid legacy ordinate definition",
                ));
            }
            let definition_point = annotation.points[0];
            let leader_point = annotation.points[1];
            let measured_direction =
                ordinate_direction(stored_direction, definition_point.get(), leader_point.get())
                    .ok_or_else(|| {
                        FramingError::structural(range.start, "invalid legacy ordinate direction")
                    })?;
            let definition = Definition::Ordinate {
                definition_point: CoordinateLane::Admitted(definition_point),
                leader_point: CoordinateLane::Admitted(leader_point),
                measured_direction,
                kink_offsets,
            };
            (
                annotation.plane,
                definition,
                CoordinateLane::Admitted(leader_point),
                definition.measurement(),
            )
        }
    };
    if !measurement.is_finite() {
        return Err(FramingError::structural(
            range.start,
            "legacy dimension measurement is invalid",
        ));
    }
    let horizontal_direction = CoordinateLane::Derived(world_horizontal_in_plane(&plane));
    Ok(Dimension {
        source_range: range,
        annotation_type: modern_annotation_type(annotation.kind),
        rich_text: annotation.rich_text,
        user_text: annotation.user_text,
        family: DimensionFamily::Legacy {
            dimstyle_index: annotation.dimstyle_index,
            text_display_mode: annotation.text_display_mode,
            text_height: annotation.text_height,
            justification: annotation.justification,
        },
        plane,
        horizontal_direction,
        allow_text_scaling: annotation.allow_text_scaling,
        use_default_text_point: !annotation.user_positioned_text,
        user_text_point,
        flip_arrows: [false, false],
        arrow_position: 0,
        detail_measured: Uuid::nil(),
        distance_scale: PositiveReal::ONE,
        definition,
        measurement,
        style_override: None,
        override_dropped: None,
        warnings: Diagnostics::new(),
    })
}

/// The family of a V2 dimension, with the values that only it stores.
#[derive(Clone, Copy)]
pub(crate) enum V2Family {
    Linear,
    Radial,
    Angular {
        angle: PositiveAngle,
        radius: PositiveReal,
    },
}

impl V2Family {
    pub(crate) fn angular(
        angle: f64,
        radius: f64,
        scale: MillimeterScale,
        offset: usize,
        radius_offset: usize,
    ) -> Result<Self, FramingError> {
        let scaled = scaled_coordinate(radius, scale).map_err(|unscaled| {
            unscaled.charge(FramingError::structural(
                radius_offset,
                "invalid V2 angular radius",
            ))
        })?;
        let bounded = angle <= V2_REALLY_BIG_NUMBER && radius <= V2_REALLY_BIG_NUMBER;
        match (PositiveAngle::new(angle), PositiveReal::from_finite(scaled)) {
            (Some(angle), Some(radius)) if bounded => Ok(Self::Angular { angle, radius }),
            _ => Err(FramingError::structural(offset, "invalid V2 angular value")),
        }
    }
}

fn decode_v2(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    class: Uuid,
    range: Range<usize>,
    scale: MillimeterScale,
) -> Result<Dimension, FramingError> {
    let mut reader = BoundedReader::new(data, range.start, range.end)?;
    let annotation = v2_annotation_direct(ctx, &mut reader, scale)?;
    let family = if class == V2_LINEAR {
        V2Family::Linear
    } else if class == V2_RADIAL {
        V2Family::Radial
    } else if class == V2_ANGULAR {
        let angle_offset = reader.position();
        let angle = reader.f64()?;
        let radius_offset = reader.position();
        V2Family::angular(angle, reader.f64()?, scale, angle_offset, radius_offset)?
    } else {
        return Err(FramingError::unsupported(
            range.start,
            "unsupported V2 dimension class",
        ));
    };
    reader.skip_remaining()?;
    v2_dimension(annotation, family, range)
}

pub(crate) fn v2_dimension(
    annotation: V2Annotation,
    family: V2Family,
    range: Range<usize>,
) -> Result<Dimension, FramingError> {
    let kind = annotation.kind;
    let points = &annotation.points;
    let mut angular_radius = None;
    let (plane, definition, user_text_point, use_default_text_point, measurement) = match family {
        V2Family::Linear => {
            if !matches!(kind, 1 | 2) || points.len() < 4 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid V2 linear definition",
                ));
            }
            let (plane, definition) = linear_from_points(annotation.plane, points);
            (
                plane,
                definition,
                old_text_point(points, 4),
                true,
                (points[1][0] - points[3][0]).portable_hypot(points[1][1] - points[3][1]),
            )
        }
        V2Family::Radial => {
            if !matches!(kind, 4 | 5) || points.len() < 3 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid V2 radial definition",
                ));
            }
            let (plane, definition) = radial_from_points(annotation.plane, points, kind == 4);
            (
                plane,
                definition,
                old_text_point(points, 3),
                !annotation.user_positioned_text,
                definition.measurement(),
            )
        }
        V2Family::Angular { angle, radius } => {
            if kind != 3 || points.len() < 2 {
                return Err(FramingError::structural(
                    range.start,
                    "invalid V2 angular definition",
                ));
            }
            angular_radius = Some(radius);
            let user_text_point = points
                .get(2)
                .copied()
                .unwrap_or_else(|| [FiniteReal::ZERO, FiniteReal::ZERO].into());
            (
                annotation.plane,
                Definition::Angular {
                    first_direction: CoordinateLane::Admitted(points[0]),
                    second_direction: CoordinateLane::Admitted(points[1]),
                    first_extension_offset: FiniteReal::NEG_ONE,
                    second_extension_offset: FiniteReal::NEG_ONE,
                    dimension_line_point: angular_line_point(angle.get(), radius.get()),
                },
                CoordinateLane::Admitted(user_text_point),
                !annotation.user_positioned_text,
                angle.get(),
            )
        }
    };
    if !measurement.is_finite() {
        return Err(FramingError::structural(
            range.start,
            "V2 dimension measurement is invalid",
        ));
    }
    Ok(Dimension {
        source_range: range,
        annotation_type: modern_annotation_type(kind),
        rich_text: v2_effective_text(&annotation),
        user_text: annotation.user_text,
        family: DimensionFamily::V2 {
            default_text: annotation.default_text,
            points: annotation.points,
            angular_radius,
        },
        plane,
        horizontal_direction: CoordinateLane::Derived(world_horizontal_in_plane(&plane)),
        allow_text_scaling: false,
        use_default_text_point,
        user_text_point,
        flip_arrows: [false, false],
        arrow_position: 0,
        detail_measured: Uuid::nil(),
        distance_scale: PositiveReal::ONE,
        definition,
        measurement,
        style_override: None,
        override_dropped: None,
        warnings: Diagnostics::new(),
    })
}

#[derive(Clone, Copy)]
enum ArrowFitWire {
    Modern,
    Legacy,
}

fn read_arrow_position(
    reader: &mut BoundedReader<'_>,
    wire: ArrowFitWire,
) -> Result<i32, FramingError> {
    let offset = reader.position();
    let value = reader.i32()?;
    match (wire, value) {
        (ArrowFitWire::Modern | ArrowFitWire::Legacy, 0) => Ok(0),
        (ArrowFitWire::Modern | ArrowFitWire::Legacy, 1) => Ok(1),
        (ArrowFitWire::Modern, 2) | (ArrowFitWire::Legacy, -1) => Ok(-1),
        (ArrowFitWire::Modern, _) => Err(FramingError::structural(
            offset,
            "invalid dimension arrow fit",
        )),
        (ArrowFitWire::Legacy, _) => Err(FramingError::structural(
            offset,
            "invalid V5 dimension arrow position",
        )),
    }
}

impl Dimension {
    /// The dimension style that the dimension names by identity.
    pub(crate) fn style_reference(&self) -> Option<Uuid> {
        match self.family {
            DimensionFamily::Modern { dimstyle_id } if !dimstyle_id.is_nil() => Some(dimstyle_id),
            _ => None,
        }
    }

    pub(crate) fn plane(&self) -> &Plane {
        &self.plane
    }
}

pub(crate) fn decode(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    class: Uuid,
    range: Range<usize>,
    scale: MillimeterScale,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
) -> Result<Dimension, FramingError> {
    if matches!(class, V2_LINEAR | V2_ANGULAR | V2_RADIAL) {
        return decode_v2(ctx, data, class, range, scale);
    }
    if matches!(class, V5_LINEAR | V5_ANGULAR | V5_RADIAL | V5_ORDINATE) {
        return decode_legacy(ctx, data, class, range, scale, archive);
    }
    let (mut outer, _outer_next, _outer_version) =
        anonymous(data, range.start, range.end, archive)?;
    let (mut common, common_next, common_version) =
        anonymous(data, outer.position(), outer.end(), archive)?;
    let mut annotation = annotation(ctx, data, &mut common, archive, writer_version, scale)?;
    annotation.plane = annotation.plane.scaled(
        scale,
        range.start,
        "scaled dimension plane is invalid",
        "scaled dimension plane is invalid",
    )?;
    let user_text = utf16_retained(ctx, &mut common, "Rhino dimension user text")?;
    crate::wire::read_finite(&mut common, "obsolete text rotation")?;
    let use_default_text_point = common.bool()?;
    let text_offset = common.position();
    let user_text_point = scaled_point(point2(&mut common)?, scale, text_offset)?;
    let flip_arrows = [common.bool()?, common.bool()?];
    let arrow_position = read_arrow_position(&mut common, ArrowFitWire::Modern)?;
    let detail_measured = uuid(&mut common)?;
    let distance_scale = PositiveReal::new(common.f64()?).ok_or_else(|| {
        FramingError::structural(
            field_offset(common.position(), 8),
            "dimension distance scale is invalid",
        )
    })?;
    if common_version >= 1 {
        common.i32()?;
    }
    common.skip_remaining()?;
    let common_skip = common_next.checked_sub(outer.position()).ok_or_else(|| {
        FramingError::structural(outer.position(), "common end precedes reader position")
    })?;
    outer.skip(common_skip)?;
    let definition = if class == LINEAR {
        if !matches!(annotation.kind, 1 | 5) {
            return Err(FramingError::structural(
                outer.position(),
                "invalid linear annotation type",
            ));
        }
        let offset = outer.position();
        let definition_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        let offset = outer.position();
        let dimension_line_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        Definition::Linear {
            definition_point: CoordinateLane::Admitted(definition_point),
            dimension_line_point: CoordinateLane::Admitted(dimension_line_point),
        }
    } else if class == ANGULAR {
        if !matches!(annotation.kind, 2 | 11) {
            return Err(FramingError::structural(
                outer.position(),
                "invalid angular annotation type",
            ));
        }
        let first = point2(&mut outer)?;
        let second = point2(&mut outer)?;
        let first_extension_offset =
            read_scaled_length(&mut outer, scale, "angular extension offset")?;
        let second_extension_offset =
            read_scaled_length(&mut outer, scale, "angular extension offset")?;
        let offset = outer.position();
        let line = point2(&mut outer)?;
        let dimension_line_point = scaled_point(line, scale, offset)?;
        Definition::Angular {
            first_direction: CoordinateLane::Admitted(first),
            second_direction: CoordinateLane::Admitted(second),
            first_extension_offset,
            second_extension_offset,
            dimension_line_point: CoordinateLane::Admitted(dimension_line_point),
        }
    } else if class == RADIAL {
        if !matches!(annotation.kind, 3 | 4) {
            return Err(FramingError::structural(
                outer.position(),
                "invalid radial annotation type",
            ));
        }
        let offset = outer.position();
        let radius_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        let offset = outer.position();
        let dimension_line_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        Definition::Radial {
            radius_point: CoordinateLane::Admitted(radius_point),
            dimension_line_point: CoordinateLane::Admitted(dimension_line_point),
            diameter: annotation.kind == 3,
        }
    } else if class == ORDINATE {
        if annotation.kind != 6 {
            return Err(FramingError::structural(
                outer.position(),
                "invalid ordinate annotation type",
            ));
        }
        let stored_direction = outer.i32()?;
        if !(0..=2).contains(&stored_direction) {
            return Err(FramingError::structural(
                field_offset(outer.position(), 4),
                "invalid ordinate measured direction",
            ));
        }
        let offset = outer.position();
        let definition_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        let offset = outer.position();
        let leader_point = scaled_point(point2(&mut outer)?, scale, offset)?;
        let measured_direction = if stored_direction == 0 {
            inferred_ordinate_direction(definition_point.get(), leader_point.get())
        } else if stored_direction == 1 {
            OrdinateAxis::X
        } else {
            OrdinateAxis::Y
        };
        let kink_offsets = [
            read_scaled_length(&mut outer, scale, "ordinate kink offset")?,
            read_scaled_length(&mut outer, scale, "ordinate kink offset")?,
        ];
        Definition::Ordinate {
            definition_point: CoordinateLane::Admitted(definition_point),
            leader_point: CoordinateLane::Admitted(leader_point),
            measured_direction,
            kink_offsets,
        }
    } else if class == CENTERMARK {
        if annotation.kind != 8 {
            return Err(FramingError::structural(
                outer.position(),
                "invalid center-mark annotation type",
            ));
        }
        let raw_radius = outer.f64()?;
        let offset = field_offset(outer.position(), 8);
        let invalid = || FramingError::structural(offset, "invalid center-mark radius");
        let radius = crate::settings::scaled_framing_coordinate(
            raw_radius,
            scale,
            offset,
            "center-mark radius",
        )
        .and_then(|value| NonNegativeReal::from_finite(value).ok_or_else(invalid))?;
        Definition::CenterMark { radius }
    } else {
        return Err(FramingError::unsupported(
            range.start,
            "unsupported dimension class",
        ));
    };
    outer.skip_remaining()?;
    let measurement = match &definition {
        Definition::Angular { .. } => definition.measurement(),
        _ => definition.measurement() * distance_scale.get(),
    };
    if !measurement.is_finite() {
        return Err(FramingError::structural(
            range.start,
            "dimension measurement is invalid",
        ));
    }
    Ok(Dimension {
        source_range: range,
        annotation_type: annotation.kind,
        rich_text: annotation.rich_text,
        user_text,
        family: DimensionFamily::Modern {
            dimstyle_id: annotation.dimstyle_id,
        },
        plane: annotation.plane,
        horizontal_direction: annotation.horizontal_direction,
        allow_text_scaling: annotation.allow_text_scaling,
        use_default_text_point,
        user_text_point: CoordinateLane::Admitted(user_text_point),
        flip_arrows,
        arrow_position,
        detail_measured,
        distance_scale,
        definition,
        measurement,
        style_override: annotation.style_override,
        override_dropped: annotation.override_dropped,
        warnings: annotation.warnings,
    })
}

/// Adds the V5 extension records to a dimension. A record that does not read
/// changes nothing, and its error is in the result.
pub(crate) fn apply_userdata(
    data: &[u8],
    userdata: &[UserdataDescriptor],
    archive: ArchiveVersion,
    scale: MillimeterScale,
    dimension: &mut Dimension,
) -> Result<(), Vec<FramingError>> {
    let first = |class| userdata_records(userdata, class, class, UserdataSource::Any).next();
    let mut errors = Vec::new();
    if let Definition::Angular {
        first_extension_offset,
        second_extension_offset,
        ..
    } = &mut dimension.definition
    {
        if let Some(extra) = first(V5_ANGULAR_EXTRA) {
            match angular_extension_offsets(data, extra, archive, scale) {
                Ok(offsets) => [*first_extension_offset, *second_extension_offset] = offsets,
                Err(error) => errors.push(error),
            }
        }
    }
    if let Some(extra) = first(V5_DIM_EXTRA) {
        if let Err(error) = apply_dimension_extension(data, extra, archive, dimension) {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn angular_extension_offsets(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    scale: MillimeterScale,
) -> Result<[FiniteReal; 2], FramingError> {
    let payload = &extra.payload_range;
    let (mut reader, _next, _minor) = anonymous(data, payload.start, payload.end, archive)?;
    let offsets = [
        read_scaled_length(&mut reader, scale, "V5 angular extension offset")?,
        read_scaled_length(&mut reader, scale, "V5 angular extension offset")?,
    ];
    reader.skip_remaining()?;
    Ok(offsets)
}

fn apply_dimension_extension(
    data: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    dimension: &mut Dimension,
) -> Result<(), FramingError> {
    let (mut reader, _next, minor) = anonymous(
        data,
        extra.payload_range.start,
        extra.payload_range.end,
        archive,
    )?;
    uuid(&mut reader)?;
    let arrow_position = read_arrow_position(&mut reader, ArrowFitWire::Legacy)?;
    let rectangle_count = reader.i32()?;
    match rectangle_count {
        0 => {}
        7 => {
            for _ in 0..28 {
                reader.i32()?;
            }
        }
        _ => {
            return Err(FramingError::structural(
                field_offset(reader.position(), 4),
                "invalid V5 dimension text rectangle count",
            ))
        }
    }
    let distance_scale = if minor >= 1 { reader.f64()? } else { 1.0 };
    let distance_scale = PositiveReal::new(distance_scale).ok_or_else(|| {
        FramingError::structural(
            field_offset(reader.position(), 8),
            "invalid V5 dimension distance scale",
        )
    })?;
    let detail_measured = if minor >= 2 {
        uuid(&mut reader)?
    } else {
        Uuid::nil()
    };
    reader.skip_remaining()?;
    dimension.arrow_position = arrow_position;
    if matches!(dimension.family, DimensionFamily::Legacy { .. }) {
        dimension.distance_scale = distance_scale;
    }
    dimension.detail_measured = detail_measured;
    if matches!(dimension.family, DimensionFamily::Legacy { .. })
        && !matches!(dimension.definition, Definition::Angular { .. })
    {
        dimension.measurement *= distance_scale.get();
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn shifted_plane_keeps_computed_overflow_outside_source_admission() {
        let bytes = plane_bytes(
            [f64::MAX, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        );
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("plane reader");
        let plane = crate::settings::plane(&mut reader).expect("finite source plane");
        let shifted = super::shifted_plane(plane, [f64::MAX, 0.0]);
        assert!(matches!(
            shifted.origin,
            crate::settings::CoordinateLane::Derived(_)
        ));
        assert!(shifted.origin[0].is_infinite());
        assert!(matches!(
            shifted.equation,
            crate::settings::CoordinateLane::Derived(_)
        ));
        assert!(shifted.equation[3].is_nan());
    }

    #[test]
    fn numerical_ranges_v2_linear_dimension_preserves_tiny_length() {
        let bytes = v2_payload(
            1,
            &[[0., 0.], [0., 0.], [1., 0.], [1e-200, 0.], [0., 1.]],
            "",
            "",
            false,
            None,
        );
        let value = test_decode(
            &bytes,
            V2_LINEAR,
            0..bytes.len(),
            crate::test_support::millimeter_scale(1.),
            ArchiveVersion::V4,
        )
        .unwrap();
        assert_eq!(value.measurement, 1e-200);
    }

    use super::{
        apply_userdata, Definition, DimensionFamily, OrdinateAxis, ANGULAR, CENTERMARK, LINEAR,
        ORDINATE, RADIAL, V2_ANGULAR, V2_LINEAR, V2_RADIAL, V2_REALLY_BIG_NUMBER, V5_ANGULAR,
        V5_ANGULAR_EXTRA, V5_DIM_EXTRA, V5_LINEAR, V5_ORDINATE, V5_RADIAL,
    };
    use crate::chunks::{ArchiveVersion, BoundedReader};
    use crate::class_wrapper::ClassUserdata;
    use crate::class_wrapper::UserdataDescriptor;
    use crate::settings::MillimeterScale;
    use crate::test_support::test_dump::{anonymous_chunk, utf16_bytes};
    use crate::test_support::v2_annotation_payload;
    use crate::wire::Uuid;
    use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

    fn with_test_context<R>(
        data: &[u8],
        apply: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> R,
    ) -> R {
        cadmpeg_core::decode::test_support::with_decode_context(
            data,
            &cadmpeg_core::decode::DecodePolicy::service(),
            apply,
        )
    }

    fn test_decode(
        data: &[u8],
        class: Uuid,
        range: std::ops::Range<usize>,
        scale: MillimeterScale,
        archive: ArchiveVersion,
    ) -> Result<super::Dimension, crate::chunks::FramingError> {
        with_test_context(data, |ctx| {
            super::decode(ctx, data, class, range, scale, archive, None)
        })
    }

    fn plane() -> Vec<u8> {
        plane_bytes(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        )
    }

    pub(crate) fn plane_bytes(
        origin: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        equation: [f64; 4],
    ) -> Vec<u8> {
        let z_axis = [
            x_axis[1] * y_axis[2] - x_axis[2] * y_axis[1],
            x_axis[2] * y_axis[0] - x_axis[0] * y_axis[2],
            x_axis[0] * y_axis[1] - x_axis[1] * y_axis[0],
        ];
        origin
            .into_iter()
            .chain(x_axis)
            .chain(y_axis)
            .chain(z_axis)
            .chain(equation)
            .flat_map(f64::to_le_bytes)
            .collect()
    }

    fn v2_payload(
        kind: i32,
        points: &[[f64; 2]],
        user_text: &str,
        default_text: &str,
        user_positioned: bool,
        angular: Option<(f64, f64)>,
    ) -> Vec<u8> {
        let mut bytes = v2_annotation_payload(
            kind,
            &plane(),
            points,
            user_text,
            default_text,
            user_positioned,
        );
        if let Some((angle, radius)) = angular {
            bytes.extend(angle.to_le_bytes());
            bytes.extend(radius.to_le_bytes());
        }
        bytes.extend([0xa5, 0x5a]);
        bytes
    }

    #[test]
    fn v2_dimension_families_use_stored_values_and_preserve_all_points() {
        let linear_bytes = v2_payload(
            1,
            &[[1.0, 2.0], [0.0, 0.0], [5.0, 0.0], [3.0, 0.0], [7.0, 4.0]],
            "user",
            "default",
            false,
            None,
        );
        let linear = test_decode(
            &linear_bytes,
            V2_LINEAR,
            0..linear_bytes.len(),
            crate::test_support::millimeter_scale(2.0),
            ArchiveVersion::V4,
        )
        .expect("V2 linear dimension");
        assert_eq!(linear.annotation_type, 5);
        assert_eq!(linear.measurement, 6.0);
        assert_eq!(linear.user_text, "user");
        assert_eq!(linear.rich_text, "user");
        let DimensionFamily::V2 {
            default_text,
            points,
            ..
        } = &linear.family
        else {
            panic!("V2 linear dimension");
        };
        assert_eq!(default_text.as_str(), "default");
        assert_eq!(points.len(), 5);
        assert!(linear.use_default_text_point);

        let radial_bytes = v2_payload(
            4,
            &[[1.0, 2.0], [5.0, 2.0], [8.0, 4.0], [9.0, 6.0]],
            "",
            "radius",
            true,
            None,
        );
        let radial = test_decode(
            &radial_bytes,
            V2_RADIAL,
            0..radial_bytes.len(),
            crate::test_support::millimeter_scale(2.0),
            ArchiveVersion::V4,
        )
        .expect("V2 radial dimension");
        assert_eq!(radial.annotation_type, 3);
        assert_eq!(radial.measurement, 16.0);
        assert_eq!(radial.rich_text, "radius");
        assert!(!radial.use_default_text_point);

        let angular_bytes = v2_payload(
            3,
            &[[1.0, 0.0], [0.0, 1.0], [2.0, 3.0]],
            "angle",
            "default angle",
            true,
            Some((1.25, 9.5)),
        );
        let angular = test_decode(
            &angular_bytes,
            V2_ANGULAR,
            0..angular_bytes.len(),
            crate::test_support::millimeter_scale(2.0),
            ArchiveVersion::V4,
        )
        .expect("V2 angular dimension");
        assert_eq!(angular.measurement, 1.25);
        let DimensionFamily::V2 { angular_radius, .. } = angular.family else {
            panic!("V2 angular dimension");
        };
        assert_eq!(angular_radius.map(|_| angular.measurement), Some(1.25));
        assert_eq!(angular_radius.map(PositiveReal::get), Some(19.0));
        assert!(!angular.use_default_text_point);
        assert_eq!(angular.user_text_point.get(), [4.0, 6.0]);
    }

    #[track_caller]
    fn assert_v2_angular_refused(angle: f64, radius: f64) {
        let bytes = v2_payload(
            3,
            &[[1.0, 0.0], [0.0, 1.0]],
            "angle",
            "default",
            false,
            Some((angle, radius)),
        );
        let error = test_decode(
            &bytes,
            V2_ANGULAR,
            0..bytes.len(),
            MillimeterScale::IDENTITY,
            ArchiveVersion::V4,
        )
        .expect_err("invalid V2 angular value");
        assert!(
            matches!(
                error,
                crate::chunks::FramingError::Structural { ref message, .. }
                    if message.contains("invalid V2 angular value")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn v2_angular_reader_rejects_nonpositive_stored_values() {
        assert_v2_angular_refused(0.0, 9.5);
    }

    #[test]
    fn v2_angular_reader_enforces_source_upper_bound() {
        assert_v2_angular_refused(V2_REALLY_BIG_NUMBER.next_up(), 9.5);
    }

    #[test]
    fn v2_angular_nan_angle_anchors_error_at_angle_field() {
        let bytes = v2_payload(
            3,
            &[[1.0, 0.0], [0.0, 1.0]],
            "angle",
            "default",
            false,
            Some((f64::NAN, 9.5)),
        );
        let error = test_decode(
            &bytes,
            V2_ANGULAR,
            0..bytes.len(),
            MillimeterScale::IDENTITY,
            ArchiveVersion::V4,
        )
        .expect_err("NaN V2 angular angle");
        let expected_offset = bytes.len() - 16;
        assert!(
            matches!(
                error,
                crate::chunks::FramingError::Structural { offset, .. } if offset == expected_offset
            ),
            "expected offset {expected_offset}, got {error:?}"
        );
    }

    #[test]
    fn v2_common_reader_enforces_source_coordinate_upper_bound() {
        let mut bytes = v2_payload(
            1,
            &[[1.0, 2.0], [0.0, 0.0], [5.0, 0.0], [3.0, 0.0]],
            "user",
            "default",
            false,
            None,
        );
        let point_offset = 1 + 4 + 16 * 8 + 4;
        bytes[point_offset..point_offset + 8]
            .copy_from_slice(&V2_REALLY_BIG_NUMBER.next_up().to_le_bytes());
        let error = test_decode(
            &bytes,
            V2_LINEAR,
            0..bytes.len(),
            MillimeterScale::IDENTITY,
            ArchiveVersion::V4,
        )
        .expect_err("V2 annotation point outside source bound");
        assert!(
            matches!(
                error,
                crate::chunks::FramingError::Structural { ref message, .. }
                    if message.contains("outside the source bound")
            ),
            "{error:?}"
        );
    }

    fn payload(annotation_type: i32, family: &[u8]) -> Vec<u8> {
        dimension_payload(annotation_type, family, [0; 16], &plane(), None)
    }

    /// One V6+ dimension record payload with parameterized identity and layout.
    ///
    /// `dimstyle_wire` is the mixed-endian style UUID, `plane` the dimension
    /// plane, and `text_point` the authored plane-space text point; `None`
    /// leaves `use_default_text_point` set.
    pub(crate) fn dimension_payload(
        annotation_type: i32,
        family: &[u8],
        dimstyle_wire: [u8; 16],
        plane: &[u8],
        text_point: Option<[f64; 2]>,
    ) -> Vec<u8> {
        dimension_payload_with_arrow_fit(
            annotation_type,
            family,
            dimstyle_wire,
            plane,
            text_point,
            0,
            "",
        )
    }

    pub(crate) fn dimension_payload_with_arrow_fit(
        annotation_type: i32,
        family: &[u8],
        dimstyle_wire: [u8; 16],
        plane: &[u8],
        text_point: Option<[f64; 2]>,
        arrow_fit: i32,
        user_text: &str,
    ) -> Vec<u8> {
        let mut text = utf16_bytes("<>\n");
        text.extend(self::plane());
        text.extend(0.0_f64.to_le_bytes());
        text.extend(0.0_f64.to_le_bytes());
        text.extend(0_i32.to_le_bytes());
        text.extend(0_i32.to_le_bytes());
        text.extend(1.0_f64.to_le_bytes());
        text.push(0);

        let mut annotation = anonymous_chunk(ArchiveVersion::V5, 0, &text);
        annotation.extend(dimstyle_wire);
        annotation.extend(plane);
        annotation.extend(annotation_type.to_le_bytes());
        annotation.extend(anonymous_chunk(ArchiveVersion::V5, 1, &[0]));
        annotation.extend(1.0_f64.to_le_bytes());
        annotation.extend(0.0_f64.to_le_bytes());
        annotation.push(1);

        let mut common = anonymous_chunk(ArchiveVersion::V5, 4, &annotation);
        common.extend(utf16_bytes(user_text));
        common.extend(0.0_f64.to_le_bytes());
        common.push(u8::from(text_point.is_none()));
        for value in text_point.unwrap_or([0.0, 0.0]) {
            common.extend(value.to_le_bytes());
        }
        common.extend([0, 0]);
        common.extend(arrow_fit.to_le_bytes());
        common.extend([0; 16]);
        common.extend(2.0_f64.to_le_bytes());
        common.extend(0_i32.to_le_bytes());

        let mut outer = anonymous_chunk(ArchiveVersion::V5, 1, &common);
        outer.extend(family);
        anonymous_chunk(ArchiveVersion::V5, 0, &outer)
    }

    fn legacy_annotation_payload(kind: i32, points: &[[f64; 2]]) -> Vec<u8> {
        crate::test_support::test_dump::LegacyAnnotation {
            kind,
            plane: plane(),
            points,
            text: "<>",
            user_positioned: 1,
            style_index: 4,
        }
        .chunk(ArchiveVersion::V5, 0, true, "formula", [-1, 17])
    }

    fn legacy_payload(kind: i32, points: &[[f64; 2]], family: &[f64]) -> Vec<u8> {
        let mut outer = legacy_annotation_payload(kind, points);
        for value in family {
            outer.extend(value.to_le_bytes());
        }
        anonymous_chunk(ArchiveVersion::V5, 0, &outer)
    }

    fn direct_legacy_payload(kind: i32, points: &[[f64; 2]], family: &[f64]) -> Vec<u8> {
        let mut bytes = vec![0x10];
        bytes.extend(
            crate::test_support::test_dump::LegacyAnnotation {
                kind,
                plane: plane(),
                points,
                text: "<>",
                user_positioned: 0,
                style_index: 4,
            }
            .fields(),
        );
        for value in family {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn decodes_dimension_families_and_measurements() {
        let archive = ArchiveVersion::V8;
        let linear_family = [3.0_f64, 4.0, 8.0, 9.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        let linear_bytes = payload(1, &linear_family);
        let linear = test_decode(
            &linear_bytes,
            LINEAR,
            0..linear_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(linear.measurement, 60.0);
        assert_eq!(linear.horizontal_direction.get(), [1.0, 0.0]);

        let radial_family = [3.0_f64, 4.0, 8.0, 9.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        let radial_bytes = payload(3, &radial_family);
        let radial = test_decode(
            &radial_bytes,
            RADIAL,
            0..radial_bytes.len(),
            MillimeterScale::IDENTITY,
            archive,
        )
        .expect("required invariant");
        assert_eq!(radial.measurement, 20.0);
        let outside_bytes =
            dimension_payload_with_arrow_fit(3, &radial_family, [0; 16], &plane(), None, 2, "");
        let outside = test_decode(
            &outside_bytes,
            RADIAL,
            0..outside_bytes.len(),
            MillimeterScale::IDENTITY,
            archive,
        )
        .expect("arrows-outside dimension");
        assert_eq!(outside.arrow_position, -1);

        let angular_family = [1.0_f64, 0.0, 0.0, 1.0, 2.0, 3.0, 1.0, 1.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        let angular_bytes = payload(2, &angular_family);
        let angular = test_decode(
            &angular_bytes,
            ANGULAR,
            0..angular_bytes.len(),
            MillimeterScale::IDENTITY,
            archive,
        )
        .expect("required invariant");
        assert_eq!(angular.measurement, std::f64::consts::FRAC_PI_2);

        let mut ordinate_family = 1_i32.to_le_bytes().to_vec();
        ordinate_family.extend(
            [-3.0_f64, 8.0, 2.0, 12.0, 1.5, 0.75]
                .into_iter()
                .flat_map(f64::to_le_bytes),
        );
        let ordinate_bytes = payload(6, &ordinate_family);
        let ordinate = test_decode(
            &ordinate_bytes,
            ORDINATE,
            0..ordinate_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(ordinate.measurement, 60.0);
        assert!(matches!(
            ordinate.definition,
            Definition::Ordinate {
                definition_point,
                leader_point,
                measured_direction: OrdinateAxis::X,
                kink_offsets,
            } if definition_point.get() == [-30.0, 80.0]
                && leader_point.get() == [20.0, 120.0]
                && kink_offsets.map(FiniteReal::get) == [15.0, 7.5]
        ));
    }

    #[test]
    fn unknown_modern_arrow_fit_is_malformed_and_default_is_zero() {
        let family = [3.0_f64, 4.0, 8.0, 9.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        for (wire, expected) in [(0, 0), (1, 1), (2, -1)] {
            let bytes =
                dimension_payload_with_arrow_fit(3, &family, [0; 16], &plane(), None, wire, "");
            let dimension = test_decode(
                &bytes,
                RADIAL,
                0..bytes.len(),
                MillimeterScale::IDENTITY,
                ArchiveVersion::V8,
            )
            .expect("admitted arrow fit");
            assert_eq!(dimension.arrow_position, expected);
        }
        let bytes = dimension_payload_with_arrow_fit(3, &family, [0; 16], &plane(), None, 3, "");
        let error = test_decode(
            &bytes,
            RADIAL,
            0..bytes.len(),
            MillimeterScale::IDENTITY,
            ArchiveVersion::V8,
        )
        .expect_err("unknown arrow fit");
        assert!(error.to_string().contains("arrow fit"), "{error}");

        for (wire, expected) in [(-1_i32, Some(-1)), (0, Some(0)), (1, Some(1)), (2, None)] {
            let bytes = wire.to_le_bytes();
            let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("arrow field");
            assert_eq!(
                super::read_arrow_position(&mut reader, super::ArrowFitWire::Legacy).ok(),
                expected
            );
        }
    }

    #[test]
    fn decodes_legacy_dimension_families_into_common_semantics() {
        let archive = ArchiveVersion::V8;
        let linear_bytes = legacy_payload(
            1,
            &[[0.0, 0.0], [0.0, 5.0], [3.0, 0.0], [3.0, 5.0], [1.0, 5.0]],
            &[],
        );
        let linear = test_decode(
            &linear_bytes,
            V5_LINEAR,
            0..linear_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(linear.measurement, 30.0);
        assert_eq!(linear.annotation_type, 5);
        assert!(linear.allow_text_scaling);
        let DimensionFamily::Legacy { dimstyle_index, .. } = linear.family else {
            panic!("legacy linear dimension");
        };
        assert_eq!(dimstyle_index, 17);
        assert_eq!(linear.user_text, "formula");
        assert!(matches!(
            linear.definition,
            Definition::Linear {
                definition_point,
                dimension_line_point
            } if definition_point.get() == [30.0, 0.0]
                && dimension_line_point.get() == [15.0, 50.0]
        ));

        let radial_bytes =
            legacy_payload(4, &[[1.0, 2.0], [4.0, 6.0], [7.0, 8.0], [6.0, 8.0]], &[]);
        let radial = test_decode(
            &radial_bytes,
            V5_RADIAL,
            0..radial_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(radial.measurement, 100.0);
        assert_eq!(radial.annotation_type, 3);
        assert!(matches!(
            radial.definition,
            Definition::Radial {
                radius_point,
                dimension_line_point,
                diameter: true
            } if radius_point.get() == [30.0, 40.0]
                && dimension_line_point.get() == [60.0, 60.0]
        ));

        let angular_bytes = legacy_payload(
            3,
            &[[2.0, 2.0], [2.0, 0.0], [0.0, 3.0], [1.0, 1.0]],
            &[std::f64::consts::FRAC_PI_2, 5.0],
        );
        let angular = test_decode(
            &angular_bytes,
            V5_ANGULAR,
            0..angular_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(angular.measurement, std::f64::consts::FRAC_PI_2);
        let Definition::Angular {
            first_direction,
            second_direction,
            dimension_line_point,
            first_extension_offset,
            second_extension_offset,
        } = angular.definition
        else {
            panic!("expected angular definition");
        };
        assert_eq!(first_direction.get(), [1.0, 0.0]);
        assert!((second_direction[0]).abs() < 1.0e-12);
        assert!((second_direction[1] - 1.0).abs() < 1.0e-12);
        assert!((dimension_line_point[0] - 50.0 / 2.0_f64.sqrt()).abs() < 1.0e-12);
        assert!((dimension_line_point[1] - 50.0 / 2.0_f64.sqrt()).abs() < 1.0e-12);
        assert_eq!(first_extension_offset.get(), -1.0);
        assert_eq!(second_extension_offset.get(), -1.0);

        let center_bytes = payload(8, &4.5_f64.to_le_bytes());
        let center = test_decode(
            &center_bytes,
            CENTERMARK,
            0..center_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(center.measurement, 0.0);
        assert!(matches!(
            center.definition,
            Definition::CenterMark { radius } if radius.get() == 45.0
        ));

        let annotation = legacy_annotation_payload(8, &[[4.0, -7.0], [4.0, 2.0]]);
        let mut wrapped = anonymous_chunk(ArchiveVersion::V5, 0, &annotation);
        wrapped.extend((-1_i32).to_le_bytes());
        wrapped.extend(1.25_f64.to_le_bytes());
        wrapped.extend(0.5_f64.to_le_bytes());
        let ordinate_bytes = anonymous_chunk(ArchiveVersion::V5, 1, &wrapped);
        let ordinate = test_decode(
            &ordinate_bytes,
            V5_ORDINATE,
            0..ordinate_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("required invariant");
        assert_eq!(ordinate.measurement, 40.0);
        assert!(matches!(
            ordinate.definition,
            Definition::Ordinate {
                definition_point,
                leader_point,
                measured_direction: OrdinateAxis::X,
                kink_offsets,
            } if definition_point.get() == [40.0, -70.0]
                && leader_point.get() == [40.0, 20.0]
                && kink_offsets.map(FiniteReal::get) == [12.5, 5.0]
        ));

        let mut extension = [0_u8; 16].to_vec();
        extension.extend((-1_i32).to_le_bytes());
        extension.extend(0_i32.to_le_bytes());
        extension.extend(2.0_f64.to_le_bytes());
        extension.extend([0_u8; 15]);
        extension.push(42);
        let mut extension = anonymous_chunk(ArchiveVersion::V5, 2, &extension);
        extension.extend([0x4d, 0xd4]);
        let descriptor = UserdataDescriptor::Known(ClassUserdata {
            range: 0..extension.len(),
            version: (1, 0),
            class_uuid: V5_DIM_EXTRA,
            item_uuid: V5_DIM_EXTRA,
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: 0..extension.len(),
        });
        let mut radial = radial;
        apply_userdata(
            &extension,
            std::slice::from_ref(&descriptor),
            archive,
            MillimeterScale::IDENTITY,
            &mut radial,
        )
        .expect("required invariant");
        assert_eq!(radial.measurement, 200.0);
        assert_eq!(radial.distance_scale.get(), 2.0);
        assert_eq!(radial.arrow_position, -1);
        assert_eq!(
            radial.detail_measured.to_string(),
            "00000000-0000-0000-0000-00000000002a"
        );

        let mut wrong_item_descriptor = descriptor.clone();
        let UserdataDescriptor::Known(ClassUserdata { item_uuid, .. }) = &mut wrong_item_descriptor
        else {
            panic!("expected known userdata");
        };
        *item_uuid = Uuid::nil();
        let mut wrong_item_radial = test_decode(
            &radial_bytes,
            V5_RADIAL,
            0..radial_bytes.len(),
            MillimeterScale::IDENTITY,
            archive,
        )
        .expect("fresh radial baseline");
        apply_userdata(
            &extension,
            std::slice::from_ref(&wrong_item_descriptor),
            archive,
            MillimeterScale::IDENTITY,
            &mut wrong_item_radial,
        )
        .expect("wrong dimension item UUID is not a matching extension");
        assert_eq!(wrong_item_radial.arrow_position, 0);
        assert_eq!(wrong_item_radial.distance_scale.get(), 1.0);
        assert!(wrong_item_radial.detail_measured.is_nil());

        let mut angular_extension = anonymous_chunk(
            ArchiveVersion::V5,
            0,
            &[2.5_f64.to_le_bytes(), 4.0_f64.to_le_bytes()].concat(),
        );
        angular_extension.extend([0x6e, 0xe6]);
        let angular_descriptor = UserdataDescriptor::Known(ClassUserdata {
            range: 0..angular_extension.len(),
            version: (1, 0),
            class_uuid: V5_ANGULAR_EXTRA,
            item_uuid: V5_ANGULAR_EXTRA,
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: 0..angular_extension.len(),
        });
        let mut angular = angular;
        apply_userdata(
            &angular_extension,
            std::slice::from_ref(&angular_descriptor),
            archive,
            crate::test_support::millimeter_scale(10.0),
            &mut angular,
        )
        .expect("required invariant");
        assert!(matches!(
            angular.definition,
            Definition::Angular {
                first_extension_offset,
                second_extension_offset,
                ..
            } if first_extension_offset.get() == 25.0 && second_extension_offset.get() == 40.0
        ));

        let mut wrong_item_descriptor = angular_descriptor.clone();
        let UserdataDescriptor::Known(ClassUserdata { item_uuid, .. }) = &mut wrong_item_descriptor
        else {
            panic!("expected known userdata");
        };
        *item_uuid = Uuid::nil();
        let mut wrong_item_angular = test_decode(
            &angular_bytes,
            V5_ANGULAR,
            0..angular_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("fresh angular baseline");
        apply_userdata(
            &angular_extension,
            std::slice::from_ref(&wrong_item_descriptor),
            archive,
            crate::test_support::millimeter_scale(10.0),
            &mut wrong_item_angular,
        )
        .expect("wrong item UUID is not a matching extension");
        assert!(matches!(
            wrong_item_angular.definition,
            Definition::Angular {
                first_extension_offset,
                second_extension_offset,
                ..
            } if first_extension_offset.get() == -1.0 && second_extension_offset.get() == -1.0
        ));

        let second_extension = anonymous_chunk(
            ArchiveVersion::V5,
            0,
            &[9.0_f64.to_le_bytes(), 11.0_f64.to_le_bytes()].concat(),
        );
        let second_start = angular_extension.len();
        let mut combined = angular_extension.clone();
        combined.extend(second_extension);
        let mut second_descriptor = angular_descriptor.clone();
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
        let mut duplicate_angular = angular;
        apply_userdata(
            &combined,
            &[angular_descriptor, second_descriptor],
            archive,
            crate::test_support::millimeter_scale(10.0),
            &mut duplicate_angular,
        )
        .expect("first duplicate extension");
        assert!(matches!(
            duplicate_angular.definition,
            Definition::Angular {
                first_extension_offset,
                second_extension_offset,
                ..
            } if first_extension_offset.get() == 25.0 && second_extension_offset.get() == 40.0
        ));
    }

    #[test]
    fn v4_legacy_dimension_writer_bands_match_source() {
        let archive = ArchiveVersion::V4;
        let linear_bytes = direct_legacy_payload(
            1,
            &[[0.0, 0.0], [0.0, 5.0], [3.0, 0.0], [3.0, 5.0], [1.0, 5.0]],
            &[],
        );
        let linear = test_decode(
            &linear_bytes,
            V5_LINEAR,
            0..linear_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("V4 linear common payload is direct");
        assert_eq!(linear.measurement, 30.0);

        let radial_bytes = direct_legacy_payload(
            4,
            &[[1.0, 2.0], [4.0, 6.0], [7.0, 8.0], [6.0, 8.0], [7.0, 8.0]],
            &[],
        );
        let radial = test_decode(
            &radial_bytes,
            V5_RADIAL,
            0..radial_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("V4 radial common payload is direct");
        assert_eq!(radial.measurement, 100.0);

        let angular_bytes = direct_legacy_payload(
            3,
            &[[2.0, 2.0], [2.0, 0.0], [0.0, 3.0], [1.0, 1.0]],
            &[std::f64::consts::FRAC_PI_2, 5.0],
        );
        let angular = test_decode(
            &angular_bytes,
            V5_ANGULAR,
            0..angular_bytes.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("V4 angular common payload and suffix are direct");
        assert_eq!(angular.measurement, std::f64::consts::FRAC_PI_2);

        let direct_common = direct_legacy_payload(8, &[[4.0, -7.0], [4.0, 2.0]], &[]);
        let inner = anonymous_chunk(ArchiveVersion::V4, 0, &direct_common);
        let mut ordinate_body = inner;
        ordinate_body.extend((-1_i32).to_le_bytes());
        ordinate_body.extend(1.25_f64.to_le_bytes());
        ordinate_body.extend(0.5_f64.to_le_bytes());
        let ordinate_outer = anonymous_chunk(ArchiveVersion::V4, 1, &ordinate_body);
        let ordinate = test_decode(
            &ordinate_outer,
            V5_ORDINATE,
            0..ordinate_outer.len(),
            crate::test_support::millimeter_scale(10.0),
            archive,
        )
        .expect("V4 ordinate keeps its outer wrapper and direct common child");
        assert_eq!(ordinate.measurement, 40.0);
        assert!(matches!(
            ordinate.definition,
            Definition::Ordinate {
                measured_direction: OrdinateAxis::X,
                kink_offsets,
                ..
            } if kink_offsets.map(FiniteReal::get) == [12.5, 5.0]
        ));
    }

    #[test]
    fn dimension_style_override_crc_warning_is_preserved() {
        let mut style_body = Vec::new();
        style_body.extend([0_u8; 4]);
        let mut style_wrapper = crate::test_support::test_dump::class_wrapper(
            ArchiveVersion::V5,
            crate::presentation::DIMSTYLE.to_wire(),
            &style_body,
        );
        // Corrupt the class-UUID chunk CRC byte (outer 12B + uuid chunk 12B hdr + 16B uuid + 4B crc - 1)
        // so parse_class_wrapper records an IntegrityFailure warning.
        style_wrapper[43] ^= 1;
        let mut override_body = vec![1_u8];
        override_body.extend(style_wrapper);
        let override_chunk = anonymous_chunk(ArchiveVersion::V5, 1, &override_body);

        let mut text = utf16_bytes("<>\n");
        text.extend(self::plane());
        text.extend(0.0_f64.to_le_bytes());
        text.extend(0.0_f64.to_le_bytes());
        text.extend(0_i32.to_le_bytes());
        text.extend(0_i32.to_le_bytes());
        text.extend(1.0_f64.to_le_bytes());
        text.push(0);

        let mut annotation = anonymous_chunk(ArchiveVersion::V5, 0, &text);
        annotation.extend([0x11; 16]);
        annotation.extend(self::plane());
        annotation.extend(1_i32.to_le_bytes());
        annotation.extend(override_chunk);
        annotation.extend(1.0_f64.to_le_bytes());
        annotation.extend(0.0_f64.to_le_bytes());
        annotation.push(1);

        let mut common = anonymous_chunk(ArchiveVersion::V5, 4, &annotation);
        common.extend(utf16_bytes(""));
        common.extend(0.0_f64.to_le_bytes());
        common.push(1);
        common.extend(0.0_f64.to_le_bytes());
        common.extend(0.0_f64.to_le_bytes());
        common.extend([0, 0]);
        common.extend(0_i32.to_le_bytes());
        common.extend([0; 16]);
        common.extend(2.0_f64.to_le_bytes());
        common.extend(0_i32.to_le_bytes());
        let linear_family = [3.0_f64, 4.0, 8.0, 9.0]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        let mut outer = anonymous_chunk(ArchiveVersion::V5, 1, &common);
        outer.extend(linear_family);
        let payload = anonymous_chunk(ArchiveVersion::V5, 0, &outer);
        let dim = test_decode(
            &payload,
            LINEAR,
            0..payload.len(),
            crate::test_support::millimeter_scale(1.0),
            ArchiveVersion::V5,
        )
        .expect("CRC warning on dimstyle override wrapper should not abort dimension decode");
        assert!(
            dim.warnings
                .iter()
                .any(|warning| warning.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
            "expected IntegrityFailure warning from dimstyle override wrapper: {:?}",
            dim.warnings
        );
    }
}
