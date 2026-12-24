// SPDX-License-Identifier: Apache-2.0
//! Canvases and decals in the v11 design layer (§6.4).

use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, TimelineMarker};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::dressup::{Decal, DecalPlacement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Fraction, Length, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::Exactness;

use super::body::{Source, MM_PER_CM};
use crate::design::features::{composed_name_loss, stored_name};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::canvas::DesignCanvasImage;
use crate::records::decal::{DesignDecalImage, DesignDecalPlacement};
use crate::records::feature::scope::DesignFeatureKind;

/// Give the canvases and decals of `features` the names that their image
/// records store, and charge each of them that keeps a composed name.
pub(super) fn names(
    features: &mut [crate::design::features::Feature<'_>],
    canvases: &[DesignCanvasImage],
    decals: &[DesignDecalImage],
    losses: &mut Vec<LossNote>,
) {
    let mut stored = HashMap::<(&str, u32), Option<&str>>::new();
    let mut state = |id, record: u32, name| {
        if let Some(stream) = native_stream(id) {
            stored
                .entry((stream, record))
                .and_modify(|known| *known = known.filter(|known| Some(*known) == name))
                .or_insert(name);
        }
    };
    for image in canvases {
        state(&image.id, image.scope_record_index, Some(image.label()));
    }
    for image in decals {
        state(
            &image.id,
            image.scope_record_index(),
            image
                .placement
                .as_ref()
                .map(|placement| placement.image_name.as_str()),
        );
    }
    for feature in features {
        let scope = feature.scope;
        if !matches!(
            scope.kind(),
            DesignFeatureKind::Canvas | DesignFeatureKind::Decal
        ) || stored_name(scope).is_some()
        {
            continue;
        }
        let name = native_stream(&scope.id)
            .and_then(|stream| *stored.get(&(stream, scope.record_index))?);
        match name {
            Some(name) => name.clone_into(&mut feature.name),
            None => losses.push(composed_name_loss(scope, &feature.name)),
        }
    }
}

/// A canvas states its image, its frame and its opacity as options.
pub(super) fn canvas(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let stored = source.read.canvas(source.scope)?;
    let image = source.read.image(&stored.id, stored.asset_name());
    if image.is_none() {
        source.unstated("the image");
    }
    let geometry = stored.geometry();
    let (opacity, plane) = geometry.payload.decoded();
    let (frame, bounds) = geometry.boundary.image_placement(plane).ok()?;
    let mut options = NativeOptions::new();
    let mut insert = |name, value| -> Option<()> {
        options.insert(CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?, value);
        Some(())
    };
    if let Some(image) = image {
        insert(
            "asset",
            NativeOption::Text(Dimension::Literal(NonBlankString::new(image.id.as_str())?)),
        )?;
    }
    let display_through = geometry
        .display_through()
        .map(|value| ("display_through", value));
    for (name, value) in [
        ("visible", geometry.prologue.visible()),
        ("mirror_u", false),
        ("mirror_v", false),
    ]
    .into_iter()
    .chain(display_through)
    {
        insert(name, NativeOption::Bool(Dimension::Literal(value)))?;
    }
    let origin = frame.origin().get();
    let u = *frame.u_axis().as_raw();
    let v = *frame.v_axis().as_raw();
    let [a, b] = bounds.corners().map(cadmpeg_ir::units::FinitePoint2::get);
    for (name, value) in [
        ("origin_x", origin.x),
        ("origin_y", origin.y),
        ("origin_z", origin.z),
        ("bound_0_u", a.u),
        ("bound_0_v", a.v),
        ("bound_1_u", b.u),
        ("bound_1_v", b.v),
    ] {
        insert(
            name,
            NativeOption::Length(Dimension::Literal(Length::new(value)?)),
        )?;
    }
    for (name, value) in [
        ("u_axis_x", u.x),
        ("u_axis_y", u.y),
        ("u_axis_z", u.z),
        ("v_axis_x", v.x),
        ("v_axis_y", v.y),
        ("v_axis_z", v.z),
    ] {
        insert(
            name,
            NativeOption::Real(Dimension::Literal(FiniteReal::new(value)?)),
        )?;
    }
    insert(
        "opacity",
        NativeOption::Real(Dimension::Literal(
            Fraction::new(f64::from(opacity))?.into(),
        )),
    )?;
    Some(FeatureOperation::Native {
        kind: cadmpeg_ir::codec_name!("f3d:Canvas"),
        marker: Some(TimelineMarker::ReferenceImage),
        native_options: options,
        source_settings: NativeOptions::new(),
    })
}

/// A decal states its image, the faces of its target group, and the placement
/// of its placement record.
pub(super) fn decal(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let stored = source.read.decal(source.scope)?;
    let image = source.read.image(&stored.id, stored.asset.name())?;
    let group = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .find(|group| group.record_index == stored.target_group_record_index);
    let mut native_options = NativeOptions::new();
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:decal_scope_code"),
        NativeOption::Integer(Dimension::Literal(i64::from(stored.scope_code))),
    );
    let placement = stored.placement.as_ref().and_then(|placement| {
        let flag = placement.flag_bytes[0];
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:decal_flag"),
            NativeOption::Integer(Dimension::Literal(i64::from(flag))),
        );
        let pixels = match &image.content {
            AssetContent::Embedded { data } => pixel_size(data.as_bytes()),
            AssetContent::External { .. } => None,
        };
        place(
            placement,
            stored.placement_layout_is_assumed(),
            pixels,
            source,
        )
    });
    if placement.is_none() {
        source.unstated("the placement");
    } else if stored.placement_layout_is_assumed() {
        source.mark("value.placement", Exactness::Inferred);
    }
    Some(FeatureOperation::Decal(Box::new(Decal {
        image: image.id.clone(),
        faces: source.members(group, "the faces"),
        chain_faces: None,
        opacity: None,
        placement,
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

fn place(
    stored: &DesignDecalPlacement,
    layout_is_assumed: bool,
    pixels: Option<[u32; 2]>,
    source: &mut Source<'_>,
) -> Option<DecalPlacement> {
    let [u, v, normal] = [stored.u_axis, stored.v_axis, stored.normal].map(Vector3::from);
    if layout_is_assumed {
        source.assume(
            F3dLossCode::DecalPlacementLayoutAssumed,
            "the record does not state type version 7 with its stored layout, and the frame is read in the first known layout that closes the record (DR-484)",
        );
    }
    if !stored.normal_is_parallel_to_axes() {
        source.assume(
            F3dLossCode::DecalPlacementNormalAssumed,
            "the stored normal is not parallel to the product of the stored axes, and the axes are read as stored (DR-484)",
        );
    }
    if !stored.outward_normal {
        source.assume(
            F3dLossCode::DecalPlacementOrientationAssumed,
            "the stored normal is read as the outward face normal for the image frame (DR-484)",
        );
    }
    if stored.flag_bytes[1..].contains(&1) {
        source.assume(
            F3dLossCode::DecalPlacementOrientationAssumed,
            "the second and third bytes after the height vector are read as reversals of the width and the height (DR-484)",
        );
    }
    let product = u.cross(v);
    let against = product.dot(normal) < 0.0;
    let z = if against {
        product.scale(-1.0)
    } else {
        product
    };
    let reversed = |byte| match byte {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let turned = reversed(stored.flag_bytes[2]);
    let mirrored = match (reversed(stored.flag_bytes[1]), turned) {
        (Some(width), Some(height)) => Some(width ^ height ^ against),
        _ => {
            source.unstated("a reversed axis of the image");
            None
        }
    };
    let z_axis = UnitVector3::normalized(z)?;
    let x_axis = UnitVector3::normalized(if (turned == Some(true)) ^ against {
        u.scale(-1.0)
    } else {
        u
    })?;
    let origin = stored.origin.map(|value| value * MM_PER_CM);
    let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
    let [width, height] = match pixels {
        Some(pixels) => {
            let larger = f64::from(pixels[0].max(pixels[1]));
            let extent = |axis: Vector3, pixels: u32| {
                PositiveLength::new(
                    std::f64::consts::SQRT_2 * axis.norm() * MM_PER_CM * f64::from(pixels) / larger,
                )
                .map(Dimension::Literal)
            };
            [extent(u, pixels[0]), extent(v, pixels[1])]
        }
        None => [None, None],
    };
    if width.is_none() || height.is_none() {
        source.unstated("the size of the image");
    }
    Some(DecalPlacement {
        frame: Construction::new(
            Vec::new(),
            Some(FrameValue {
                origin: FinitePoint3::new(Point3::new(origin[0], origin[1], origin[2]))?,
                x_axis,
                y_axis,
                z_axis,
            }),
        ),
        width,
        height,
        mirrored,
    })
}

/// The width and the height of a PNG or JPEG image, in pixels.
fn pixel_size(image: &[u8]) -> Option<[u32; 2]> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPEG: [u8; 2] = [0xff, 0xd8];
    let size = match image.strip_prefix(PNG) {
        Some(header) => {
            let mut view = View::over_retained(header);
            [view.u32_be()?, view.u32_be()?]
        }
        None => jpeg_size(image.strip_prefix(&JPEG)?)?,
    };
    (size[0] != 0 && size[1] != 0).then_some(size)
}

/// The size that the frame header of a JPEG image states.
fn jpeg_size(segments: &[u8]) -> Option<[u32; 2]> {
    let mut view = View::over_retained(segments);
    loop {
        if view.u8()? != 0xff {
            return None;
        }
        let mut marker = view.u8()?;
        while marker == 0xff {
            marker = view.u8()?;
        }
        if matches!(marker, 0x01 | 0xd0..=0xd7) {
            continue;
        }
        let length = usize::from(view.u16_be()?);
        // 0xc4, 0xc8 and 0xcc are the tables between the frame headers.
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            view.skip(1)?;
            let height = view.u16_be()?;
            return Some([u32::from(view.u16_be()?), u32::from(height)]);
        }
        view.skip(length.checked_sub(2)?)?;
    }
}

#[cfg(test)]
mod tests;
