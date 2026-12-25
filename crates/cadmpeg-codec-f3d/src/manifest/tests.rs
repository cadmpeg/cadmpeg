use std::collections::BTreeMap;

use super::{
    encode_asset_header, encode_design_asset, encode_design_asset_with_subtype, encode_top_level,
    parse_top_level, push_ascii, push_u32, push_utf16, resolve_design_folder, DesignAssetFolder,
    DESIGN_ASSET_TYPE, GENERATED_DOCUMENT_ASSET_GUID, GENERATED_DOCUMENT_GUID,
    TOP_LEVEL_MANIFEST_VERSION,
};
use cadmpeg_core::CodecError;

const DESIGN_GUID: &str = "10000000-0000-4000-8000-000000000001";
const OTHER_GUID: &str = "20000000-0000-4000-8000-000000000002";
const SECONDARY_GUID: &str = "30000000-0000-4000-8000-000000000003";

#[test]
fn current_top_level_manifest_round_trips() {
    let bytes = encode_top_level(DESIGN_GUID, &["Design Base", "Simulation"]).unwrap();
    let manifest = parse_top_level(&bytes).unwrap();
    assert_eq!(manifest.asset_folder_bases, ["Design Base", "Simulation"]);
    assert!(manifest.lineage_urn.is_none());
}

/// The words that open a top-level manifest, up to its first counted field.
fn top_level_head() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_ascii(&mut bytes, "3-2-0-0").unwrap();
    push_ascii(&mut bytes, "FusionDocType").unwrap();
    push_utf16(&mut bytes, ".f3d").unwrap();
    push_utf16(&mut bytes, "Fusion Document").unwrap();
    push_utf16(&mut bytes, "A Fusion Document").unwrap();
    push_utf16(&mut bytes, GENERATED_DOCUMENT_GUID).unwrap();
    push_utf16(&mut bytes, GENERATED_DOCUMENT_ASSET_GUID).unwrap();
    push_u32(&mut bytes, 0x0800_06e1);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes
}

#[test]
fn legacy_top_level_manifest_accepts_both_terminal_forms() {
    let mut bytes = top_level_head();
    push_u32(&mut bytes, 1);
    push_utf16(&mut bytes, OTHER_GUID).unwrap();
    push_utf16(&mut bytes, DESIGN_GUID).unwrap();
    push_u32(&mut bytes, 2);
    push_utf16(&mut bytes, "Simulation").unwrap();
    push_utf16(&mut bytes, "Design Base").unwrap();
    push_u32(&mut bytes, 0);

    let word_only = parse_top_level(&bytes).unwrap();
    assert_eq!(word_only.asset_folder_bases, ["Simulation", "Design Base"]);

    bytes.push(0);
    push_utf16(&mut bytes, "Legacy Document").unwrap();

    let manifest = parse_top_level(&bytes).unwrap();
    assert_eq!(manifest.asset_folder_bases, ["Simulation", "Design Base"]);

    push_utf16(&mut bytes, "urn:synthetic:lineage").unwrap();
    let with_lineage = parse_top_level(&bytes).unwrap();
    assert_eq!(
        with_lineage.asset_folder_bases,
        ["Simulation", "Design Base"]
    );
    assert_eq!(
        with_lineage.lineage_urn.as_deref(),
        Some("urn:synthetic:lineage")
    );
}

#[test]
fn top_level_manifest_reads_a_secondary_asset_folder_group() {
    fn manifest(secondary: &str) -> Vec<u8> {
        let mut bytes = top_level_head();
        push_utf16(&mut bytes, DESIGN_GUID).unwrap();
        push_u32(&mut bytes, 2);
        push_utf16(&mut bytes, "Design Base").unwrap();
        push_utf16(&mut bytes, "Toolpath").unwrap();
        push_u32(&mut bytes, 1);
        push_utf16(&mut bytes, secondary).unwrap();
        bytes.push(1);
        push_utf16(&mut bytes, "NA_EXPORT").unwrap();
        bytes
    }

    let parsed = parse_top_level(&manifest("Simulation Model")).unwrap();
    assert_eq!(
        parsed.asset_folder_bases,
        ["Design Base", "Toolpath", "Simulation Model"]
    );
    assert!(parse_top_level(&manifest("Toolpath")).is_err());
}

#[test]
fn design_folder_uses_root_fusion_asset_not_active_guid_or_run_order() {
    let manifest =
        parse_top_level(&encode_top_level(OTHER_GUID, &["Simulation", "Design Base"]).unwrap())
            .unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "Simulation/Manifest.dat".to_string(),
        encode_fusion_subtype_asset("Simulation", OTHER_GUID, "Simulation").unwrap(),
    );
    entries.insert("Simulation/Breps.BlobParts/decoy.smbh".to_string(), vec![0]);
    entries.insert(
        "Design Base[Active]/Manifest.dat".to_string(),
        encode_design_asset("Design Base", DESIGN_GUID).unwrap(),
    );
    entries.insert(
        "Design Base[Active]/Design1/BulkStream.dat".to_string(),
        vec![1],
    );

    let folder = resolve_design_folder(&manifest, entries.keys().map(String::as_str), |name| {
        entries.get(name).map(Vec::as_slice)
    })
    .unwrap();
    assert_eq!(folder.folder, "Design Base[Active]");
    assert_eq!(folder.asset_guid, DESIGN_GUID);
}

#[test]
fn two_folders_with_manifests_for_one_base_stay_ambiguous() {
    let mut entries = toolpath_and_design_entries();
    entries.insert(
        "FusionAssetName[Active]/Manifest.dat".to_string(),
        encode_design_asset("FusionAssetName", DESIGN_GUID).unwrap(),
    );
    match resolve_toolpath_entries(&entries) {
        Err(CodecError::Malformed(message)) => {
            assert!(message.contains("resolves to multiple archive folders"));
        }
        other => panic!("expected a malformed asset-folder run, found {other:?}"),
    }
}

/// Resolve the Design folder of a document whose listed bases are Fusion
/// assets with the given subtypes; an empty subtype is the plain Design asset.
/// A `PCBAssetSubType` asset carries the Design manifest tail after its subtype.
fn resolve_fusion_assets(assets: &[(&str, &str, &str)]) -> Result<DesignAssetFolder, CodecError> {
    let bases = assets.iter().map(|(base, _, _)| *base).collect::<Vec<_>>();
    let manifest = parse_top_level(&encode_top_level(OTHER_GUID, &bases).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for (base, guid, subtype) in assets {
        let bytes = if subtype.is_empty() || *subtype == "PCBAssetSubType" {
            encode_design_asset_with_subtype(base, guid, subtype).unwrap()
        } else {
            encode_fusion_subtype_asset(base, guid, subtype).unwrap()
        };
        entries.insert(format!("{base}/Manifest.dat"), bytes);
    }
    resolve_design_folder(&manifest, entries.keys().map(String::as_str), |name| {
        entries.get(name).map(Vec::as_slice)
    })
}

#[test]
fn a_board_subtype_asset_is_the_design_folder_when_no_asset_has_an_empty_subtype() {
    let folder = resolve_fusion_assets(&[
        ("Simulation", OTHER_GUID, "SimulationModelAssetSubtype"),
        ("Board", DESIGN_GUID, "PCBAssetSubType"),
    ])
    .unwrap();
    assert_eq!(folder.folder, "Board");
    assert_eq!(folder.asset_guid, DESIGN_GUID);

    // The empty-subtype asset stays the Design folder beside a board asset.
    let folder = resolve_fusion_assets(&[
        ("Board", OTHER_GUID, "PCBAssetSubType"),
        ("Design Base", DESIGN_GUID, ""),
    ])
    .unwrap();
    assert_eq!(folder.folder, "Design Base");
    assert_eq!(folder.asset_guid, DESIGN_GUID);

    let refusal = |assets: &[(&str, &str, &str)]| match resolve_fusion_assets(assets) {
        Err(CodecError::Malformed(message)) => message,
        other => panic!("expected a malformed asset-folder run, found {other:?}"),
    };
    assert!(refusal(&[
        ("Board", DESIGN_GUID, "PCBAssetSubType"),
        ("Second Board", OTHER_GUID, "PCBAssetSubType"),
    ])
    .contains("more than one listed folder declares the Design asset"));
    assert!(refusal(&[
        ("Simulation", OTHER_GUID, "SimulationModelAssetSubtype"),
        ("Flat", DESIGN_GUID, "FlatPatternAssetSubType"),
    ])
    .contains("no listed folder declares the Design asset"));
}

#[test]
fn a_broken_layout_is_malformed_for_every_declared_version() {
    let known = encode_top_level(DESIGN_GUID, &["Design Base"]).unwrap();
    let mut anchor = Vec::new();
    push_ascii(&mut anchor, "FusionDocType").unwrap();
    let at = known
        .windows(anchor.len())
        .position(|window| window == anchor)
        .expect("the kind anchor is present");
    let mut moved = Vec::new();
    push_ascii(&mut moved, "FusionDocTypX").unwrap();
    for version in [TOP_LEVEL_MANIFEST_VERSION, "3-3-0-0"] {
        let mut bytes = with_version(&known, version);
        bytes.splice(at..at + anchor.len(), moved.clone());
        let error = parse_top_level(&bytes).unwrap_err();
        assert!(
            matches!(&error, CodecError::Malformed(message)
                    if message.contains(version) && message.contains("grammar does not fit")),
            "expected a structural failure naming version {version}, found {error:?}"
        );
    }
}

fn encode_fusion_subtype_asset(
    base_name: &str,
    primary_guid: &str,
    subtype: &str,
) -> Result<Vec<u8>, CodecError> {
    let mut bytes =
        encode_asset_header(base_name, primary_guid, SECONDARY_GUID, DESIGN_ASSET_TYPE)?;
    push_u32(&mut bytes, 20);
    push_u32(&mut bytes, 0);
    push_ascii(&mut bytes, "Neutron3DAssetType")?;
    bytes.push(0);
    push_ascii(&mut bytes, subtype)?;
    Ok(bytes)
}

fn terminal_manifest(flag: u8, display_name: Option<&str>, lineage: &str) -> Vec<u8> {
    let mut bytes = encode_top_level(DESIGN_GUID, &["Design Base"]).unwrap();
    let mut export = vec![1];
    push_utf16(&mut export, "NA_EXPORT").unwrap();
    assert!(bytes.ends_with(&export));
    bytes.truncate(bytes.len() - export.len());
    bytes.push(flag);
    if let Some(name) = display_name {
        push_utf16(&mut bytes, name).unwrap();
    }
    push_utf16(&mut bytes, lineage).unwrap();
    bytes
}

#[test]
fn top_level_manifest_lineage_suffix_requires_exact_bytes_and_eof() {
    let original = terminal_manifest(0, Some("Assembly"), "urn:synthetic:lineage");
    let suffix = [72, 0, 65, 0, 65, 0, 72, 0, 65, 0];
    for len in 1..suffix.len() {
        let mut bytes = original.clone();
        bytes.extend_from_slice(&suffix[..len]);
        assert!(parse_top_level(&bytes).is_err(), "suffix length {len}");
    }
    for at in 0..suffix.len() {
        let mut changed = suffix;
        changed[at] ^= 1;
        let mut bytes = original.clone();
        bytes.extend_from_slice(&changed);
        assert!(parse_top_level(&bytes).is_err(), "suffix byte {at}");
    }
    let mut bytes = original;
    bytes.extend_from_slice(&suffix);
    bytes.push(0);
    assert!(parse_top_level(&bytes).is_err());
}

fn toolpath_and_design_entries() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (
            "FusionAssetName/Manifest.dat".to_string(),
            encode_design_asset("FusionAssetName", DESIGN_GUID).unwrap(),
        ),
        (
            "FusionAssetName/Design1/BulkStream.dat".to_string(),
            vec![1],
        ),
        (
            "FusionAssetName[Active]/Previews/small.png".to_string(),
            vec![2],
        ),
        (
            "Toolpath[Active]/Manifest.dat".to_string(),
            encode_asset_header("Toolpath", OTHER_GUID, SECONDARY_GUID, "ToolpathAssetType")
                .unwrap(),
        ),
    ])
}

fn resolve_toolpath_entries(
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<DesignAssetFolder, CodecError> {
    let manifest =
        parse_top_level(&encode_top_level(OTHER_GUID, &["FusionAssetName", "Toolpath"]).unwrap())
            .unwrap();
    resolve_design_folder(&manifest, entries.keys().map(String::as_str), |name| {
        entries.get(name).map(Vec::as_slice)
    })
}

/// Replace the leading version field, keeping every later byte.
fn with_version(bytes: &[u8], version: &str) -> Vec<u8> {
    let mut supported = Vec::new();
    push_ascii(&mut supported, TOP_LEVEL_MANIFEST_VERSION).unwrap();
    assert!(bytes.starts_with(&supported));
    let mut replacement = Vec::new();
    push_ascii(&mut replacement, version).unwrap();
    [replacement.as_slice(), &bytes[supported.len()..]].concat()
}
