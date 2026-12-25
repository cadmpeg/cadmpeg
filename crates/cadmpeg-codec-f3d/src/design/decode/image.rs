// SPDX-License-Identifier: Apache-2.0
//! Transfer uniquely named Design image resources into neutral assets.

use cadmpeg_core::container::ContainerRole;

use crate::container::ContainerScan;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{image_media_type, Asset};

/// The one Design image entry with the base name `file_name` that holds bytes.
pub(super) fn image_entry<'s>(
    scan: &'s ContainerScan<'_>,
    file_name: &str,
) -> Result<Option<(&'s str, &'s [u8])>, CodecError> {
    let mut entries = scan.entries.iter().filter(|entry| {
        scan.is_design_asset_entry(entry, ContainerRole::Image)
            && entry.name.rsplit('/').next() == Some(file_name)
    });
    let (Some(entry), None) = (entries.next(), entries.next()) else {
        return Ok(None);
    };
    if entry.attributes.contains_key("payload_error") {
        return Ok(None);
    }
    let bytes = scan.entry_bytes(&entry.name)?;
    Ok((!bytes.is_empty()).then_some((entry.name.as_str(), bytes)))
}

/// The asset of the image entry with the base name `file_name`.
pub(crate) fn embedded_image_asset(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    file_name: &str,
) -> Result<Option<Asset>, CodecError> {
    let Some((entry, bytes)) = image_entry(scan, file_name)? else {
        return Ok(None);
    };
    Asset::embed(
        ctx,
        "retain F3D embedded image",
        crate::ids::neutral_asset_id(entry),
        Some(file_name),
        image_media_type(file_name),
        bytes,
    )
}

/// Decode image scopes in their owning streams, ordered by native identity.
pub(super) fn decode_scoped_images<T>(
    scan: &ContainerScan,
    scopes: &[crate::records::feature::scope::DesignParameterScope],
    kind: &crate::records::feature::scope::DesignFeatureKind,
    mut parse: impl FnMut(
        &[u8],
        &str,
        &crate::records::feature::scope::DesignParameterScope,
    ) -> Result<Option<T>, CodecError>,
    id: impl Fn(&T) -> &str,
) -> Result<Vec<T>, CodecError> {
    let mut images = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream = crate::ids::native_scope(&entry.name);
        for scope in scopes.iter().filter(|scope| {
            scope.kind().as_str() == kind.as_str()
                && crate::ids::native_stream(&scope.id) == Some(stream.as_str())
        }) {
            if let Some(image) = parse(bytes, &entry.name, scope)? {
                images.push(image);
            }
        }
    }
    images.sort_by(|a, b| id(a).cmp(id(b)));
    images.dedup_by(|a, b| id(a) == id(b));
    Ok(images)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use std::io::{Cursor, Write};

    use zip::CompressionMethod;

    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::zip_fixture::with_scan;

    #[test]
    fn embedded_image_asset_reads_unique_entry() {
        const ENTRY: &str = "FusionAssetName[Active]/Design1/Images.BlobParts/mark.png";
        const NAME: &str = "mark.png";
        const DATA: &[u8] = b"PNG";
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(DATA).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let asset = super::embedded_image_asset(&ctx, scan, NAME)
                .unwrap()
                .unwrap();
            assert_eq!(asset.native_ref, None);
            assert_eq!(
                asset.content,
                cadmpeg_ir::assets::AssetContent::Embedded {
                    data: cadmpeg_ir::assets::AssetData::new(DATA.to_vec()).unwrap(),
                }
            );

            let arena = cadmpeg_core::decode::DecodeArena::new();
            let mut policy = cadmpeg_core::decode::DecodePolicy::service();
            policy.limits.max_retained_bytes = u64::try_from(DATA.len()).unwrap() - 1;
            let (limited, _) =
                cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            assert!(matches!(
                super::embedded_image_asset(&limited, scan, NAME),
                Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                        && limit.operation == "retain F3D embedded image"
            ));
        });
    }

    #[test]
    fn empty_embedded_image_keeps_the_source_unresolved() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(
            "FusionAssetName[Active]/Design1/Images.BlobParts/mark.png",
            stored,
        )
        .unwrap();
        let archive = zip.finish().unwrap().into_inner();
        with_scan(&archive, |scan| {
            assert!(super::embedded_image_asset(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                "mark.png"
            )
            .unwrap()
            .is_none());
        });
    }

    #[test]
    fn scoped_images_collect_parsed_records() {
        const ENTRY: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file(ENTRY, stored).unwrap();
        zip.write_all(b"scope").unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let stream = crate::ids::native_scope(ENTRY);
        let scope: crate::records::feature::scope::DesignParameterScope =
            json::from_value(cadmpeg_core::json!({
                "id": format!("{stream}:scope#1"),
                "byte_offset": 0,
                "class_tag": "300",
                "record_index": 1,
                "frame_length": 200,
                "kind": "Fillet",
                "kind_offset": 32,
                "feature_ordinal": 1,
                "feature_ordinal_offset": 128,
                "history_state_id": 8,
                "history_state_id_offset": 24,
                "previous_history_state_id": 7,
                "previous_history_state_id_offset": 158,
                "reference_count_offset": 9,
                "reference_members": [2],
                "reference_member_offsets": [14],
                "fixed_fillet_parameters": {
                    "groups": [{
                        "tangency_weight": {"value": 1.0, "record_index": 4, "value_offset": 0},
                        "radii": [0.3],
                        "radius_record_indexes": [5],
                        "radius_offsets": [0],
                        "intermediate_parameters": [],
                        "intermediate_parameter_record_indexes": [],
                        "intermediate_parameter_offsets": []
                    }]
                },
                "paired_class_tag": "261",
                "paired_byte_offset": 200
            }))
            .unwrap();
        let kind = crate::records::feature::scope::DesignFeatureKind::Fillet;
        with_scan(&archive, |scan| {
            let images = super::decode_scoped_images(
                scan,
                std::slice::from_ref(&scope),
                &kind,
                |_, _, _| Ok(Some(17_u32)),
                |_| "image",
            )
            .unwrap();
            assert_eq!(images, [17]);
        });
    }
}
