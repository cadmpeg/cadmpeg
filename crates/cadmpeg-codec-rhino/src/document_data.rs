// SPDX-License-Identifier: Apache-2.0
//! Rhino document properties, selectors, previews, and setting identities.

use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;

use crate::loss::Diagnostics;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::FiniteReal;
use serde::Serialize;
use std::ops::Range;

use crate::chunks::{chunk_at, ArchiveVersion, BoundedReader, FramingError};
use crate::class_wrapper::{parse_userdata, require_long, require_short_zero, UserdataDescriptor};
use crate::container::{NativeInstall, Scan};
use crate::records::{OpaqueRecord, Record};
use crate::settings::{
    scaled_coordinate, utf16_retained, EarthAnchor, IoSettings, MeshParameters, MillimeterScale,
    PluginDeveloper, PluginSdk, UnitBinding, UnitSystem, UnitsAndTolerances,
};
use crate::wire::{flag_i32, Uuid};

const SETTINGS_TABLE: u32 = 0x1000_0015;
const ANNOTATION_SETTINGS: u32 = 0x2000_8034;
const GRID_DEFAULTS: u32 = 0x2000_803f;
const RENDER_SETTINGS: u32 = 0x2000_803d;
const RENDER_USERDATA: u32 = 0x2000_8136;
const ANONYMOUS: u32 = 0x4000_8000;
const CLASS_USERDATA: u32 = 0x0002_7ffd;
const CLASS_END: u32 = 0x8002_7fff;

#[derive(Debug, PartialEq, Eq)]
struct RenderUserdataDescriptor {
    source: Range<usize>,
    items: Vec<UserdataDescriptor>,
    unknown_chunks: Vec<Range<usize>>,
    suffix: Range<usize>,
}

#[derive(Debug, Serialize)]
struct RevisionRecord {
    id: String,
    source_offset: u64,
    created_by: String,
    created_utc_fields: [i32; 8],
    last_edited_by: String,
    last_edited_utc_fields: [i32; 8],
    revision_count: i32,
}

#[derive(Debug, Serialize)]
struct NotesRecord {
    id: String,
    source_offset: u64,
    html: bool,
    text: String,
    visible: bool,
    window_rectangle: [i32; 4],
    locked: bool,
}

#[derive(Debug, Serialize)]
struct ApplicationRecord {
    id: String,
    source_offset: u64,
    name: String,
    url: String,
    details: String,
}

#[derive(Debug, Serialize)]
struct DocumentSettingsRecord {
    id: String,
    writer_version: Option<i64>,
    archive_file_name: Option<String>,
    model_url: Option<String>,
    current_layer_index: Option<i64>,
    current_material_index: Option<i32>,
    current_material_source: Option<i32>,
    current_color: Option<NativeBytes<[u8; 4]>>,
    current_color_source: Option<i32>,
    current_wire_density: Option<i64>,
    current_font_index: Option<i64>,
    current_dimension_style_index: Option<i64>,
}

#[derive(Debug, Serialize)]
struct MeshParametersRecord {
    id: String,
    source_offset: u64,
    #[serde(flatten)]
    parameters: MeshParameters,
}

#[derive(Debug, Serialize)]
struct PluginReferenceRecord {
    id: String,
    source_offset: u64,
    version: (i32, i32),
    uuid: String,
    plugin_type: i32,
    name: String,
    plugin_version: String,
    filename: String,
    developer: Option<PluginDeveloper>,
    sdk: Option<PluginSdk>,
}

#[derive(Debug, Serialize)]
struct PageUnitsRecord {
    unit_value: i32,
    unit_system: String,
    custom_unit_name: Option<String>,
    custom_meters_per_unit: Option<f64>,
    millimeters_per_unit: Option<f64>,
    absolute_tolerance: Option<f64>,
    absolute_tolerance_millimeters: Option<f64>,
    angular_tolerance: Option<f64>,
    relative_tolerance: Option<f64>,
    distance_display_mode: Option<i32>,
    distance_display_precision: Option<i32>,
}

impl From<&UnitsAndTolerances> for PageUnitsRecord {
    fn from(units: &UnitsAndTolerances) -> Self {
        let (unit_system, custom_unit_name, custom_meters_per_unit) = match &units.unit {
            UnitSystem::None => ("none".to_owned(), None, None),
            UnitSystem::Unset => ("unset".to_owned(), None, None),
            UnitSystem::Standard(value) => (format!("standard:{}", value.value()), None, None),
            UnitSystem::Custom(custom) => (
                format!("custom:{}", custom.name()),
                Some(custom.name().to_owned()),
                Some(custom.meters_per_unit().get()),
            ),
        };
        Self {
            unit_value: units.unit.value(),
            unit_system,
            custom_unit_name,
            custom_meters_per_unit,
            millimeters_per_unit: units.millimeters_per_unit(),
            absolute_tolerance: units
                .absolute_tolerance
                .map(cadmpeg_ir::scalar::PositiveReal::get),
            absolute_tolerance_millimeters: units
                .absolute_tolerance_millimeters()
                .map(cadmpeg_ir::scalar::PositiveLength::get),
            angular_tolerance: units
                .angular_tolerance
                .map(cadmpeg_ir::scalar::PositiveAngle::get),
            relative_tolerance: units
                .relative_tolerance
                .map(cadmpeg_ir::scalar::PositiveReal::get),
            distance_display_mode: units.distance_display.map(|display| display.mode),
            distance_display_precision: units.distance_display.map(|display| display.precision),
        }
    }
}

#[derive(Debug, Serialize)]
struct EarthAnchorRecord {
    version: (i32, i32),
    latitude: f64,
    longitude: f64,
    elevation: f64,
    model_point: [f64; 3],
    model_north: [f64; 3],
    model_east: [f64; 3],
    legacy_elevation_reference: Option<i32>,
    anchor_uuid: Option<String>,
    name: Option<String>,
    description: Option<String>,
    url: Option<String>,
    url_tag: Option<String>,
    earth_coordinate_system: Option<i32>,
}

impl From<&EarthAnchor> for EarthAnchorRecord {
    fn from(anchor: &EarthAnchor) -> Self {
        Self {
            version: anchor.version,
            latitude: anchor.latitude,
            longitude: anchor.longitude,
            elevation: anchor.elevation,
            model_point: anchor.model_point,
            model_north: anchor.model_north,
            model_east: anchor.model_east,
            legacy_elevation_reference: anchor.legacy_elevation_reference,
            anchor_uuid: anchor.anchor_uuid.map(|id| format!("{id}")),
            name: anchor.name.clone(),
            description: anchor.description.clone(),
            url: anchor.url.clone(),
            url_tag: anchor.url_tag.clone(),
            earth_coordinate_system: anchor.earth_coordinate_system,
        }
    }
}

#[derive(Debug, Serialize)]
struct SettingsCurrentUuidsRecord {
    layer: Option<String>,
    render_material: Option<String>,
    line_pattern: Option<String>,
    text_style: Option<String>,
    dimension_style: Option<String>,
    hatch_pattern: Option<String>,
}

#[derive(Debug, Serialize)]
struct SettingsAttributesRecord {
    id: String,
    source_offset: u64,
    version: (u8, u8),
    linetype_display_scale: FiniteReal,
    current_plot_color: NativeBytes<[u8; 4]>,
    current_plot_color_source: i32,
    current_linetype_index: i32,
    current_linetype_source: i32,
    page_units: Option<PageUnitsRecord>,
    active_view_uuid: Option<String>,
    model_basepoint: Option<[f64; 3]>,
    earth_anchor: Option<EarthAnchorRecord>,
    save_texture_bitmaps: Option<bool>,
    io_settings: Option<IoSettings>,
    custom_render_mesh: Option<MeshParameters>,
    current_uuids: Option<SettingsCurrentUuidsRecord>,
}

#[derive(Debug, Serialize)]
struct PreviewRecord {
    id: String,
    source_offset: u64,
    byte_len: u64,
    compressed: bool,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct SettingRecord {
    id: String,
    source_offset: u64,
    byte_len: u64,
    typecode: String,
    sha256: String,
    parse_error: Option<String>,
}

#[derive(Debug, Serialize)]
struct AnnotationSettingsRecord {
    id: String,
    source_offset: u64,
    dimension_scale: FiniteReal,
    text_height_mm: FiniteReal,
    extension_line_extension_mm: FiniteReal,
    extension_line_offset_mm: FiniteReal,
    arrow_length_mm: FiniteReal,
    arrow_width_mm: FiniteReal,
    center_mark_mm: FiniteReal,
    dimension_units: u32,
    arrow_type: i32,
    angular_units: i32,
    length_format: i32,
    angle_format: i32,
    obsolete_text_alignment: u32,
    resolution: i32,
    font_face: String,
    world_view_text_scale: Option<FiniteReal>,
    annotation_scaling: Option<bool>,
    world_view_hatch_scale: Option<FiniteReal>,
    hatch_scaling: Option<bool>,
    model_space_annotation_scaling: Option<bool>,
    layout_space_annotation_scaling: Option<bool>,
    use_dimension_layer: Option<bool>,
    dimension_layer_uuid: Option<String>,
}

#[derive(Debug, Serialize)]
struct GridDefaultsRecord {
    id: String,
    source_offset: u64,
    grid_spacing_mm: FiniteReal,
    snap_spacing_mm: FiniteReal,
    grid_line_count: i32,
    thick_line_frequency: i32,
    show_grid: bool,
    show_grid_axes: bool,
    show_world_axes: bool,
}

#[derive(Debug, Serialize)]
struct RenderSettingsRecord {
    id: String,
    source_offset: u64,
    #[serde(flatten)]
    image_flags: RenderImageFlags,
    image_width_pixels: i32,
    image_height_pixels: i32,
    image_dpi: Option<f64>,
    image_unit_system: Option<u32>,
    ambient_light: NativeBytes<[u8; 4]>,
    background_style: i32,
    background_color: NativeBytes<[u8; 4]>,
    background_bottom_color: Option<NativeBytes<[u8; 4]>>,
    background_bitmap_path: String,
    #[serde(flatten)]
    lighting_flags: RenderLightingFlags,
    #[serde(flatten)]
    surface_flags: RenderSurfaceFlags,
    #[serde(flatten)]
    detail_flags: RenderDetailFlags,
    antialias_style: i32,
    shadowmap_style: i32,
    shadowmap_size_pixels: [i32; 2],
    shadowmap_offset_mm: FiniteReal,
    obsolete_focal_blur: Option<[f64; 5]>,
    rendering_source: Option<i32>,
    specific_viewport: String,
    named_view: String,
    snapshot: String,
    force_viewport_aspect_ratio: Option<bool>,
}

#[derive(Debug, Serialize)]
struct RenderImageFlags {
    custom_image_size: bool,
    scale_background_to_fit: bool,
    transparent_background: bool,
}

#[derive(Debug, Serialize)]
struct RenderLightingFlags {
    use_hidden_lights: bool,
    depth_cue: bool,
    flat_shade: bool,
}

#[derive(Debug, Serialize)]
struct RenderSurfaceFlags {
    render_backfaces: bool,
    render_points: bool,
    render_curves: bool,
}

#[derive(Debug, Serialize)]
struct RenderDetailFlags {
    render_isoparams: bool,
    render_mesh_edges: bool,
    render_annotations: bool,
}

fn length(
    reader: &mut BoundedReader<'_>,
    scale: MillimeterScale,
) -> Result<FiniteReal, FramingError> {
    scaled_coordinate(reader.f64()?, scale).map_err(|unscaled| {
        unscaled.charge(FramingError::structural(
            reader.position(),
            "scaled setting length is invalid",
        ))
    })
}

fn annotation_scale(reader: &mut BoundedReader<'_>) -> Result<FiniteReal, FramingError> {
    let value = reader.f64()?;
    FiniteReal::new(value).ok_or_else(|| {
        FramingError::structural(reader.position(), "annotation scale is non-finite")
    })
}

fn annotation_settings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    body: std::ops::Range<usize>,
    source_offset: usize,
    scale: MillimeterScale,
) -> Result<AnnotationSettingsRecord, FramingError> {
    let mut reader = BoundedReader::new(data, body.start, body.end)?;
    let packed = reader.u8()?;
    let minor = packed & 0x0f;
    if packed >> 4 != 1 {
        return Err(FramingError::unsupported(
            reader.position(),
            "annotation-settings version is unsupported",
        ));
    }
    let dimension_scale = annotation_scale(&mut reader)?;
    let value = AnnotationSettingsRecord {
        id: "rhino:document:annotation_settings#current".to_owned(),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        dimension_scale,
        text_height_mm: length(&mut reader, scale)?,
        extension_line_extension_mm: length(&mut reader, scale)?,
        extension_line_offset_mm: length(&mut reader, scale)?,
        arrow_length_mm: length(&mut reader, scale)?,
        arrow_width_mm: length(&mut reader, scale)?,
        center_mark_mm: length(&mut reader, scale)?,
        dimension_units: reader.u32()?,
        arrow_type: reader.i32()?,
        angular_units: reader.i32()?,
        length_format: reader.i32()?,
        angle_format: reader.i32()?,
        obsolete_text_alignment: reader.u32()?,
        resolution: reader.i32()?,
        font_face: utf16_retained(ctx, &mut reader, "Rhino annotation font face")?,
        world_view_text_scale: (minor >= 1)
            .then(|| annotation_scale(&mut reader))
            .transpose()?,
        annotation_scaling: (minor >= 1).then(|| reader.bool()).transpose()?,
        world_view_hatch_scale: (minor >= 2)
            .then(|| annotation_scale(&mut reader))
            .transpose()?,
        hatch_scaling: (minor >= 2).then(|| reader.bool()).transpose()?,
        model_space_annotation_scaling: (minor >= 3).then(|| reader.bool()).transpose()?,
        layout_space_annotation_scaling: (minor >= 3).then(|| reader.bool()).transpose()?,
        use_dimension_layer: (minor >= 4).then(|| reader.bool()).transpose()?,
        dimension_layer_uuid: if minor >= 4 {
            let id = Uuid::from_wire(reader.array()?);
            if id.is_nil() {
                None
            } else {
                Some(format!("{id}"))
            }
        } else {
            None
        },
    };
    reader.skip_remaining()?;
    Ok(value)
}

fn grid_defaults(
    data: &[u8],
    body: std::ops::Range<usize>,
    source_offset: usize,
    scale: MillimeterScale,
) -> Result<GridDefaultsRecord, FramingError> {
    let mut reader = BoundedReader::new(data, body.start, body.end)?;
    if reader.u8()? >> 4 != 1 {
        return Err(FramingError::unsupported(
            reader.position(),
            "grid-default version is unsupported",
        ));
    }
    let value = GridDefaultsRecord {
        id: "rhino:document:grid_defaults#current".to_owned(),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        grid_spacing_mm: length(&mut reader, scale)?,
        snap_spacing_mm: length(&mut reader, scale)?,
        grid_line_count: reader.i32()?,
        thick_line_frequency: reader.i32()?,
        show_grid: flag_i32(&mut reader)?,
        show_grid_axes: flag_i32(&mut reader)?,
        show_world_axes: flag_i32(&mut reader)?,
    };
    reader.skip_remaining()?;
    Ok(value)
}

fn render_settings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    body: std::ops::Range<usize>,
    source_offset: usize,
    archive: ArchiveVersion,
    scale: MillimeterScale,
) -> Result<RenderSettingsRecord, FramingError> {
    let modern = data.get(body.start).copied() == Some(0);
    let (mut reader, minor, legacy_version) = if modern {
        let chunk = chunk_at(data, body.start, body.end, archive, false)?;
        if chunk.typecode != ANONYMOUS || chunk.short() {
            return Err(FramingError::Structural {
                offset: body.start,
                message: "render-settings wrapper is invalid".to_string(),
            });
        }
        let mut reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
        let (major, minor) = (reader.i32()?, reader.i32()?);
        if major != 1 || minor < 0 {
            return Err(FramingError::unsupported(
                reader.position(),
                "render-settings version is unsupported",
            ));
        }
        (reader, Some(minor), None)
    } else {
        let mut reader = BoundedReader::new(data, body.start, body.end)?;
        let version = reader.i32()?;
        if !(100..200).contains(&version) {
            return Err(FramingError::unsupported(
                reader.position(),
                "legacy render-settings version is unsupported",
            ));
        }
        (reader, None, Some(version))
    };
    let custom_image_size = if modern {
        reader.bool()?
    } else {
        flag_i32(&mut reader)?
    };
    let image_width_pixels = reader.i32()?;
    let image_height_pixels = reader.i32()?;
    let (image_dpi, image_unit_system) = if modern {
        (Some(reader.f64()?), Some(reader.u32()?))
    } else {
        (None, None)
    };
    let ambient_light = reader.array()?;
    let background_style = reader.i32()?;
    let background_color = reader.array()?;
    let background_bottom_color = modern.then(|| reader.array()).transpose()?;
    let background_bitmap_path =
        utf16_retained(ctx, &mut reader, "Rhino render background bitmap path")?;
    let read_flag = |reader: &mut BoundedReader<'_>| {
        if modern {
            reader.bool()
        } else {
            flag_i32(reader)
        }
    };
    let use_hidden_lights = read_flag(&mut reader)?;
    let depth_cue = read_flag(&mut reader)?;
    let flat_shade = read_flag(&mut reader)?;
    let render_backfaces = read_flag(&mut reader)?;
    let render_points = read_flag(&mut reader)?;
    let render_curves = read_flag(&mut reader)?;
    let render_isoparams = read_flag(&mut reader)?;
    let render_mesh_edges = read_flag(&mut reader)?;
    let render_annotations = read_flag(&mut reader)?;
    let (scale_background_to_fit, transparent_background) = if modern {
        (reader.bool()?, reader.bool()?)
    } else {
        (false, false)
    };
    let antialias_style = reader.i32()?;
    let shadowmap_style = reader.i32()?;
    let shadowmap_size_pixels = [reader.i32()?, reader.i32()?];
    let shadowmap_offset_mm = length(&mut reader, scale)?;
    let obsolete_focal_blur = if minor.is_some_and(|minor| minor >= 1) {
        Some([
            f64::from(reader.i32()?),
            reader.f64()?,
            reader.f64()?,
            reader.f64()?,
            f64::from(reader.i32()?),
        ])
    } else {
        None
    };
    let (rendering_source, specific_viewport, named_view, snapshot) =
        if minor.is_some_and(|minor| minor >= 2) {
            (
                Some(reader.i32()?),
                utf16_retained(ctx, &mut reader, "Rhino render specific viewport")?,
                utf16_retained(ctx, &mut reader, "Rhino render named view")?,
                utf16_retained(ctx, &mut reader, "Rhino render snapshot")?,
            )
        } else {
            (None, String::new(), String::new(), String::new())
        };
    let force_viewport_aspect_ratio = if minor.is_some_and(|minor| minor >= 3) {
        Some(reader.bool()?)
    } else {
        None
    };
    let (image_dpi, image_unit_system, background_bottom_color, scale_background_to_fit) = if modern
    {
        (
            image_dpi,
            image_unit_system,
            background_bottom_color,
            scale_background_to_fit,
        )
    } else {
        let version = legacy_version.ok_or_else(|| {
            FramingError::structural(
                reader.position(),
                "legacy render-settings branch has no parsed version",
            )
        })?;
        let dpi = (version >= 101).then(|| reader.f64()).transpose()?;
        let units = (version >= 101).then(|| reader.u32()).transpose()?;
        let bottom = (version >= 102).then(|| reader.array()).transpose()?;
        let fit = if version >= 103 {
            reader.bool()?
        } else {
            false
        };
        (dpi, units, bottom, fit)
    };
    reader.skip_remaining()?;
    Ok(RenderSettingsRecord {
        id: "rhino:document:render_settings#current".to_owned(),
        source_offset: cadmpeg_core::decode::u64_from_index(source_offset),
        image_flags: RenderImageFlags {
            custom_image_size,
            scale_background_to_fit,
            transparent_background,
        },
        image_width_pixels,
        image_height_pixels,
        image_dpi,
        image_unit_system,
        ambient_light: (ambient_light).into(),
        background_style,
        background_color: (background_color).into(),
        background_bottom_color: (background_bottom_color).map(Into::into),
        background_bitmap_path,
        lighting_flags: RenderLightingFlags {
            use_hidden_lights,
            depth_cue,
            flat_shade,
        },
        surface_flags: RenderSurfaceFlags {
            render_backfaces,
            render_points,
            render_curves,
        },
        detail_flags: RenderDetailFlags {
            render_isoparams,
            render_mesh_edges,
            render_annotations,
        },
        antialias_style,
        shadowmap_style,
        shadowmap_size_pixels,
        shadowmap_offset_mm,
        obsolete_focal_blur,
        rendering_source,
        specific_viewport,
        named_view,
        snapshot,
        force_viewport_aspect_ratio,
    })
}

fn render_userdata(
    data: &[u8],
    record: &Record,
    archive: ArchiveVersion,
    checksum_warnings: &mut Diagnostics,
) -> Result<RenderUserdataDescriptor, FramingError> {
    let mut offset = record.body().start;
    let mut items = Vec::new();
    let mut unknown_chunks = Vec::new();
    while offset < record.body().end {
        let chunk = chunk_at(data, offset, record.body().end, archive, false)?;
        match chunk.typecode {
            CLASS_USERDATA => {
                require_long(&chunk, CLASS_USERDATA)?;

                let item = parse_userdata(data, &chunk, archive, checksum_warnings)?;
                items.push(item);
                offset = chunk.next_offset();
            }
            CLASS_END => {
                require_short_zero(&chunk, CLASS_END)?;
                return Ok(RenderUserdataDescriptor {
                    source: record.range.clone(),
                    items,
                    unknown_chunks,
                    suffix: chunk.next_offset()..record.body().end,
                });
            }
            0 => {
                return Err(FramingError::structural(
                    chunk.header_start,
                    "render userdata contains a zero typecode",
                ));
            }
            _ => {
                unknown_chunks.push(chunk.range());
                offset = chunk.next_offset();
            }
        }
    }
    Err(FramingError::structural(
        record.body().end,
        "render userdata is missing its class end",
    ))
}

fn numbered_id(prefix: &str, index: usize) -> String {
    format!("{prefix}{index:04}")
}

fn typecode_text(typecode: u32) -> String {
    format!("{typecode:#010x}")
}

fn sha256_text(bytes: &[u8]) -> String {
    let digest = cadmpeg_ir::hash::sha256(bytes);
    format!("{}", cadmpeg_ir::hash::LowerHex(&digest))
}

pub(crate) fn install(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan<'_>,
    ir: &mut CadIr,
) -> Result<NativeInstall, CodecError> {
    let properties = &scan.metadata.properties;
    let mut revisions = Vec::new();
    if let Some(value) = &properties.revision_history {
        revisions.push(RevisionRecord {
            id: "rhino:document:revision#current".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(value.source.range.start),
            created_by: value.created_by.clone(),
            created_utc_fields: value.created.fields,
            last_edited_by: value.last_edited_by.clone(),
            last_edited_utc_fields: value.last_edited.fields,
            revision_count: value.revision_count,
        });
    }
    let mut notes = Vec::new();
    if let Some(value) = &properties.notes {
        notes.push(NotesRecord {
            id: "rhino:document:notes#current".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(value.source.range.start),
            html: value.html,
            text: value.text.clone(),
            visible: value.visible,
            window_rectangle: value.rectangle,
            locked: value.locked,
        });
    }
    let mut applications = Vec::new();
    if let Some(value) = &properties.application {
        applications.push(ApplicationRecord {
            id: "rhino:document:application#writer".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(value.source.range.start),
            name: value.name.clone(),
            url: value.url.clone(),
            details: value.details.clone(),
        });
    }
    let settings = &scan.metadata.settings;
    let document_settings = [DocumentSettingsRecord {
        id: "rhino:document:settings#current".to_owned(),
        writer_version: properties.writer_version,
        archive_file_name: properties
            .as_file_name
            .as_deref()
            .map(std::borrow::ToOwned::to_owned),
        model_url: settings
            .model_url
            .as_deref()
            .map(std::borrow::ToOwned::to_owned),
        current_layer_index: settings.current_layer,
        current_material_index: settings.current_material.map(|selection| selection.value),
        current_material_source: settings.current_material.map(|selection| selection.source),
        current_color: (settings.current_color.map(|selection| selection.value)).map(Into::into),
        current_color_source: settings.current_color.map(|selection| selection.source),
        current_wire_density: settings.current_wire_density,
        current_font_index: settings.current_font,
        current_dimension_style_index: settings.current_dimstyle,
    }];
    let mut previews = Vec::new();
    for (index, value) in properties.previews.iter().enumerate() {
        previews.push(PreviewRecord {
            id: numbered_id("rhino:document:preview#", index),
            source_offset: cadmpeg_core::decode::u64_from_index(value.source.range.start),
            byte_len: cadmpeg_core::decode::u64_from_index(value.source.range.len()),
            compressed: value.compressed,
            sha256: sha256_text(&scan.data[value.source.range.clone()]),
        });
    }
    let mut setting_records = Vec::new();
    for (index, value) in settings.unsupported.iter().enumerate() {
        setting_records.push(SettingRecord {
            id: numbered_id("rhino:document:setting#", index),
            source_offset: cadmpeg_core::decode::u64_from_index(value.source.range.start),
            byte_len: cadmpeg_core::decode::u64_from_index(value.source.range.len()),
            typecode: typecode_text(value.typecode),
            sha256: sha256_text(&scan.data[value.source.range.clone()]),
            parse_error: None,
        });
    }
    let binding = UnitBinding::from_units(settings.units.as_ref());
    let mut annotations = Vec::new();
    let mut grids = Vec::new();
    let mut renders = Vec::new();
    let mut losses = Vec::new();
    let mut opaque_records = Vec::new();
    for table in &scan.tables {
        if table.typecode & !0x0000_8000 != SETTINGS_TABLE {
            continue;
        }
        for record in &table.records {
            if matches!(
                record.typecode,
                ANNOTATION_SETTINGS | GRID_DEFAULTS | RENDER_SETTINGS
            ) && binding.neutral_scale().is_none()
            {
                let message = format!("setting record {:#010x} at offset {} was retained as complete source because the document has no physical millimetre binding ({})",
                record.typecode,
                record.range.start,
                binding.label());

                losses.push(crate::loss::RhinoLossCode::PresentationRecordDropped.note(&message));

                opaque_records.push(OpaqueRecord {
                    table_typecode: table.typecode,
                    record: record.clone(),
                });

                setting_records.push(SettingRecord {
                    id: numbered_id(
                        "rhino:document:setting#unit-binding-",
                        setting_records.len(),
                    ),
                    source_offset: cadmpeg_core::decode::u64_from_index(record.range.start),
                    byte_len: cadmpeg_core::decode::u64_from_index(record.range.len()),
                    typecode: typecode_text(record.typecode),
                    sha256: sha256_text(&scan.data[record.range.clone()]),
                    parse_error: Some(message),
                });
                continue;
            }
            let result = if record.typecode == ANNOTATION_SETTINGS {
                let Some(scale) = binding.neutral_scale() else {
                    continue;
                };
                match annotation_settings(ctx, scan.data, record.body(), record.range.start, scale)
                {
                    Ok(value) => {
                        annotations.push(value);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            } else if record.typecode == GRID_DEFAULTS {
                let Some(scale) = binding.neutral_scale() else {
                    continue;
                };
                match grid_defaults(scan.data, record.body(), record.range.start, scale) {
                    Ok(value) => {
                        grids.push(value);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            } else if record.typecode == RENDER_SETTINGS {
                let Some(scale) = binding.neutral_scale() else {
                    continue;
                };
                match render_settings(
                    ctx,
                    scan.data,
                    record.body(),
                    record.range.start,
                    scan.archive,
                    scale,
                ) {
                    Ok(value) => {
                        renders.push(value);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            } else if record.typecode == RENDER_USERDATA {
                let mut checksum_warnings = Diagnostics::new();
                match render_userdata(scan.data, record, scan.archive, &mut checksum_warnings) {
                    Ok(_) => {
                        for warning in checksum_warnings {
                            let code = warning
                                .code
                                .unwrap_or(crate::loss::RhinoLossCode::IntegrityFailure);
                            losses.push(code.note(warning.message));
                        }
                        opaque_records.push(OpaqueRecord {
                            table_typecode: table.typecode,
                            record: record.clone(),
                        });
                        continue;
                    }
                    Err(error) => Err(error),
                }
            } else {
                continue;
            };
            if let Err(error) = result {
                let error = error.unless_limit()?;
                losses.push(crate::loss::RhinoLossCode::PresentationRecordDropped.note(
                    format_args!(
                        "setting record {:#010x} at offset {} could not be parsed: {error}",
                        record.typecode, record.range.start
                    ),
                ));
                opaque_records.push(OpaqueRecord {
                    table_typecode: table.typecode,
                    record: record.clone(),
                });

                setting_records.push(SettingRecord {
                    id: numbered_id("rhino:document:setting#error-", setting_records.len()),
                    source_offset: cadmpeg_core::decode::u64_from_index(record.range.start),
                    byte_len: cadmpeg_core::decode::u64_from_index(record.range.len()),
                    typecode: typecode_text(record.typecode),
                    sha256: sha256_text(&scan.data[record.range.clone()]),
                    parse_error: Some(format!("{error}")),
                });
            }
        }
    }
    let render_mesh_settings: Vec<MeshParametersRecord> = settings
        .render_mesh
        .iter()
        .map(|(source, parameters)| MeshParametersRecord {
            id: "rhino:document:render_mesh_settings#current".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(source.range.start),
            parameters: parameters.clone(),
        })
        .collect();
    let analysis_mesh_settings: Vec<MeshParametersRecord> = settings
        .analysis_mesh
        .iter()
        .map(|(source, parameters)| MeshParametersRecord {
            id: "rhino:document:analysis_mesh_settings#current".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(source.range.start),
            parameters: parameters.clone(),
        })
        .collect();
    let plugin_references: Vec<PluginReferenceRecord> = settings
        .plugins
        .iter()
        .enumerate()
        .map(|(index, plugin)| PluginReferenceRecord {
            id: numbered_id("rhino:document:plugin_reference#", index),
            source_offset: cadmpeg_core::decode::u64_from_index(plugin.source.range.start),
            version: plugin.version,
            uuid: format!("{}", plugin.uuid),
            plugin_type: plugin.plugin_type,
            name: plugin.name.clone(),
            plugin_version: plugin.plugin_version.clone(),
            filename: plugin.filename.clone(),
            developer: plugin.developer.clone(),
            sdk: plugin.sdk,
        })
        .collect();
    let settings_attributes: Vec<SettingsAttributesRecord> = settings
        .attributes
        .iter()
        .map(|attrs| SettingsAttributesRecord {
            id: "rhino:document:settings_attributes#current".to_owned(),
            source_offset: cadmpeg_core::decode::u64_from_index(attrs.source.range.start),
            version: attrs.version,
            linetype_display_scale: attrs.linetype_display_scale,
            current_plot_color: attrs.current_plot_color.into(),
            current_plot_color_source: attrs.current_plot_color_source,
            current_linetype_index: attrs.current_linetype_index,
            current_linetype_source: attrs.current_linetype_source,
            page_units: attrs.page_units.as_ref().map(PageUnitsRecord::from),
            active_view_uuid: attrs.active_view_uuid.map(|id| format!("{id}")),
            model_basepoint: attrs.model_basepoint,
            earth_anchor: attrs.earth_anchor.as_ref().map(EarthAnchorRecord::from),
            save_texture_bitmaps: attrs.save_texture_bitmaps,
            io_settings: attrs.io_settings,
            custom_render_mesh: attrs.custom_render_mesh.clone(),
            current_uuids: attrs.current_uuids.map(|uuids| SettingsCurrentUuidsRecord {
                layer: uuids.layer.map(|id| format!("{id}")),
                render_material: uuids.render_material.map(|id| format!("{id}")),
                line_pattern: uuids.line_pattern.map(|id| format!("{id}")),
                text_style: uuids.text_style.map(|id| format!("{id}")),
                dimension_style: uuids.dimension_style.map(|id| format!("{id}")),
                hatch_pattern: uuids.hatch_pattern.map(|id| format!("{id}")),
            }),
        })
        .collect();
    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, "revisions", &revisions)?;
    namespace.set_arena(ctx, "document_notes", &notes)?;
    namespace.set_arena(ctx, "applications", &applications)?;
    namespace.set_arena(ctx, "document_settings", &document_settings)?;
    namespace.set_arena(ctx, "previews", &previews)?;
    namespace.set_arena(ctx, "setting_records", &setting_records)?;
    namespace.set_arena(ctx, "annotation_settings", &annotations)?;
    namespace.set_arena(ctx, "grid_defaults", &grids)?;
    namespace.set_arena(ctx, "render_settings", &renders)?;
    if !render_mesh_settings.is_empty() {
        namespace.set_arena(ctx, "render_mesh_settings", &render_mesh_settings)?;
    }
    if !analysis_mesh_settings.is_empty() {
        namespace.set_arena(ctx, "analysis_mesh_settings", &analysis_mesh_settings)?;
    }
    if !plugin_references.is_empty() {
        namespace.set_arena(ctx, "plugin_references", &plugin_references)?;
    }
    if !settings_attributes.is_empty() {
        namespace.set_arena(ctx, "settings_attributes", &settings_attributes)?;
    }
    Ok(NativeInstall {
        losses,
        opaque_records,
        given_up: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
