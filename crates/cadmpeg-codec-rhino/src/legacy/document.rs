// SPDX-License-Identifier: Apache-2.0
//! The V1 records that state the document and its display: revision history,
//! notes, preview image, layers, views, construction planes, and spotlights.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{IdentityKey, LayerId};
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::scalar::FiniteReal;
use serde::Serialize;

use super::{malformed, v1_f64, v1_string, V1DirectPayload, V1DirectRecord, V1Plane, V1String};
use crate::chunks::{chunk_at, ArchiveVersion, BoundedReader, Chunk};
use crate::loss::RhinoLossCode;
use cadmpeg_ir::report::loss::LossNote;

const REVISION_HISTORY: u32 = 0x0200_0013;
const NOTES: u32 = 0x0200_000f;
const BITMAP_PREVIEW: u32 = 0x0200_0014;
const CURRENT_LAYER: u32 = 0x8040_0025;
pub(super) const LAYER: u32 = 0x0040_0010;
pub(super) const NAMED_CPLANE: u32 = 0x0200_0004;
pub(super) const NAMED_VIEW: u32 = 0x0200_0005;
pub(super) const VIEWPORT: u32 = 0x0200_0006;
const SPOTLIGHT: u32 = 0x0080_0001;

const ANNOTATION_SETTINGS: u32 = 0x0020_0001;
const RENDER_MESH_SETTINGS: u32 = 0x0040_0020;

const END_OF_TABLE: u32 = 0xffff_ffff;
const NAME: u32 = 0x0200_0001;
const VIEW: u32 = 0x0200_0002;
const CPLANE: u32 = 0x0200_0003;
const SHOW_GRID: u32 = 0x8200_0007;
const SHOW_GRID_AXES: u32 = 0x8200_0008;
const SHOW_WORLD_AXES: u32 = 0x8200_0009;
const VIEWPORT_POSITION: u32 = 0x0200_000a;
const TRACE_IMAGE: u32 = 0x0200_000b;
const SNAP_SIZE: u32 = 0x0200_000c;
const NEAR_CLIP_PLANE: u32 = 0x0200_000d;
const MAXIMIZED: u32 = 0x8200_0011;
const WALLPAPER: u32 = 0x0200_0012;
const DISPLAY_MODE: u32 = 0x8200_0015;
const LAYER_NAME: u32 = 0x0040_0011;
const LAYER_STATE: u32 = 0x8040_0033;
const RGB: u32 = 0x8040_0001;
const LAYER_REFERENCE: u32 = 0xa000_0001;

/// The coordinates of a point record, which its attribute children follow.
const POINT_BYTES: usize = 24;
/// The stored layer state of a hidden layer.
const HIDDEN: i64 = 1;

/// The subject of a document-settings record whose fields no source names.
pub(super) const fn untyped_settings(typecode: u32) -> Option<&'static str> {
    match typecode {
        ANNOTATION_SETTINGS => Some("annotation"),
        RENDER_MESH_SETTINGS => Some("render-mesh"),
        _ => None,
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "fields")]
pub(super) enum V1DocumentPayload {
    RevisionHistory(V1RevisionHistory),
    Notes(V1Notes),
    PreviewImage(V1PreviewImage),
    CurrentLayer(V1CurrentLayer),
    Layer(V1Layer),
    NamedConstructionPlane(V1NamedConstructionPlane),
    NamedView(V1View),
    Viewport(V1View),
    Spotlight(V1Spotlight),
}

#[derive(Debug, Serialize)]
pub(super) struct V1RevisionHistory {
    created_by: V1String,
    /// Second, minute, hour, day of the month, month from 0, year from 1900,
    /// day of the week, and day of the year.
    create_time: [i32; 8],
    last_edited_by: V1String,
    last_edit_time: [i32; 8],
    revision_count: i32,
}

#[derive(Debug, Serialize)]
pub(super) struct V1Notes {
    visible: i32,
    /// Left, top, right, and bottom.
    window: [i32; 4],
    text: V1String,
}

/// The bitmap header; the retained record keeps the palette and the image.
#[derive(Debug, Serialize)]
pub(super) struct V1PreviewImage {
    width: i32,
    height: i32,
    planes: u16,
    bits_per_pixel: u16,
    compression: i32,
    pixels_per_meter: [i32; 2],
    palette_colors: u64,
    image_bytes: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct V1CurrentLayer {
    layer_index: i64,
}

#[derive(Debug, Serialize)]
pub(super) struct V1Layer {
    /// The position of the record among the layer records.
    layer_index: i64,
    name: Option<V1String>,
    /// Red, green, and blue.
    color: Option<NativeBytes<[u8; 3]>>,
    state: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(super) struct V1ConstructionPlane {
    #[serde(flatten)]
    plane: V1Plane,
    grid_spacing: FiniteReal,
    grid_line_count: i32,
    grid_thick_frequency: i32,
}

#[derive(Debug, Serialize)]
pub(super) struct V1NamedConstructionPlane {
    name: Option<V1String>,
    construction_plane: Option<V1ConstructionPlane>,
}

#[derive(Debug, Serialize)]
struct V1Projection {
    projection: i32,
    valid: i32,
    target: [FiniteReal; 3],
    angles: [FiniteReal; 3],
    view_size: FiniteReal,
    camera_distance: FiniteReal,
}

#[derive(Debug, Serialize)]
struct V1TraceImage {
    #[serde(flatten)]
    plane: V1Plane,
    width: FiniteReal,
    height: FiniteReal,
    path: V1String,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct V1View {
    name: Option<V1String>,
    construction_plane: Option<V1ConstructionPlane>,
    view: Option<V1Projection>,
    show_grid: Option<i64>,
    show_grid_axes: Option<i64>,
    show_world_axes: Option<i64>,
    snap_size: Option<FiniteReal>,
    near_clip_distance: Option<FiniteReal>,
    /// Left, top, right, and bottom.
    position: Option<[FiniteReal; 4]>,
    trace_image: Option<V1TraceImage>,
    wallpaper: Option<V1String>,
    maximized: Option<i64>,
    display_mode: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(super) struct V1Spotlight {
    #[serde(flatten)]
    plane: V1Plane,
    radius: FiniteReal,
    height: FiniteReal,
    hotspot: FiniteReal,
    name: Option<V1String>,
    layer_index: Option<i64>,
    /// Red, green, and blue.
    color: Option<NativeBytes<[u8; 3]>>,
}

/// Whether `typecode` is a record of this module.
pub(super) fn is_document_record(typecode: u32) -> bool {
    matches!(
        typecode,
        REVISION_HISTORY
            | NOTES
            | BITMAP_PREVIEW
            | CURRENT_LAYER
            | LAYER
            | NAMED_CPLANE
            | NAMED_VIEW
            | VIEWPORT
            | SPOTLIGHT
    )
}

/// Decodes the document record `chunk`. `layer_index` is the index of the
/// record if it is a layer.
pub(super) fn decode(
    data: &[u8],
    chunk: &Chunk,
    layer_index: i64,
    losses: &mut Vec<LossNote>,
) -> Result<V1DocumentPayload, CodecError> {
    if chunk.typecode == CURRENT_LAYER {
        return Ok(V1DocumentPayload::CurrentLayer(V1CurrentLayer {
            layer_index: value(chunk)?,
        }));
    }
    let mut reader = body(data, chunk)?;
    let payload = match chunk.typecode {
        REVISION_HISTORY => V1DocumentPayload::RevisionHistory(revision_history(&mut reader)?),
        NOTES => V1DocumentPayload::Notes(V1Notes {
            visible: i32_field(&mut reader)?,
            window: i32_fields(&mut reader)?,
            text: v1_string(&mut reader, "notes")?,
        }),
        BITMAP_PREVIEW => V1DocumentPayload::PreviewImage(preview_image(&mut reader)?),
        LAYER => V1DocumentPayload::Layer(layer(data, &mut reader, layer_index, losses)?),
        NAMED_CPLANE => {
            let view = view(data, &mut reader, losses)?;
            V1DocumentPayload::NamedConstructionPlane(V1NamedConstructionPlane {
                name: view.name,
                construction_plane: view.construction_plane,
            })
        }
        NAMED_VIEW => V1DocumentPayload::NamedView(view(data, &mut reader, losses)?),
        VIEWPORT => V1DocumentPayload::Viewport(view(data, &mut reader, losses)?),
        SPOTLIGHT => V1DocumentPayload::Spotlight(spotlight(data, &mut reader, losses)?),
        typecode => {
            return Err(CodecError::malformed(format_args!(
                "typecode {typecode:#010x} is not a V1 document record"
            )));
        }
    };
    Ok(payload)
}

/// The index of the layer that the object record `chunk` names.
pub(super) fn layer_reference(
    data: &[u8],
    chunk: &Chunk,
    losses: &mut Vec<LossNote>,
) -> Result<Option<i64>, CodecError> {
    let range = chunk.body();
    let prefix = if chunk.typecode == super::TCODE_RH_POINT {
        POINT_BYTES
    } else {
        0
    };
    let start = range
        .start
        .checked_add(prefix)
        .ok_or_else(|| CodecError::malformed("V1 point attribute offset overflow"))?;
    if start > range.end {
        return Err(CodecError::malformed(
            "V1 point record is shorter than its coordinates",
        ));
    }
    let mut offset = start;
    let available = data
        .len()
        .checked_sub(range.end)
        .ok_or_else(|| CodecError::malformed("V1 layer-reference range out of bounds"))?;
    let end = if available >= super::SHARED_CRC16_LEN {
        range
            .end
            .checked_add(super::SHARED_CRC16_LEN)
            .ok_or_else(|| CodecError::malformed("V1 child chunk end offset overflow"))?
    } else {
        data.len()
    };
    let mut last = None;
    let mut count = 0_usize;
    while offset < range.end {
        let child = match crate::chunks::chunk_at(
            data,
            offset,
            end,
            crate::chunks::ArchiveVersion::V1,
            false,
        ) {
            Ok(child) => child,
            Err(error) if last.is_some() => {
                losses.push(RhinoLossCode::PresentationRecordDropped.note(format_args!(
                    "V1 child after layer reference at offset {offset} ignored: {error}"
                )));
                break;
            }
            Err(error) => return Err(super::malformed(&error)),
        };
        if child.typecode == LAYER_REFERENCE {
            last = Some(child.clone());
            count = count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("V1 child count overflow"))?;
        }
        offset = child.next_offset();
    }
    if count > 1 {
        losses.push(RhinoLossCode::DuplicateRecordResolved.note(format_args!(
            "V1 object at offset {} has {count} layer-reference children; last wins",
            chunk.header_start
        )));
    }
    last.map(|child| value(&child)).transpose()
}

/// One presentation layer for each layer of `records`, with the items that
/// `on_layer` holds under its index.
pub(super) fn presentation_layers(
    ctx: &DecodeContext<'_>,
    records: &[V1DirectRecord],
    mut on_layer: BTreeMap<i64, Vec<PresentationItem>>,
) -> Result<Vec<PresentationLayer>, CodecError> {
    let mut layers = Vec::new();
    for record in records {
        let V1DirectPayload::Document(payload) = &record.payload else {
            continue;
        };
        let V1DocumentPayload::Layer(layer) = &**payload else {
            continue;
        };
        ctx.charge_entities(1, "Rhino V1 layer")?;
        layers.push(PresentationLayer {
            visible: layer.state.map(|state| state != HIDDEN),
            items: on_layer
                .remove(&layer.layer_index)
                .unwrap_or_default()
                .into_iter()
                .map(Into::into)
                .collect(),
            native_ref: cadmpeg_ir::native::native_record_id(record.id.clone()),
            ..PresentationLayer::new(
                LayerId::from(cadmpeg_ir::ids::Identity::compose(
                    &cadmpeg_ir::identity_namespace!("rhino", "model", "layer"),
                    IdentityKey::encode_key_text(&format!("legacy-{:06}", layer.layer_index)),
                )),
                layer
                    .name
                    .as_ref()
                    .map_or_else(String::new, |name| name.text.clone()),
            )
        });
    }
    Ok(layers)
}

fn body<'a>(data: &'a [u8], chunk: &Chunk) -> Result<BoundedReader<'a>, CodecError> {
    let range = chunk.body();
    BoundedReader::new(data, range.start, range.end).map_err(|error| malformed(&error))
}

fn value(chunk: &Chunk) -> Result<i64, CodecError> {
    chunk.value().map_err(|error| malformed(&error))
}

fn i32_field(reader: &mut BoundedReader<'_>) -> Result<i32, CodecError> {
    reader.i32().map_err(|error| malformed(&error))
}

fn i32_fields<const N: usize>(reader: &mut BoundedReader<'_>) -> Result<[i32; N], CodecError> {
    let mut values = [0; N];
    for value in &mut values {
        *value = i32_field(reader)?;
    }
    Ok(values)
}

fn f64_fields<const N: usize>(
    reader: &mut BoundedReader<'_>,
    label: &str,
) -> Result<[FiniteReal; N], CodecError> {
    let mut values = [FiniteReal::ZERO; N];
    for value in &mut values {
        *value = v1_f64(reader, label)?;
    }
    Ok(values)
}

/// The low three bytes of a stored colour, red first.
fn color(chunk: &Chunk) -> Result<NativeBytes<[u8; 3]>, CodecError> {
    let [red, green, blue, ..] = value(chunk)?.to_le_bytes();
    Ok([red, green, blue].into())
}

/// Reads the child chunks up to the end marker, which must be present.
fn children<'a>(
    data: &'a [u8],
    reader: &mut BoundedReader<'_>,
    mut read: impl FnMut(&Chunk, &mut BoundedReader<'a>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    loop {
        let child = chunk_at(
            data,
            reader.position(),
            reader.end(),
            ArchiveVersion::V1,
            false,
        )
        .map_err(|error| malformed(&error))?;
        reader
            .advance_past(&child)
            .map_err(|error| malformed(&error))?;
        if child.typecode == END_OF_TABLE {
            return Ok(());
        }
        read(&child, &mut body(data, &child)?)?;
    }
}

fn revision_history(reader: &mut BoundedReader<'_>) -> Result<V1RevisionHistory, CodecError> {
    let created_by = v1_string(reader, "creator name")?;
    let create_time = i32_fields(reader)?;
    let _reserved = i32_field(reader)?;
    let last_edited_by = v1_string(reader, "editor name")?;
    let last_edit_time = i32_fields(reader)?;
    let _reserved = i32_field(reader)?;
    Ok(V1RevisionHistory {
        created_by,
        create_time,
        last_edited_by,
        last_edit_time,
        revision_count: i32_field(reader)?,
    })
}

fn preview_image(reader: &mut BoundedReader<'_>) -> Result<V1PreviewImage, CodecError> {
    let [_header_size, width, height] = i32_fields(reader)?;
    let planes = reader.u16().map_err(|error| malformed(&error))?;
    let bits_per_pixel = reader.u16().map_err(|error| malformed(&error))?;
    let [compression, image_bytes, x_density, y_density, colors_used, _important] =
        i32_fields(reader)?;
    let palette_colors = match (colors_used, bits_per_pixel) {
        (0, 1) => 2,
        (0, 4) => 16,
        (0, 8) => 256,
        (used, _) => used,
    };
    let count = |value: i32| {
        usize::try_from(value).map_err(|_| {
            CodecError::malformed(format_args!("invalid V1 preview image size {value}"))
        })
    };
    let [palette_colors, image_bytes] = [count(palette_colors)?, count(image_bytes)?];
    let palette_bytes = palette_colors
        .checked_mul(4)
        .ok_or_else(|| CodecError::malformed("V1 preview palette size overflows"))?;
    reader
        .skip(palette_bytes)
        .and_then(|()| reader.skip(image_bytes))
        .map_err(|error| malformed(&error))?;
    Ok(V1PreviewImage {
        width,
        height,
        planes,
        bits_per_pixel,
        compression,
        pixels_per_meter: [x_density, y_density],
        palette_colors: cadmpeg_core::decode::u64_from_index(palette_colors),
        image_bytes: cadmpeg_core::decode::u64_from_index(image_bytes),
    })
}

fn layer(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    layer_index: i64,
    losses: &mut Vec<LossNote>,
) -> Result<V1Layer, CodecError> {
    let mut layer = V1Layer {
        layer_index,
        name: None,
        color: None,
        state: None,
    };
    let mut seen = std::collections::HashSet::new();
    children(data, reader, |child, body| {
        let mut known = true;
        let parsed = (|| -> Result<(), CodecError> {
            match child.typecode {
                LAYER_NAME => layer.name = Some(v1_string(body, "layer name")?),
                RGB => layer.color = Some(color(child)?),
                LAYER_STATE => layer.state = Some(value(child)?),
                _ => known = false,
            }
            Ok(())
        })();
        handle_child(losses, "layer", child.typecode, known, &mut seen, parsed)
    })?;
    Ok(layer)
}

fn construction_plane(reader: &mut BoundedReader<'_>) -> Result<V1ConstructionPlane, CodecError> {
    Ok(V1ConstructionPlane {
        plane: super::v1_plane(reader)?,
        grid_spacing: v1_f64(reader, "grid spacing")?,
        grid_line_count: i32_field(reader)?,
        grid_thick_frequency: i32_field(reader)?,
    })
}

fn view(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<V1View, CodecError> {
    let mut view = V1View::default();
    let mut seen = std::collections::HashSet::new();
    children(data, reader, |child, body| {
        let mut known = true;
        let parsed = (|| -> Result<(), CodecError> {
            match child.typecode {
                NAME => view.name = Some(v1_string(body, "view name")?),
                CPLANE => view.construction_plane = Some(construction_plane(body)?),
                VIEW => {
                    view.view = Some(V1Projection {
                        projection: i32_field(body)?,
                        valid: i32_field(body)?,
                        target: f64_fields(body, "view target")?,
                        angles: f64_fields(body, "view angle")?,
                        view_size: v1_f64(body, "view size")?,
                        camera_distance: v1_f64(body, "camera distance")?,
                    });
                }
                SHOW_GRID => view.show_grid = Some(value(child)?),
                SHOW_GRID_AXES => view.show_grid_axes = Some(value(child)?),
                SHOW_WORLD_AXES => view.show_world_axes = Some(value(child)?),
                SNAP_SIZE => view.snap_size = Some(v1_f64(body, "snap size")?),
                NEAR_CLIP_PLANE => {
                    view.near_clip_distance = Some(v1_f64(body, "near clip distance")?);
                }
                VIEWPORT_POSITION => {
                    view.position = Some(f64_fields(body, "viewport position")?);
                }
                TRACE_IMAGE => {
                    view.trace_image = Some(V1TraceImage {
                        plane: super::v1_plane(body)?,
                        width: v1_f64(body, "trace image width")?,
                        height: v1_f64(body, "trace image height")?,
                        path: v1_string(body, "trace image path")?,
                    });
                }
                WALLPAPER => view.wallpaper = Some(v1_string(body, "wallpaper path")?),
                MAXIMIZED => view.maximized = Some(value(child)?),
                DISPLAY_MODE => view.display_mode = Some(value(child)?),
                _ => known = false,
            }
            Ok(())
        })();
        handle_child(losses, "view", child.typecode, known, &mut seen, parsed)
    })?;
    Ok(view)
}

fn handle_child(
    losses: &mut Vec<LossNote>,
    kind: &str,
    typecode: u32,
    known: bool,
    seen: &mut std::collections::HashSet<u32>,
    parsed: Result<(), CodecError>,
) -> Result<(), CodecError> {
    match crate::loss::admit_non_resource(parsed)? {
        Ok(()) => {
            if known && !seen.insert(typecode) {
                losses.push(RhinoLossCode::DuplicateRecordResolved.note(format_args!(
                    "duplicate V1 {kind} child {typecode:#010x}; later record wins",
                )));
            }
        }
        Err(error) => {
            losses.push(RhinoLossCode::PresentationRecordDropped.note(format_args!(
                "V1 {kind} child {typecode:#010x} dropped: {error}",
            )));
        }
    }
    Ok(())
}

fn spotlight(
    data: &[u8],
    reader: &mut BoundedReader<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<V1Spotlight, CodecError> {
    let mut light = V1Spotlight {
        plane: super::v1_plane(reader)?,
        radius: v1_f64(reader, "spotlight radius")?,
        height: v1_f64(reader, "spotlight height")?,
        hotspot: v1_f64(reader, "spotlight hotspot")?,
        name: None,
        layer_index: None,
        color: None,
    };
    if reader.remaining() == 0 {
        return Ok(light);
    }
    let mut seen = std::collections::HashSet::new();
    children(data, reader, |child, body| {
        let mut known = true;
        let parsed = (|| -> Result<(), CodecError> {
            match child.typecode {
                NAME => light.name = Some(v1_string(body, "spotlight name")?),
                LAYER_REFERENCE => light.layer_index = Some(value(child)?),
                RGB => light.color = Some(color(child)?),
                _ => known = false,
            }
            Ok(())
        })();
        handle_child(
            losses,
            "spotlight",
            child.typecode,
            known,
            &mut seen,
            parsed,
        )
    })?;
    Ok(light)
}

#[cfg(test)]
mod tests;
