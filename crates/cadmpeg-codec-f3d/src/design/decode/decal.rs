// SPDX-License-Identifier: Apache-2.0
//! Parse exact raster and face bindings owned by Design `Decal` scopes.

use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::lp_utf16_bounded;
use crate::bytes::{typed_local_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::container::ContainerScan;
use crate::design::decode::image::embedded_image_asset;
use crate::design::decode::meta::stream_types_by_class_tag;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::scopes::shared_frames::MARKED_REFERENCE_LEN;
use crate::metastream::next_indexed_record_offset;

use crate::ids;
use crate::layout::design_decal_image_asset_record as decal_asset;
use crate::layout::design_decal_image_name_prefix as decal_name;
use crate::layout::design_decal_placement_prefix as decal_placement;
use crate::layout::design_decal_placement_typed_prefix as decal_typed_placement;
use crate::layout::design_decal_scope_extended_prefix as decal_extended_scope;
use crate::loss::F3dLossCode;
use crate::records::{
    decal::{
        DesignDecalAsset, DesignDecalImage, DesignDecalPlacement, DesignDecalPrefix,
        DesignDecalScopeLayout, PLACEMENT_LAYOUTS,
    },
    entity_header::SegmentType,
    feature::scope::DesignParameterScope,
};
use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent};
use cadmpeg_ir::native::native_record_id;
use std::collections::HashMap;

/// The type of the Decal placement record.
const PLACEMENT_TYPE: &str = "9A9B75AF-D286-4548-9301-28910E24EA20";
const TYPED_TARGET_GROUP_REFERENCE_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const TYPED_ASSET_ENTITY_TYPE: &str = "878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C";
const TYPED_PLACEMENT_LEADING_TYPE: &str = "13412988-776E-4CBC-B8D9-C9F1A0061939";
const TYPED_PLACEMENT_SECOND_TYPE: &str = "77102857-FEA3-4B85-8608-3AEF9C8ABF37";
const TYPED_PLACEMENT_SCOPE_TYPE: &str = "1339A425-1AC9-4274-9311-7D61261B8B9E";
const TYPED_PLACEMENT_LAST_TYPE: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573";

/// Decode every structurally complete Decal image record.
pub(crate) fn decode_decal_images(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    types: &[SegmentType],
) -> Result<Vec<DesignDecalImage>, CodecError> {
    let mut class_types: HashMap<String, HashMap<u32, &SegmentType>> = HashMap::new();
    super::image::decode_scoped_images(
        scan,
        scopes,
        &crate::records::feature::scope::DesignFeatureKind::Decal,
        |bytes, stream, scope| {
            let class_types = class_types
                .entry(stream.to_owned())
                .or_insert_with(|| stream_types_by_class_tag(types, stream));
            parse_decal_image(bytes, stream, scope, class_types)
        },
        |image| image.id.as_str(),
    )
}

/// The raster assets of the Decal images of timeline scopes.
pub(crate) fn project_decal_images(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    scopes: &[&DesignParameterScope],
    images: &[DesignDecalImage],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<Asset>, CodecError> {
    let mut assets = Vec::new();
    let mut unresolved_images = 0usize;
    let mut unresolved_definitions = 0usize;
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind() == crate::records::feature::scope::DesignFeatureKind::Decal)
    {
        let image = images.iter().find(|image| {
            scope.record_index == image.scope_record_index()
                && ids::native_stream(&scope.id) == ids::native_stream(&image.id)
        });
        let asset = if let Some(image) = image {
            match embedded_image_asset(ctx, scan, image.asset.name())? {
                Some(asset) => asset,
                None => {
                    unresolved_images += 1;
                    unresolved_image_asset(Some(image.asset.name()), &image.id)?
                }
            }
        } else {
            unresolved_definitions += 1;
            unresolved_image_asset(None, &scope.id)?
        };
        assets.push(asset);
    }
    assets.sort_by(|a, b| a.id.cmp(&b.id));
    assets.dedup_by(|a, b| a.id == b.id);
    if unresolved_images != 0 {
        losses.push(F3dLossCode::DecalImageUnresolved.note(format!(
            "{unresolved_images} Decal feature(s) name an image basename with no unique readable archive entry; the decoder retains an external source identity for that image."
        )));
    }
    if unresolved_definitions != 0 {
        losses.push(F3dLossCode::DecalDefinitionUnresolved.note(format!(
            "{unresolved_definitions} Decal feature(s) have no decoded image definition; the decoder retains the scope identity as the external image source (DR-485)."
        )));
    }
    Ok(assets)
}

fn unresolved_image_asset(name: Option<&str>, native: &str) -> Result<Asset, CodecError> {
    Asset::try_new(
        ids::neutral_asset_id(native),
        name.map(str::to_owned),
        name.and_then(cadmpeg_ir::assets::image_media_type)
            .map(str::to_owned),
        AssetContent::External {
            uri: cadmpeg_core::text::NonBlankString::new(native).ok_or_else(|| {
                CodecError::Malformed("Decal source identity must be nonempty".into())
            })?,
        },
        native_record_id(native.to_owned()),
    )
    .map_err(CodecError::Malformed)
}

fn parse_decal_image(
    bytes: &[u8],
    stream: &str,
    scope: &DesignParameterScope,
    class_types: &HashMap<u32, &SegmentType>,
) -> Result<Option<DesignDecalImage>, CodecError> {
    let Ok(scope_at) = usize::try_from(scope.byte_offset()) else {
        return Ok(None);
    };
    let mut image = parse_decal_image_frame(bytes, stream, scope.record_index, scope_at)?;
    if let Some(placement) = image.as_mut().and_then(|image| image.placement.as_mut()) {
        placement.type_version = placement_type_version(&placement.class_tag, class_types);
    }
    Ok(image)
}

/// The version of the placement-record type that `class_tag` names.
fn placement_type_version(
    class_tag: &str,
    class_types: &HashMap<u32, &SegmentType>,
) -> Option<u32> {
    let row = class_types.get(&class_tag.parse().ok()?)?;
    row.type_guid
        .as_str()
        .eq_ignore_ascii_case(PLACEMENT_TYPE)
        .then_some(row.version)
}

fn decal_reference(bytes: &[u8], at: usize, typed: bool, type_guid: &str) -> Option<u32> {
    if typed {
        let (target, guid) = typed_local_reference(bytes, at)?;
        guid.eq_ignore_ascii_case(type_guid).then_some(target)
    } else {
        marked_record_reference(bytes, at)
    }
}

pub(crate) fn scope_prefix(
    scan: &ContainerScan,
    scope: &DesignParameterScope,
) -> Result<Option<DesignDecalPrefix>, CodecError> {
    let Some(entry) = scan.entries.iter().find(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
            && ids::native_stream(&scope.id) == Some(ids::native_scope(&entry.name).as_str())
    }) else {
        return Ok(None);
    };
    let bytes = scan.entry_bytes(&entry.name)?;
    let (Ok(start), Ok(end)) = (
        usize::try_from(scope.byte_offset()),
        usize::try_from(scope.reference_count_offset()),
    ) else {
        return Ok(None);
    };
    let Some(bytes) = bytes.get(..end) else {
        return Ok(None);
    };
    Ok(unique_scope_prefix(bytes, start))
}

fn unique_scope_prefix(bytes: &[u8], scope_at: usize) -> Option<DesignDecalPrefix> {
    let mut prefixes = DesignDecalScopeLayout::ALL
        .into_iter()
        .filter_map(|layout| parse_decal_scope_prefix(bytes, scope_at, layout));
    let prefix = prefixes.next()?;
    prefixes.next().is_none().then_some(prefix)
}

fn parse_decal_scope_prefix(
    bytes: &[u8],
    scope_at: usize,
    layout: DesignDecalScopeLayout,
) -> Option<DesignDecalPrefix> {
    let header = bytes.get(scope_at + 11..scope_at + layout.asset_reference())?;
    if layout.extended() {
        let code_at = decal_extended_scope::EXTRA_CODE - 11;
        if header.get(..code_at)?.iter().any(|byte| *byte != 0)
            || View::u32_le_at(header, code_at)? != decal_extended_scope::EXTRA_CODE_VALUE
            || *header.get(decal_extended_scope::ZERO - 11)? != 0
        {
            return None;
        }
    } else if header.iter().any(|byte| *byte != 0) {
        return None;
    }
    Some(DesignDecalPrefix {
        layout,
        asset_record_index: decal_reference(
            bytes,
            scope_at + layout.asset_reference(),
            layout.typed(),
            PLACEMENT_TYPE,
        )?,
        scope_code: *bytes.get(scope_at + layout.scope_code())?,
        target_group_record_index: decal_reference(
            bytes,
            scope_at + layout.target_group_reference(),
            layout.typed(),
            TYPED_TARGET_GROUP_REFERENCE_TYPE,
        )?,
    })
}

fn parse_decal_image_frame(
    bytes: &[u8],
    stream: &str,
    scope_record_index: u32,
    scope_at: usize,
) -> Result<Option<DesignDecalImage>, CodecError> {
    let parsed = (|| {
        let prefix = unique_scope_prefix(bytes, scope_at)?;

        let mut position = 0;
        let mut asset_record = None;
        let mut placements = Vec::new();
        while let Some(asset_at) = next_indexed_record_offset(bytes, position) {
            position = asset_at.checked_add(1)?;
            if View::u32_le_at(bytes, asset_at + 7) != Some(prefix.asset_record_index) {
                continue;
            }
            let typed = prefix.layout.typed();
            if decal_placement_prefix(bytes, asset_at, prefix.asset_record_index, typed).is_some() {
                placements.push(parse_decal_placement_record(
                    bytes,
                    asset_at,
                    prefix.asset_record_index,
                    typed,
                ));
            }
            let candidate = match parse_decal_asset_record(
                bytes,
                asset_at,
                prefix.asset_record_index,
                prefix.layout,
            ) {
                Ok(Some(candidate)) => candidate,
                Ok(None) => continue,
                Err(error) => return Some(Err(error)),
            };
            if asset_record.replace(candidate).is_some() {
                return None;
            }
        }
        let mut image = DesignDecalImage::new(
            ids::native_design_decal_image_id(stream, scope_at),
            crate::records::identity::Located {
                value: scope_record_index,
                offset: u64::try_from(scope_at).ok()?,
            },
            prefix.layout,
            prefix.scope_code,
            prefix.target_group_record_index,
            asset_record?,
        )
        .ok()?;
        let asset_at = image.asset.byte_offset();
        if let [Some((placement, end))] = placements.as_slice() {
            if u64::try_from(*end).ok() == Some(asset_at) && placement.admit(asset_at).is_ok() {
                image.placement = Some(placement.clone());
            }
        }
        Some(Ok(image))
    })();
    parsed.transpose()
}

/// The magnitude above which a stored `(u, v)` pair marks a display-mesh vertex
/// outside the decal.
const PLACEMENT_OUTSIDE_PAIR: f32 = 1.0e6;

/// The class tag of a record at `at` that carries the image-asset record index
/// and the fixed prefix of a Decal placement record.
fn decal_placement_prefix(
    bytes: &[u8],
    at: usize,
    asset_record_index: u32,
    typed: bool,
) -> Option<&str> {
    let (class_tag, after_tag) = lp_ascii_filtered_view(bytes, at, 0..=2000, u8::is_ascii_graphic)?;
    if after_tag.checked_add(4)? != at.checked_add(decal_placement::ZERO_RUN_10)?
        || View::u32_le_at(bytes, after_tag)? != asset_record_index
        || bytes.get(at + decal_placement::ZERO_RUN_10..at + decal_placement::LEADING_REFERENCE)?
            != [0; 10]
    {
        return None;
    }
    decal_reference(
        bytes,
        at + decal_placement::LEADING_REFERENCE,
        typed,
        TYPED_PLACEMENT_LEADING_TYPE,
    )?;
    Some(class_tag)
}

/// The `(u, v)` pairs of the vertices of each covered triangle. A triangle with
/// a vertex outside the decal, or outside the pairs, has none.
fn covered_triangles<'a>(
    pairs: &'a [u8],
    indices: &'a [u8],
) -> impl Iterator<Item = Option<[[f32; 2]; 3]>> + 'a {
    let corner = |index: usize| -> Option<[f32; 2]> {
        let at = usize::try_from(View::u32_le_at(indices, index.checked_mul(4)?)?)
            .ok()?
            .checked_mul(8)?;
        let pair = [
            View::f32_le_at(pairs, at)?,
            View::f32_le_at(pairs, at.checked_add(4)?)?,
        ];
        pair.iter()
            .all(|value| value.abs() <= PLACEMENT_OUTSIDE_PAIR)
            .then_some(pair)
    };
    (0..indices.len().div_ceil(12)).map(move |triangle| {
        let first = triangle * 3;
        Some([corner(first)?, corner(first + 1)?, corner(first + 2)?])
    })
}

/// The placement frame of the record at `at` and the offset of the record that follows it.
fn parse_decal_placement_record(
    bytes: &[u8],
    at: usize,
    asset_record_index: u32,
    typed: bool,
) -> Option<(DesignDecalPlacement, usize)> {
    let class_tag = decal_placement_prefix(bytes, at, asset_record_index, typed)?;
    let (vertex_count_at, prefix_len, reference_len) = if typed {
        (
            decal_typed_placement::VERTEX_COUNT,
            decal_typed_placement::LEN,
            TYPED_LOCAL_REFERENCE_LEN,
        )
    } else {
        (
            decal_placement::VERTEX_COUNT,
            decal_placement::LEN,
            MARKED_REFERENCE_LEN,
        )
    };
    let byte_offset = u64::try_from(at).ok()?;
    let vertex_count = View::u32_le_at(bytes, at + vertex_count_at)?;
    let pairs_at = at.checked_add(prefix_len)?;
    let pairs = bounded_len(
        u64::from(vertex_count),
        8,
        bytes.len().checked_sub(pairs_at)?,
    )?;
    let mut cursor = pairs_at.checked_add(pairs.checked_mul(8)?)?;
    let pairs = bytes.get(pairs_at..cursor)?;
    let ordinal = View::u32_le_at(bytes, cursor)?;
    cursor += 4;
    let axis = |at: usize| -> Option<[f64; 3]> {
        let mut axis = [0.0; 3];
        for (lane, value) in axis.iter_mut().enumerate() {
            let component = View::f32_le_at(bytes, at.checked_add(lane * 4)?)?;
            if !component.is_finite() {
                return None;
            }
            *value = f64::from(component);
        }
        Some(axis)
    };
    let u_axis = axis(cursor)?;
    let v_axis = axis(cursor + 12)?;
    cursor += 24;
    let flag_bytes: [u8; 3] = bytes.get(cursor..cursor + 3)?.try_into().ok()?;
    cursor += 3;
    decal_reference(bytes, cursor, typed, TYPED_PLACEMENT_SECOND_TYPE)?;
    cursor += reference_len;
    if !View::f64_le_at(bytes, cursor)?.is_finite()
        || !View::f64_le_at(bytes, cursor + 8)?.is_finite()
    {
        return None;
    }
    cursor += 16;
    let after_zeros = |at: usize, count: u8| {
        let end = at.checked_add(usize::from(count))?;
        bytes
            .get(at..end)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(end)
    };
    let vector = |at: usize| -> Option<[f64; 3]> {
        let mut vector = [0.0; 3];
        for (lane, value) in vector.iter_mut().enumerate() {
            *value = View::f64_le_at(bytes, at.checked_add(lane * 8)?)?;
            if !value.is_finite() {
                return None;
            }
        }
        Some(vector)
    };
    let mut frames = PLACEMENT_LAYOUTS.into_iter().filter_map(
        |[scalar_separator, reference_separator, normal_gap]| {
            let scalar_at = after_zeros(cursor, scalar_separator)?;
            if !View::f32_le_at(bytes, scalar_at)?.is_finite() {
                return None;
            }
            let scope_at = scalar_at.checked_add(4)?;
            decal_reference(bytes, scope_at, typed, TYPED_PLACEMENT_SCOPE_TYPE)?;
            let last_at = after_zeros(scope_at.checked_add(reference_len)?, reference_separator)?;
            decal_reference(bytes, last_at, typed, TYPED_PLACEMENT_LAST_TYPE)?;
            let normal_at = after_zeros(last_at.checked_add(reference_len)?, normal_gap)?;
            let normal = vector(normal_at)?;
            let origin = vector(normal_at + 24)?;
            let (image_name, after_name) = lp_utf16_bounded(bytes, normal_at + 48, 1..=1024)?;
            let triangle_index_count = View::u32_le_at(bytes, after_name)?;
            let indices_at = after_name.checked_add(4)?;
            let indices = bounded_len(
                u64::from(triangle_index_count),
                4,
                bytes.len().checked_sub(indices_at)?,
            )?;
            let end = indices_at.checked_add(indices.checked_mul(4)?)?;
            if next_indexed_record_offset(bytes, end) != Some(end)
                || View::u32_le_at(bytes, end + 7) != Some(asset_record_index)
            {
                return None;
            }
            let mut placement = DesignDecalPlacement {
                byte_offset,
                class_tag: class_tag.to_owned(),
                type_version: None,
                vertex_count,
                ordinal,
                u_axis,
                v_axis,
                flag_bytes: flag_bytes.into(),
                scalar_separator,
                reference_separator,
                normal_gap,
                normal,
                origin,
                image_name,
                triangle_index_count,
                outward_normal: false,
            };
            placement.admit(u64::MAX).ok()?;
            placement.outward_normal =
                placement.turns_about_normal(covered_triangles(pairs, bytes.get(indices_at..end)?));
            Some((placement, end))
        },
    );
    frames.next()
}

fn parse_decal_asset_record(
    bytes: &[u8],
    asset_at: usize,
    asset_record_index: u32,
    layout: DesignDecalScopeLayout,
) -> Result<Option<DesignDecalAsset>, CodecError> {
    let parsed = (|| {
        let (asset_class_tag, after_asset_tag) =
            lp_ascii_filtered_view(bytes, asset_at, 0..=2000, u8::is_ascii_graphic)?;
        if View::u32_le_at(bytes, after_asset_tag)? != asset_record_index
            || bytes.get(
                asset_at + decal_asset::ZERO_RUN_8
                    ..asset_at + decal_asset::DESIGN_ENTITY_SUFFIX_REFERENCE,
            )? != [0; 8]
        {
            return None;
        }
        let asset_entity_suffix = decal_reference(
            bytes,
            asset_at + decal_asset::DESIGN_ENTITY_SUFFIX_REFERENCE,
            layout.typed(),
            TYPED_ASSET_ENTITY_TYPE,
        )?;
        let name_at = next_indexed_record_offset(bytes, asset_at + decal_asset::ZERO_RUN_8)?;
        if name_at != asset_at + layout.asset_frame_length() {
            return None;
        }
        let (name_class_tag, after_name_tag) =
            lp_ascii_filtered_view(bytes, name_at, 0..=2000, u8::is_ascii_graphic)?;
        let name_record_index = View::u32_le_at(bytes, after_name_tag)?;
        if bytes.get(
            name_at + decal_name::ZERO_RUN_10..name_at + decal_name::ASSET_NAME_CODE_UNIT_COUNT,
        )? != [0; 10]
        {
            return None;
        }
        let (asset_name, after_asset_name) = lp_utf16_bounded(
            bytes,
            name_at + decal_name::ASSET_NAME_CODE_UNIT_COUNT,
            1..=1024,
        )?;
        let next_at = next_indexed_record_offset(bytes, name_at + decal_name::ZERO_RUN_10)?;
        if after_asset_name != next_at {
            return None;
        }
        let asset_class_tag = asset_class_tag.to_owned();
        let name_class_tag = name_class_tag.to_owned();

        DesignDecalAsset::new(
            layout,
            [asset_class_tag, name_class_tag],
            [asset_record_index, name_record_index],
            u64::try_from(asset_at).ok()?,
            asset_entity_suffix,
            asset_name,
        )
        .ok()
        .map(Ok)
    })();
    parsed.transpose()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::parse_decal_image_frame;
    use crate::records::decal::{DesignDecalImage, DesignDecalScopeLayout, PLACEMENT_LAYOUTS};
    use crate::records::entity_header::SegmentType;
    use crate::records::feature::scope::DesignParameterScope;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::assets::{Asset, AssetContent};
    use cadmpeg_ir::report::loss::LossNote;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    const STREAM: &str = "Design/BulkStream.dat";
    const ENTRY: &str = "FusionAssetName[Active]/Design1/Images.BlobParts/mark.png";

    fn header(bytes: &mut Vec<u8>, tag: [u8; 3], index: u32) {
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&tag);
        bytes.extend_from_slice(&index.to_le_bytes());
    }

    fn reference(bytes: &mut Vec<u8>, typed: bool, target: u32, type_guid: &str) {
        bytes.push(1);
        if typed {
            bytes.extend_from_slice(&u64::from(target).to_le_bytes());
            bytes.extend_from_slice(&36u32.to_le_bytes());
            bytes.extend_from_slice(type_guid.as_bytes());
            bytes.extend_from_slice(&[0; 2]);
        } else {
            bytes.extend_from_slice(&target.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
    }

    pub(crate) fn fixture(layout: DesignDecalScopeLayout, scope_code: u8) -> (Vec<u8>, usize) {
        let mut bytes = Vec::new();
        header(&mut bytes, *b"258", 17);
        bytes.extend_from_slice(&[0; 8]);
        reference(
            &mut bytes,
            layout.typed(),
            50,
            "878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C",
        );
        header(&mut bytes, *b"279", 18);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        for unit in "mark.png".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let scope_at = bytes.len();
        header(&mut bytes, *b"301", 23);
        bytes.extend_from_slice(&[0; 9]);
        if layout.extended() {
            bytes.extend_from_slice(&1u32.to_le_bytes());
        }
        bytes.push(0);
        reference(
            &mut bytes,
            layout.typed(),
            17,
            "9A9B75AF-D286-4548-9301-28910E24EA20",
        );
        bytes.push(scope_code);
        reference(
            &mut bytes,
            layout.typed(),
            24,
            "2CA5A1CD-C99B-4C9B-91AF-57989148E841",
        );
        bytes.extend_from_slice(&[0; 20]);
        header(&mut bytes, *b"440", 17);
        bytes.extend_from_slice(&[0; 20]);
        header(&mut bytes, *b"302", 23);
        bytes.extend_from_slice(&[0; 20]);
        (bytes, scope_at)
    }

    /// A placement record with record index 17 for a 200 by 100 pixel image
    /// centred at (1, 2, 0) with U = (0.5, 0, 0) and V = (0, -0.5, 0).
    fn placement_record(typed: bool, mirror: u8, layout: [u8; 3]) -> Vec<u8> {
        let [scalar, separator, gap] = layout.map(usize::from);
        let mut bytes = Vec::new();
        header(&mut bytes, *b"267", 17);
        bytes.extend_from_slice(&[0; 10]);
        reference(
            &mut bytes,
            typed,
            15,
            "13412988-776E-4CBC-B8D9-C9F1A0061939",
        );
        bytes.extend_from_slice(&3u32.to_le_bytes());
        for pair in [[0.25f32, 0.75], [3.0e7, -6.0e7], [0.5, 0.5]] {
            for value in pair {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&1u32.to_le_bytes());
        for value in [0.5f32, 0.0, 0.0, 0.0, -0.5, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, mirror, 0]);
        reference(
            &mut bytes,
            typed,
            19,
            "77102857-FEA3-4B85-8608-3AEF9C8ABF37",
        );
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0, scalar));
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        reference(
            &mut bytes,
            typed,
            21,
            "1339A425-1AC9-4274-9311-7D61261B8B9E",
        );
        bytes.extend(std::iter::repeat_n(0, separator));
        reference(
            &mut bytes,
            typed,
            18,
            "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573",
        );
        bytes.extend(std::iter::repeat_n(0, gap));
        for value in [0.0f64, 0.0, -1.0, 1.0, 2.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&4u32.to_le_bytes());
        for unit in "mark".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&3u32.to_le_bytes());
        for index in [0u32, 2, 1] {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        bytes
    }

    fn placed_image(scope_code: u8, placement: &[u8]) -> Option<DesignDecalImage> {
        placed_image_in(DesignDecalScopeLayout::Compact, scope_code, placement)
    }

    fn placed_image_in(
        layout: DesignDecalScopeLayout,
        scope_code: u8,
        placement: &[u8],
    ) -> Option<DesignDecalImage> {
        let (frame, scope_at) = fixture(layout, scope_code);
        let mut bytes = placement.to_vec();
        bytes.extend_from_slice(&frame);
        parse_decal_image_frame(&bytes, STREAM, 23, placement.len() + scope_at).unwrap()
    }

    #[test]
    fn the_type_table_gives_the_version_of_the_placement_record() {
        const PLACEMENT: &str = "9a9b75af-d286-4548-9301-28910e24ea20";
        const OTHER: &str = "13412988-776E-4CBC-B8D9-C9F1A0061939";
        for (guid, version, read) in [
            (PLACEMENT, 7, Some(7)),
            (PLACEMENT, 5, Some(5)),
            (OTHER, 7, None),
        ] {
            let row = SegmentType::try_new(
                "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
                crate::design::test_support::design_type(guid, None, version, "Fusion", vec![50]),
            )
            .unwrap();
            let types = std::collections::HashMap::from([(267, &row)]);
            assert_eq!(super::placement_type_version("267", &types), read);
            assert_eq!(super::placement_type_version("268", &types), None);
        }
    }

    #[test]
    fn a_decoded_decal_takes_the_type_version_of_its_placement_record() {
        const BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        const PLACEMENT: &str = "9A9B75AF-D286-4548-9301-28910E24EA20";
        const OTHER: &str = "13412988-776E-4CBC-B8D9-C9F1A0061939";
        let (mut bulk, scope_at) = fixture(DesignDecalScopeLayout::Compact, 0x01);
        bulk.rotate_left(scope_at);
        let placement_at = bulk.len() - scope_at;
        let mut placement = placement_record(false, 0, [1, 1, 4]);
        placement[4..7].copy_from_slice(b"256");
        bulk.splice(placement_at..placement_at, placement);
        header(&mut bulk, *b"303", 24);
        let mut scope = scope();
        scope.id = format!("{}:scope#23", crate::ids::native_scope(BULK));
        for (guid, version, read) in [
            (PLACEMENT, 7, Some(7)),
            (PLACEMENT, 5, Some(5)),
            (OTHER, 7, None),
        ] {
            let meta = crate::test_support::streams_fixture::design_metastream_with_records(
                &[(guid, "", version, "Fusion", &[17])],
                &[(17, u64::try_from(placement_at).unwrap())],
            );
            let archive = crate::test_support::zip_fixture::manifest_archive(&[
                ("FusionAssetName[Active]/Design1/MetaStream.dat", &meta),
                (BULK, &bulk),
            ]);
            let images = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let types = crate::design::decode::meta::decode_types(scan).unwrap();
                super::decode_decal_images(scan, std::slice::from_ref(&scope), &types).unwrap()
            });
            let [image] = images.as_slice() else {
                panic!("one Decal image")
            };
            assert_eq!(image.placement.as_ref().unwrap().type_version, read);
            assert_eq!(image.placement_layout_is_assumed(), read != Some(7));
        }
    }

    #[test]
    fn only_type_version_seven_states_the_placement_layout() {
        let record = placement_record(false, 0, [1, 1, 4]);
        let mut image = placed_image(0x01, &record).expect("Decal image");
        for version in [None, Some(5), Some(6), Some(7), Some(8)] {
            image.placement.as_mut().unwrap().type_version = version;
            assert_eq!(image.placement_layout_is_assumed(), version != Some(7));
        }
    }

    #[test]
    fn decal_placement_record_states_the_frame_for_every_scope_code() {
        for (scope_layout, layout) in DesignDecalScopeLayout::ALL
            .into_iter()
            .flat_map(|scope| PLACEMENT_LAYOUTS.map(|layout| (scope, layout)))
        {
            for mirror in [0, 1, 2] {
                for scope_code in [0x00, 0x01, 0x60, 0xE2] {
                    let mut image = placed_image_in(
                        scope_layout,
                        scope_code,
                        &placement_record(scope_layout.typed(), mirror, layout),
                    )
                    .expect("Decal image with a placement record");
                    assert_eq!(image.scope_code, scope_code);
                    image.placement.as_mut().unwrap().type_version = Some(7);
                    assert_eq!(
                        image.placement_layout_is_assumed(),
                        scope_layout.typed() || layout != [1, 1, 4],
                        "{scope_layout:?} {layout:?}"
                    );
                    let placement = image.placement.expect("placement frame");
                    assert_eq!(placement.byte_offset, 0);
                    assert_eq!(placement.class_tag, "267");
                    assert_eq!(placement.vertex_count, 3);
                    assert_eq!(placement.ordinal, 1);
                    assert_eq!(placement.u_axis, [0.5, 0.0, 0.0]);
                    assert_eq!(placement.v_axis, [0.0, -0.5, 0.0]);
                    assert_eq!(placement.flag_bytes, [1, mirror, 0]);
                    assert_eq!(
                        [
                            placement.scalar_separator,
                            placement.reference_separator,
                            placement.normal_gap
                        ],
                        layout
                    );
                    assert_eq!(placement.normal, [0.0, 0.0, -1.0]);
                    assert_eq!(placement.origin, [1.0, 2.0, 0.0]);
                    assert_eq!(placement.image_name, "mark");
                    assert_eq!(placement.triangle_index_count, 3);
                }
            }
        }
    }

    /// With the scope index 257, the bytes from the f32 value `1.0` also read as a
    /// zero byte, an f32 value that ends with the marker of the reference, and a
    /// reference to record 1.
    #[test]
    fn a_placement_record_that_two_layouts_close_keeps_its_one_frame() {
        let mut placement = placement_record(false, 0, [0, 1, 4]);
        let scope_at = 36 + 3 * 8 + 4 + 24 + 3 + 11 + 16 + 4;
        assert_eq!(placement[scope_at..scope_at + 5], [1, 21, 0, 0, 0]);
        placement[scope_at + 1..scope_at + 3].fill(1);
        let image = placed_image(0x01, &placement).expect("Decal image");
        assert!(image.placement_layout_is_assumed());
        let placement = image.placement.expect("placement frame");
        assert_eq!(
            [
                placement.scalar_separator,
                placement.reference_separator,
                placement.normal_gap
            ],
            [0, 1, 4]
        );
        assert_eq!(placement.origin, [1.0, 2.0, 0.0]);
    }

    #[test]
    fn typed_decal_placement_record_requires_its_reference_type_guids() {
        let base = placement_record(true, 0, [0, 0, 4]);
        for guid in [
            "13412988-776E-4CBC-B8D9-C9F1A0061939",
            "77102857-FEA3-4B85-8608-3AEF9C8ABF37",
            "1339A425-1AC9-4274-9311-7D61261B8B9E",
            "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573",
        ] {
            let at = base
                .windows(guid.len())
                .position(|window| window == guid.as_bytes())
                .expect(guid);
            let mut placement = base.clone();
            placement[at] = b'0';
            let image =
                placed_image_in(DesignDecalScopeLayout::TypedCompact, 0x01, &placement).unwrap();
            assert_eq!(image.placement, None, "{guid}");
        }
    }

    /// The first and the last vertex of the triangle are (0.25, 0.75) and
    /// (0.5, 0.5).
    #[test]
    fn the_turn_of_the_covered_triangles_proves_the_outward_normal() {
        let base = placement_record(false, 0, [1, 1, 4]);
        let second_pair = 36 + 8;
        let first_index = base.len() - 3 * 4;
        let outward = |pair: [f32; 2], index: u32| {
            let mut record = base.clone();
            for (at, value) in [second_pair, second_pair + 4].into_iter().zip(pair) {
                record[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            record[first_index..first_index + 4].copy_from_slice(&index.to_le_bytes());
            let image = placed_image(0x01, &record).unwrap();
            image.placement.expect("placement frame").outward_normal
        };
        assert!(outward([0.25, 0.25], 0));
        for (name, pair, index) in [
            ("clockwise triangle", [0.75, 0.75], 0),
            ("triangle without an area", [0.0, 1.0], 0),
            ("vertex outside the decal", [3.0e7, -6.0e7], 0),
            ("index past the vertices", [0.25, 0.25], 3),
        ] {
            assert!(!outward(pair, index), "{name}");
        }
    }

    #[test]
    fn decal_placement_record_refuses_deviations_and_keeps_the_image() {
        let base = placement_record(false, 0, [1, 1, 4]);
        let flags_at = 36 + 3 * 8 + 4 + 24;
        let normal_at = flags_at + 3 + 11 + 21 + 11 + 1 + 11 + 4;
        let mut cases = Vec::new();
        let mut gap = base.clone();
        gap[normal_at - 1] = 1;
        cases.push(("nonzero gap", gap));
        let mut normal = base.clone();
        normal[normal_at + 16..normal_at + 24].copy_from_slice(&(-2.0f64).to_le_bytes());
        cases.push(("normal of length 2", normal));
        let mut count = base.clone();
        count[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        cases.push(("vertex count past the stream", count));
        let mut indices = base.clone();
        indices.extend_from_slice(&[0; 4]);
        cases.push(("index run short of the image-asset record", indices));
        cases.push(("gap of three bytes", placement_record(false, 0, [1, 0, 3])));
        cases.push(("gap of six bytes", placement_record(false, 0, [1, 0, 6])));
        for separator in [0, 1] {
            cases.push((
                "gap of five bytes and no zero byte before the f32 value",
                placement_record(false, 0, [0, separator, 5]),
            ));
        }
        cases.push((
            "separator of two bytes",
            placement_record(false, 0, [1, 2, 4]),
        ));
        let mut twice = base.clone();
        twice.extend_from_slice(&base);
        cases.push(("two placement records", twice));
        let mut unreadable_second = base.clone();
        unreadable_second.extend_from_slice(&placement_record(false, 0, [1, 2, 4]));
        cases.push((
            "readable record before an unreadable one",
            unreadable_second,
        ));
        let mut separator = base.clone();
        separator[normal_at - 4 - 11 - 1] = 0x7F;
        cases.push(("nonzero separator", separator));
        let mut prefix_run = base.clone();
        prefix_run[15] = 1;
        cases.push(("nonzero byte in the ten-byte zero run", prefix_run));
        let mut marker = base.clone();
        marker[21] = 0;
        cases.push(("leading reference without its marker", marker));
        let mut u_axis = base.clone();
        u_axis[flags_at - 24..flags_at - 20].copy_from_slice(&f32::NAN.to_le_bytes());
        cases.push(("U component that is not a number", u_axis));
        let mut origin = base.clone();
        origin[normal_at + 24..normal_at + 32].copy_from_slice(&f64::INFINITY.to_le_bytes());
        cases.push(("infinite centre", origin));
        let mut scalar_flag = base.clone();
        scalar_flag[flags_at + 3 + 11 + 16] = 1;
        cases.push(("nonzero byte before the f32 value", scalar_flag));
        for (name, placement) in cases {
            let image = placed_image(0x01, &placement).expect(name);
            assert_eq!(image.placement, None, "{name}");
            assert_eq!(image.asset.name(), "mark.png", "{name}");
        }
    }

    #[test]
    fn decal_with_a_placement_record_keeps_its_asset_and_source_fields() {
        for scope_code in [0x01, 0x60] {
            let image = placed_image(scope_code, &placement_record(false, 0, [1, 1, 4])).unwrap();
            let (assets, losses) = project(&archive(true), &image);
            assert_eq!(assets.len(), 1);
            assert_eq!(assets[0].id, crate::ids::neutral_asset_id(ENTRY));
            assert_eq!(image.asset.record_index(), 17);
            assert_eq!(image.target_group_record_index, 24);
            assert!(losses.is_empty());
        }
    }

    #[test]
    fn decal_keeps_its_image_beside_a_placement_record_of_the_other_reference_form() {
        for (layout, placement) in [
            (
                DesignDecalScopeLayout::TypedCompact,
                placement_record(false, 0, [1, 1, 4]),
            ),
            (
                DesignDecalScopeLayout::Compact,
                placement_record(true, 0, [0, 0, 4]),
            ),
        ] {
            let image = placed_image_in(layout, 0x01, &placement).expect("Decal image");
            assert_eq!(image.placement, None, "{layout:?}");
        }
    }

    fn image(layout: DesignDecalScopeLayout, scope_code: u8) -> DesignDecalImage {
        let (bytes, scope_at) = fixture(layout, scope_code);
        parse_decal_image_frame(&bytes, STREAM, 23, scope_at)
            .unwrap()
            .expect("complete synthetic Decal frame")
    }

    pub(crate) fn scope() -> DesignParameterScope {
        DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#23",
            crate::records::feature::scope::DesignFeatureKind::Decal,
            23,
        )
    }

    fn archive(with_image: bool) -> Vec<u8> {
        let entries: &[(&str, &[u8])] = if with_image { &[(ENTRY, b"PNG")] } else { &[] };
        crate::test_support::zip_fixture::manifest_archive(entries)
    }

    fn project(archive: &[u8], image: &DesignDecalImage) -> (Vec<Asset>, Vec<LossNote>) {
        let scope = scope();
        let mut losses = Vec::new();
        let assets = crate::test_support::zip_fixture::with_scan(archive, |scan| {
            super::project_decal_images(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                &[&scope],
                std::slice::from_ref(image),
                &mut losses,
            )
            .unwrap()
        });
        (assets, losses)
    }

    #[test]
    fn decal_frame_decodes_image_scope_code_and_target() {
        let image = image(DesignDecalScopeLayout::Compact, 0x60);
        assert_eq!(image.asset.record_index(), 17);
        assert_eq!(image.asset.entity_suffix(), 50);
        assert_eq!(image.asset.name(), "mark.png");
        assert_eq!(image.scope_code, 0x60);
        assert_eq!(image.placement, None);
        assert_eq!(image.target_group_record_index, 24);
        assert_eq!(image.asset.primary_frame_length(), 30);
        assert_eq!(image.asset.name_frame_length(), 41);
    }

    #[test]
    fn decal_frame_decodes_every_prefix_layout() {
        for (layout, asset_frame_length, asset_reference, scope_code, target_reference) in [
            (DesignDecalScopeLayout::Compact, 30, 21, 32, 33),
            (DesignDecalScopeLayout::Extended, 30, 25, 36, 37),
            (DesignDecalScopeLayout::TypedCompact, 70, 21, 72, 73),
            (DesignDecalScopeLayout::TypedExtended, 70, 25, 76, 77),
        ] {
            let (bytes, scope_at) = fixture(layout, 0x01);
            let image = parse_decal_image_frame(&bytes, STREAM, 23, scope_at)
                .unwrap()
                .expect("complete synthetic Decal frame");
            assert_eq!(image.layout(), layout);
            assert_eq!(image.scope_code, 0x01);
            assert_eq!(image.asset.record_index(), 17);
            assert_eq!(image.asset.entity_suffix(), 50);
            assert_eq!(image.asset.name(), "mark.png");
            assert_eq!(image.target_group_record_index, 24);
            assert_eq!(image.asset.primary_frame_length(), asset_frame_length);
            let wire = json::to_value(&image).unwrap();
            let offset = |relative: usize| cadmpeg_core::json!(scope_at + relative);
            assert_eq!(wire["asset_reference_offset"], offset(asset_reference + 1));
            assert_eq!(wire["scope_code_offset"], offset(scope_code));
            assert_eq!(
                wire["target_group_reference_offset"],
                offset(target_reference + 1)
            );
            let decoded: DesignDecalImage = json::from_value(wire).unwrap();
            assert_eq!(decoded, image);
        }
    }

    #[test]
    fn decal_frame_rejects_an_unframed_name() {
        let (mut bytes, scope_at) = fixture(DesignDecalScopeLayout::Compact, 0x60);
        bytes[scope_at..scope_at + 4].fill(0);
        assert!(parse_decal_image_frame(&bytes, STREAM, 23, scope_at)
            .unwrap()
            .is_none());
    }

    #[test]
    fn typed_decal_frame_requires_its_reference_type_guids() {
        let layout = DesignDecalScopeLayout::TypedExtended;
        let (bytes, scope_at) = fixture(layout, 0x01);
        let type_guid_at = 13;
        for reference_at in [
            scope_at + 25 + type_guid_at,
            scope_at + 77 + type_guid_at,
            19 + type_guid_at,
        ] {
            let mut bytes = bytes.clone();
            bytes[reference_at] = b'0';
            assert!(parse_decal_image_frame(&bytes, STREAM, 23, scope_at)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn decal_projection_assumes_an_external_image_without_an_archive_entry() {
        let image = image(DesignDecalScopeLayout::Compact, 0x60);
        let (assets, losses) = project(&archive(false), &image);
        let [asset] = assets.as_slice() else {
            panic!("one external Decal image asset");
        };
        assert_eq!(
            asset
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("mark.png")
        );
        assert_eq!(
            asset
                .media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("image/png")
        );
        assert!(matches!(
            &asset.content,
            AssetContent::External { uri } if uri.as_str() == image.id
        ));
        assert!(losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::DecalImageUnresolved.kind()));
    }
    #[test]
    fn missing_image_definition_preserves_scope_bindings() {
        let entry = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut scope = scope();
        scope
            .try_edit(|draft| {
                draft.id = format!("f3d:{entry}:scope#23");
                draft.reference_count_offset = 64;
                draft.reference_members = crate::records::identity::ReferenceRun::located(vec![
                    crate::records::identity::Located {
                        value: 24,
                        offset: 69,
                    },
                ]);
                draft.kind_offset = 87;
                draft.feature_ordinal_offset = 103;
                draft.frame_length = 183;
                draft.paired_byte_offset = 183;
            })
            .unwrap();
        let (bytes, at) = fixture(DesignDecalScopeLayout::Compact, 0x60);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(entry, stored).unwrap();
        zip.write_all(&bytes[at..at + 44]).unwrap();
        zip.write_all(&[0; 139]).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let prefix = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            super::scope_prefix(scan, &scope)
                .unwrap()
                .expect("source prefix")
        });
        assert_eq!(prefix.asset_record_index, 17);
        assert_eq!(prefix.scope_code, 96);
        assert_eq!(prefix.target_group_record_index, 24);
        scope.decal_prefix = Some(prefix.clone());
        let stored = json::to_value(&scope).unwrap();
        let loaded: DesignParameterScope = json::from_value(stored).unwrap();
        assert_eq!(loaded.decal_prefix, Some(prefix));
    }

    #[test]
    fn decal_projection_retains_a_missing_definition_as_an_external_source() {
        let scope = scope();
        let mut losses = Vec::new();
        let assets = crate::test_support::zip_fixture::with_scan(&archive(false), |scan| {
            super::project_decal_images(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                &[&scope],
                &[],
                &mut losses,
            )
            .unwrap()
        });
        assert_eq!(assets.len(), 1);
        assert!(
            matches!(&assets[0].content, AssetContent::External { uri } if uri.as_str() == scope.id)
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::DecalDefinitionUnresolved.kind()));
    }
}
