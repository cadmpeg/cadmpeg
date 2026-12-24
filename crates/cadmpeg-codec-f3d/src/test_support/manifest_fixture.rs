// SPDX-License-Identifier: Apache-2.0
//! Synthetic Fusion manifest ZIP entries.

use std::io::{Seek, Write};

pub(crate) fn write_synthetic_manifests<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    options: zip::write::SimpleFileOptions,
) {
    write_synthetic_manifests_with_version(
        zip,
        options,
        crate::manifest::TOP_LEVEL_MANIFEST_VERSION,
    );
}

/// The synthetic manifest pair, with the top-level manifest declaring
/// `version`. Every field after the version field is unchanged.
pub(super) fn write_synthetic_manifests_with_version<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    options: zip::write::SimpleFileOptions,
    version: &str,
) {
    zip.start_file("Manifest.dat", options).unwrap();
    zip.write_all(&crate::manifest::generated_top_level_with_version(version))
        .unwrap();
    zip.start_file(
        format!(
            "{}/Manifest.dat",
            crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
        ),
        options,
    )
    .unwrap();
    zip.write_all(&crate::manifest::generated_design_asset().unwrap())
        .unwrap();
}

/// The lineage and version URNs of the referenced document `key`.
fn reference_urns(key: &str) -> (String, String) {
    (
        format!("urn:adsk.wipprod:dm.lineage:{key}"),
        format!("urn:adsk.wipprod:fs.file:vf.{key}?version=7"),
    )
}

/// One reference of a run: its four names, its five prefix values, the last of
/// which counts the properties, and the properties.
fn push_reference(
    out: &mut Vec<u8>,
    role: &str,
    path: &str,
    prefix: [u32; 5],
    properties: &[(&str, &str)],
) {
    for text in [role, "root.f3d", path, &format!("cache/{path}")] {
        super::lp_utf16(out, text);
    }
    for value in prefix {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for (name, value) in properties {
        super::lp_utf16(out, name);
        super::lp_utf16(out, value);
    }
}

pub(crate) fn api_reference_extension(targets: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, u8::from(!targets.is_empty())];
    if targets.is_empty() {
        return out;
    }
    out.extend_from_slice(&u32::try_from(targets.len()).unwrap().to_le_bytes());
    for (role, key, path) in targets {
        let (lineage, version) = reference_urns(key);
        let pairs = [
            ("LineageId", lineage.as_str()),
            ("LineageUrn", lineage.as_str()),
            ("toDocDisplayName", *path),
            ("URL", version.as_str()),
            ("linkedAssetGUID", "11111111-2222-4333-8444-555555555555"),
            ("linkClassification", "OriginalDesign"),
        ];
        push_reference(&mut out, role, path, [2, 4, 1, 0, 6], &pairs);
    }
    out
}

/// A reference run of the source documents of derives, each with its role, URN
/// key, path and Design asset GUID: first prefix value `4`, and the five
/// properties of an unclassified direct reference.
pub(crate) fn api_derived_reference_extension(targets: &[(&str, &str, &str, &str)]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 1];
    out.extend_from_slice(&u32::try_from(targets.len()).unwrap().to_le_bytes());
    for (role, key, path, asset) in targets {
        let (lineage, version) = reference_urns(key);
        let pairs = [
            ("LineageId", lineage.as_str()),
            ("LineageUrn", lineage.as_str()),
            ("toDocDisplayName", *path),
            ("URL", version.as_str()),
            ("linkedAssetGUID", *asset),
        ];
        push_reference(&mut out, role, path, [4, 4, 1, 0, 5], &pairs);
    }
    out
}

/// A reference run whose references are indirect links: first prefix value
/// `1`, no `linkedAssetGUID`, and the two link flags. `classified` adds the
/// seventh property, `linkClassification`.
pub(crate) fn api_indirect_reference_extension(
    targets: &[(&str, &str, &str)],
    classified: bool,
) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 1];
    out.extend_from_slice(&u32::try_from(targets.len()).unwrap().to_le_bytes());
    for (role, key, path) in targets {
        let count = if classified { 7 } else { 6 };
        let (lineage, version) = reference_urns(key);
        let mut pairs = vec![
            ("URL", version.as_str()),
            ("LineageId", lineage.as_str()),
            ("LineageUrn", lineage.as_str()),
            ("toDocDisplayName", *path),
            ("Internal_IndirectLinkType", "true"),
            ("CreateCloudLink", "false"),
        ];
        if classified {
            pairs.push(("linkClassification", "OriginalDesign"));
        }
        push_reference(&mut out, role, path, [1, 4, 1, 0, count], &pairs);
    }
    out
}
