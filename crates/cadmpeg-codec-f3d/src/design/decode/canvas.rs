// SPDX-License-Identifier: Apache-2.0
//! Parse exact image-plane bindings owned by Design `Canvas` scopes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::ContainerScan;
use crate::design::decode::image::embedded_image_asset;
use crate::design::decode::scopes::shared_frames::marked_reference;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::zeros_in;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids;
use cadmpeg_f3d_native::records::{
    canvas::{
        geometry_layout::DesignCanvasGeometryLayout, DesignCanvasAsset, DesignCanvasBounds,
        DesignCanvasGeometry, DesignCanvasGeometryPayload, DesignCanvasImage, DesignCanvasPrologue,
    },
    feature::scope::DesignParameterScope,
};
use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::math::Point2;

pub(crate) fn decode_canvas_images(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
) -> Result<Vec<DesignCanvasImage>, CodecError> {
    super::image::decode_scoped_images(
        scan,
        scopes,
        &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Canvas,
        |bytes, stream, scope| {
            let offsets = scan.design_record_offsets(stream)?;
            Ok(parse_canvas_image(bytes, &offsets, stream, scope))
        },
        |image| image.id.as_str(),
    )
}

pub(crate) fn project_canvas_images(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[&DesignParameterScope],
    images: &[DesignCanvasImage],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<Asset>, CodecError> {
    let mut assets = Vec::new();
    let mut unresolved = crate::loss::named_records::NamedRecords::default();
    for image in images {
        let Some(_) = scopes.iter().find(|scope| {
            scope.record_index == image.scope_record_index
                && cadmpeg_f3d_native::ids::native_stream(&scope.id)
                    == cadmpeg_f3d_native::ids::native_stream(&image.id)
        }) else {
            continue;
        };
        let asset = match embedded_image_asset(ctx, scan, image.asset_name())? {
            Some(asset) => asset,
            None => {
                unresolved.push(&image.id);
                super::decal::unresolved_image_asset(Some(image.asset_name()), &image.id)?
            }
        };
        let asset_id = asset.id.clone();
        if !assets
            .iter()
            .any(|candidate: &Asset| candidate.id == asset_id)
        {
            assets.push(asset);
        }
    }
    if !unresolved.is_empty() {
        losses.push(crate::loss::F3dLossCode::CanvasImageUnresolved.note_records(
            &unresolved,
            "Canvas feature(s) name an image basename with no unique readable archive entry; the decoder retains an external source identity for that image.",
        ));
    }
    assets.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(assets)
}

fn parse_canvas_image(
    bytes: &[u8],
    offsets: &IndexedRecordOffsets,
    stream: &str,
    scope: &DesignParameterScope,
) -> Option<DesignCanvasImage> {
    DesignCanvasGeometryLayout::ALL
        .into_iter()
        .find_map(|layout| parse_canvas_layout(bytes, offsets, stream, scope, layout))
}

pub(in crate::design::decode) fn typed_canvas_reference(
    bytes: &[u8],
    at: usize,
    type_guid: &str,
) -> Option<u32> {
    canvas_reference(
        bytes,
        at,
        DesignCanvasGeometryLayout::TypedLegacy,
        type_guid,
    )
}

fn canvas_reference(
    bytes: &[u8],
    at: usize,
    layout: DesignCanvasGeometryLayout,
    type_guid: &str,
) -> Option<u32> {
    let target = marked_reference(bytes, at)?;
    let width = layout.reference_len();
    let end = at.checked_add(width)?;
    if bytes.get(at.checked_add(5)?..at.checked_add(9)?)? != [0; 4]
        || bytes.get(end.checked_sub(2)?..end)? != [0; 2]
    {
        return None;
    }
    if layout.typed() {
        let (guid, end) =
            lp_ascii_filtered_view(bytes, at.checked_add(9)?, 36..=36, u8::is_ascii_graphic)?;
        if !guid.eq_ignore_ascii_case(type_guid) || end != at.checked_add(49)? {
            return None;
        }
    }
    Some(target)
}

fn parse_canvas_layout(
    bytes: &[u8],
    record_offsets: &IndexedRecordOffsets,
    stream: &str,
    scope: &DesignParameterScope,
    layout: DesignCanvasGeometryLayout,
) -> Option<DesignCanvasImage> {
    let offsets = layout.offsets();
    let scope_at = usize::try_from(scope.byte_offset()).ok()?;
    let geometry_reference_at = empty_prologue_end(bytes, scope_at)?;
    let geometry_record_index = marked_reference(bytes, geometry_reference_at)?;
    let geometry_at = record_offsets.first_at_or_after(0, geometry_record_index)?;
    let (geometry_class_tag, after_geometry_tag) =
        lp_ascii_filtered_view(bytes, geometry_at, 0..=2000, u8::is_ascii_graphic)?;
    let geometry_prologue = DesignCanvasPrologue::from_layout(
        layout,
        bytes
            .get(geometry_at.checked_add(11)?..geometry_at.checked_add(offsets.first_boundary)?)?,
    )
    .ok()?;
    if View::u32_le_at(bytes, after_geometry_tag)? != geometry_record_index {
        return None;
    }

    let paired_at =
        record_offsets.first_at_or_after(geometry_at.checked_add(11)?, geometry_record_index)?;
    let (paired_geometry_class_tag, after_paired_tag) =
        lp_ascii_filtered_view(bytes, paired_at, 0..=2000, u8::is_ascii_graphic)?;
    let paired_component_at = paired_at.checked_add(19)?;
    if View::u32_le_at(bytes, after_paired_tag)? != geometry_record_index
        || paired_at <= geometry_at
        || bytes.get(paired_at.checked_add(11)?..paired_component_at)? != [0; 8]
    {
        return None;
    }

    let boundary_offsets = [
        offsets.first_boundary,
        offsets.first_boundary.checked_add(8)?,
        offsets.first_boundary.checked_add(16)?,
        offsets.first_boundary.checked_add(24)?,
        offsets.second_boundary,
        offsets.second_boundary.checked_add(8)?,
        offsets.second_boundary.checked_add(16)?,
        offsets.second_boundary.checked_add(24)?,
    ];
    let mut coordinates = [0.0; 8];
    for (coordinate, offset) in coordinates.iter_mut().zip(boundary_offsets) {
        *coordinate = View::f64_le_at(bytes, geometry_at.checked_add(offset)?)?;
    }
    let boundary_segments = [
        [
            Point2::new(coordinates[0], coordinates[1]),
            Point2::new(coordinates[2], coordinates[3]),
        ],
        [
            Point2::new(coordinates[4], coordinates[5]),
            Point2::new(coordinates[6], coordinates[7]),
        ],
    ];
    let boundary = DesignCanvasBounds::try_from(boundary_segments).ok()?;

    let plane_at = geometry_at.checked_add(offsets.plane)?;
    let scope_reference_at = geometry_at.checked_add(offsets.scope)?;
    let component_at = geometry_at.checked_add(offsets.component)?;
    let asset_at = geometry_at.checked_add(offsets.asset)?;
    let plane_entity_suffix = if layout == DesignCanvasGeometryLayout::ExpandedPlaneless {
        if *bytes.get(plane_at)? != 0 {
            return None;
        }
        None
    } else {
        Some(canvas_reference(
            bytes,
            plane_at,
            layout,
            "8D424E29-DE23-4B1F-A3AD-84C52A497D1A",
        )?)
    };
    let scope_record_index = canvas_reference(
        bytes,
        scope_reference_at,
        layout,
        "0EE4A83E-464B-4235-A62F-984F15834C27",
    )?;
    let component_entity_suffix = canvas_reference(
        bytes,
        component_at,
        layout,
        "8EF00D65-F18D-4179-A644-FE0CA39943D6",
    )?;
    let asset_record_index = canvas_reference(
        bytes,
        asset_at,
        layout,
        "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573",
    )?;
    let second_boundary_flag = match bytes.get(geometry_at.checked_add(offsets.state)?)? {
        0 => false,
        1 if layout != DesignCanvasGeometryLayout::Legacy => true,
        _ => return None,
    };
    if scope_record_index != scope.record_index
        || canvas_reference(
            bytes,
            paired_component_at,
            layout,
            "8EF00D65-F18D-4179-A644-FE0CA39943D6",
        )? != component_entity_suffix
        || !zeros_in(
            bytes,
            component_at.checked_add(layout.reference_len())?..asset_at,
        )
    {
        return None;
    }
    if layout == DesignCanvasGeometryLayout::Extra12 {
        let extension = plane_at.checked_add(layout.reference_len())?;
        if View::u32_le_at(bytes, extension)? != 0
            || View::u32_le_at(bytes, extension.checked_add(4)?)? != 1
            || View::u32_le_at(bytes, extension.checked_add(8)?)? != 0
        {
            return None;
        }
    }
    let geometry_payload =
        bytes.get(geometry_at.checked_add(offsets.payload)?..scope_reference_at)?;
    let geometry_payload = DesignCanvasGeometryPayload::try_from(geometry_payload).ok()?;

    let (label, after_label) =
        lp_utf16_bounded(bytes, geometry_at.checked_add(offsets.label)?, 1..=256)?;
    if after_label != paired_at {
        return None;
    }
    let asset_record_at = paired_at.checked_add(usize::try_from(layout.paired_len()).ok()?)?;
    let (asset_class_tag, after_asset_tag) =
        lp_ascii_filtered_view(bytes, asset_record_at, 0..=2000, u8::is_ascii_graphic)?;
    let asset_name_at = asset_record_at.checked_add(21)?;
    if View::u32_le_at(bytes, after_asset_tag)? != asset_record_index
        || bytes.get(asset_record_at.checked_add(11)?..asset_name_at)? != [0; 10]
    {
        return None;
    }
    let (asset_name, after_asset_name) = lp_utf16_bounded(bytes, asset_name_at, 1..=1024)?;
    if after_asset_name != scope_at {
        return None;
    }
    let geometry_class_tag = geometry_class_tag.to_owned();
    let paired_geometry_class_tag = paired_geometry_class_tag.to_owned();
    let asset_class_tag = asset_class_tag.to_owned();

    DesignCanvasImage::new(
        ids::native_design_canvas_image_id(stream, geometry_at),
        scope.record_index,
        u64::try_from(geometry_reference_at.checked_add(1)?).ok()?,
        DesignCanvasGeometry::new(
            [geometry_class_tag, paired_geometry_class_tag],
            geometry_record_index,
            u64::try_from(geometry_at).ok()?,
            label,
            geometry_prologue,
            boundary,
            geometry_payload,
        )
        .and_then(|geometry| geometry.with_second_boundary_flag(second_boundary_flag))
        .ok()?,
        DesignCanvasAsset::new(
            asset_class_tag.try_into().ok()?,
            asset_record_index,
            asset_name,
        )
        .ok()?,
        plane_entity_suffix,
        component_entity_suffix,
    )
    .ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::parse_canvas_image;
    use crate::metastream::IndexedRecordOffsets;
    use cadmpeg_core::serde_erase::json;
    fn header(bytes: &mut [u8], at: usize, tag: [u8; 3], index: u32) {
        bytes[at..at + 4].copy_from_slice(&3u32.to_le_bytes());
        bytes[at + 4..at + 7].copy_from_slice(&tag);
        bytes[at + 7..at + 11].copy_from_slice(&index.to_le_bytes());
    }
    fn reference(bytes: &mut [u8], at: usize, index: u32) {
        bytes[at] = 1;
        bytes[at + 1..at + 5].copy_from_slice(&index.to_le_bytes());
    }
    pub(crate) fn fixture() -> (
        Vec<u8>,
        cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    ) {
        let mut bytes = vec![0; 320];
        header(&mut bytes, 0, *b"300", 10);
        header(&mut bytes, 219, *b"301", 10);
        header(&mut bytes, 249, *b"302", 20);
        header(&mut bytes, 284, *b"303", 30);
        for (at, value) in [
            (26, 0.0f64),
            (34, 0.0),
            (42, 1.0),
            (50, 0.0),
            (181, 0.0),
            (189, 1.0),
            (197, 1.0),
            (205, 1.0),
            (98, 1.0),
            (130, 1.0),
        ] {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[69..73].copy_from_slice(&1.0f32.to_le_bytes());
        reference(&mut bytes, 58, 40);
        reference(&mut bytes, 146, 30);
        reference(&mut bytes, 157, 50);
        reference(&mut bytes, 169, 20);
        bytes[180] = 1;
        bytes[213..217].copy_from_slice(&1u32.to_le_bytes());
        bytes[217..219].copy_from_slice(&u16::from(b'L').to_le_bytes());
        reference(&mut bytes, 238, 50);
        bytes[270..274].copy_from_slice(&5u32.to_le_bytes());
        for (ordinal, unit) in "a.png".encode_utf16().enumerate() {
            let at = 274 + ordinal * 2;
            bytes[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        reference(&mut bytes, 305, 10);
        let scope =
            cadmpeg_f3d_native::native::parameter_scope_from_json_value(cadmpeg_core::json!({
                "id": "f3d:Design/BulkStream.dat:scope#30",
                "byte_offset": 284,
                "class_tag": "303",
                "record_index": 30,
                "frame_length": 216,
                "kind": "Canvas",
                "kind_offset": 316,
                "feature_ordinal": 1,
                "feature_ordinal_offset": 428,
                "history_state_id": 8,
                "history_state_id_offset": 308,
                "previous_history_state_id": 7,
                "previous_history_state_id_offset": 458,
                "reference_count_offset": 293,
                "reference_members": [10],
                "reference_member_offsets": [298],
                "paired_class_tag": "304",
                "paired_byte_offset": 500
            }))
            .unwrap();
        (bytes, scope)
    }
    #[test]
    fn canvas_layouts_preserve_geometry_and_reject_invalid_fields() {
        let (modern, scope) = fixture();
        for (
            visibility,
            first,
            plane,
            payload,
            scope_ref,
            component,
            asset_ref,
            state,
            second,
            label,
            width,
        ) in [
            (25, 26, 58, 69, 146, 157, 169, 180, 181, 213, 11),
            (23, 24, 56, 67, 144, 155, 166, 177, 178, 210, 11),
            (24, 25, 57, 68, 145, 156, 168, 179, 180, 212, 11),
            (25, 26, 58, 81, 158, 169, 181, 192, 193, 225, 11),
            (23, 24, 56, 107, 184, 235, 286, 337, 338, 370, 51),
            (24, 25, 57, 108, 185, 236, 288, 339, 340, 372, 51),
            (29, 30, 62, 73, 150, 161, 173, 184, 185, 217, 11),
            (29, 30, 62, 63, 140, 151, 163, 174, 175, 207, 11),
        ] {
            let planeless = payload == plane + 1;
            let paired = label + 6;
            let asset = paired + 19 + width;
            let scope_at = asset + 35;
            let mut bytes = vec![0; scope_at + 36];
            header(&mut bytes, 0, *b"300", 10);
            header(&mut bytes, paired, *b"301", 10);
            header(&mut bytes, asset, *b"302", 20);
            header(&mut bytes, scope_at, *b"303", 30);
            if visibility == 24 {
                bytes[21] = 1;
            }
            if visibility == 29 {
                bytes[20] = 1;
            }
            bytes[visibility] = 1;
            bytes[first..first + 32].copy_from_slice(&modern[26..58]);
            bytes[second..second + 32].copy_from_slice(&modern[181..213]);
            bytes[payload..payload + 77].copy_from_slice(&modern[69..146]);
            for (at, index, guid) in [
                (plane, 40, "8D424E29-DE23-4B1F-A3AD-84C52A497D1A"),
                (scope_ref, 30, "0EE4A83E-464B-4235-A62F-984F15834C27"),
                (component, 50, "8EF00D65-F18D-4179-A644-FE0CA39943D6"),
                (asset_ref, 20, "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573"),
                (paired + 19, 50, "8EF00D65-F18D-4179-A644-FE0CA39943D6"),
            ] {
                if planeless && at == plane {
                    continue;
                }
                reference(&mut bytes, at, index);
                if width == 51 {
                    bytes[at + 9..at + 13].copy_from_slice(&36u32.to_le_bytes());
                    bytes[at + 13..at + 49].copy_from_slice(guid.as_bytes());
                }
            }
            if payload == 81 {
                bytes[73..77].copy_from_slice(&1u32.to_le_bytes());
            }
            bytes[state] = u8::from(label != 210);
            bytes[label..label + 6].copy_from_slice(&modern[213..219]);
            bytes[asset + 21..scope_at].copy_from_slice(&modern[270..284]);
            reference(&mut bytes, scope_at + 21, 10);
            let mut scope_wire =
                cadmpeg_f3d_native::native::parameter_scope_to_json_value(&scope).unwrap();
            for (field, value) in scope_wire.as_object_mut().unwrap() {
                if field.ends_with("_offset") && value.is_u64() {
                    *value = cadmpeg_core::json!(
                        value.as_u64().unwrap() + u64::try_from(scope_at).unwrap() - 284
                    );
                } else if field == "reference_member_offsets" {
                    for offset in value.as_array_mut().unwrap() {
                        *offset = cadmpeg_core::json!(
                            offset.as_u64().unwrap() + u64::try_from(scope_at).unwrap() - 284
                        );
                    }
                }
            }
            let scope =
                cadmpeg_f3d_native::native::parameter_scope_from_json_value(scope_wire).unwrap();
            let image = parse_canvas_image(
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                "Design/BulkStream.dat",
                &scope,
            )
            .unwrap();
            assert_eq!(image.asset_name(), "a.png");
            assert!(image.geometry().prologue.visible());
            let wire = json::to_value(&image).unwrap();
            assert_eq!(wire["geometry_frame_length"], paired);
            assert_eq!(wire["asset_byte_offset"], asset);
            if planeless {
                assert_eq!(image.plane_entity_suffix, None);
                assert_eq!(wire["plane_reference_offset"], plane);
            } else {
                assert_eq!(image.plane_entity_suffix, Some(40));
                assert_eq!(wire["plane_reference_offset"], plane + 1);
            }
            assert!(!image.geometry().flag_assumed());
            let roundtrip: cadmpeg_f3d_native::records::canvas::DesignCanvasImage =
                json::from_value(wire.clone()).unwrap();
            assert_eq!(image, roundtrip);
            let mut inconsistent = wire;
            inconsistent["geometry_frame_length"] = cadmpeg_core::json!(paired + 1);
            assert!(
                json::from_value::<cadmpeg_f3d_native::records::canvas::DesignCanvasImage>(
                    inconsistent
                )
                .is_err()
            );
            let plane_mutation = if planeless { plane } else { plane + 5 };
            for offset in [
                visibility,
                state,
                paired + 20,
                scope_ref + 1,
                plane_mutation,
            ] {
                let mut invalid = bytes.clone();
                invalid[offset] = 2;
                assert!(
                    parse_canvas_image(
                        &invalid,
                        &IndexedRecordOffsets::build(&invalid),
                        "Design/BulkStream.dat",
                        &scope
                    )
                    .is_none(),
                    "label offset {label}, mutation {offset}"
                );
            }
            let mut toggled = bytes.clone();
            toggled[state] ^= 1;
            let toggled_image = parse_canvas_image(
                &toggled,
                &IndexedRecordOffsets::build(&toggled),
                "Design/BulkStream.dat",
                &scope,
            );
            if label == 210 {
                assert!(toggled_image.is_none());
            } else {
                let toggled_image = toggled_image.unwrap();
                assert_ne!(
                    toggled_image.geometry().flag_assumed(),
                    toggled_image.geometry().display_through() == Some(false)
                );
                assert_eq!(
                    json::to_value(&toggled_image).unwrap()["second_boundary_flag"],
                    false
                );
            }
            if width == 51 {
                let mut invalid = bytes.clone();
                invalid[plane + 13] = b'0';
                assert!(parse_canvas_image(
                    &invalid,
                    &IndexedRecordOffsets::build(&invalid),
                    "Design/BulkStream.dat",
                    &scope
                )
                .is_none());
            }
            if payload == 81 {
                bytes[73] = 2;
                assert!(parse_canvas_image(
                    &bytes,
                    &IndexedRecordOffsets::build(&bytes),
                    "Design/BulkStream.dat",
                    &scope
                )
                .is_none());
            }
        }
    }

    #[test]
    fn canvas_layouts_are_pairwise_disjoint() {
        use cadmpeg_f3d_native::records::canvas::geometry_layout::DesignCanvasGeometryLayout as L;
        // Every pair of the 8 layouts is separated by at least one fixed byte
        // or `after_label` parity:
        // - `expanded()` (`bytes[20]` = 1 vs 0) separates {Expanded, ExpandedPlaneless} from the other 6;
        //   within those two, `bytes[62]` is 1 (ref) vs 0 (planeless).
        // - `after_label = label + 4 + 2*len` parity separates {Modern, Extra12} (odd) from
        //   {Legacy, Transitional, TypedLegacy, TypedTransitional} (even).
        // - Within {Modern, Extra12}, `bytes[73]` is 0 (payload reserved) vs 1 (extension word).
        // - Within the 4 even layouts, `bytes[21]` is 0 (Legacy/TypedLegacy) vs 1 (Transitional/TypedTransitional).
        // - Within each typed/untyped pair, `plane+9..11` is `[0, 0]` (untyped) vs `[36, 0]` (typed).
        let discriminator = |layout: L| {
            let o = layout.offsets();
            let expanded = layout.expanded();
            let parity = o.label % 2;
            let first_flag = matches!(layout, L::Transitional | L::TypedTransitional);
            let typed = layout.typed();
            let extra12 = layout == L::Extra12;
            let planeless = layout == L::ExpandedPlaneless;
            (expanded, parity, first_flag, typed, extra12, planeless)
        };
        let mut seen = std::collections::HashSet::new();
        for layout in L::ALL {
            assert!(seen.insert(discriminator(layout)), "duplicate {layout:?}");
        }
        assert_eq!(seen.len(), 8);
    }

    #[test]
    fn missing_canvas_image_emits_loss_and_external_asset() {
        let (bytes, scope) = fixture();
        let image = parse_canvas_image(
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            "Design/BulkStream.dat",
            &scope,
        )
        .unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        let archive = zip.finish().unwrap().into_inner();
        let mut losses = Vec::new();
        let assets = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let policy = cadmpeg_core::decode::DecodePolicy::service();
            let (ctx, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&archive, &arena, &policy)
                    .unwrap();
            super::project_canvas_images(&ctx, scan, &[&scope], &[image], &mut losses).unwrap()
        });
        assert_eq!(assets.len(), 1);
        assert!(matches!(
            assets[0].content,
            cadmpeg_ir::assets::AssetContent::External { .. }
        ));
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&crate::loss::F3dLossCode::CanvasImageUnresolved.kind()]
        );
    }
}
