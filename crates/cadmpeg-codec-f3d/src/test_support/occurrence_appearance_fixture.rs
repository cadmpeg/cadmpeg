// SPDX-License-Identifier: Apache-2.0
//! Occurrence-appearance records, and a generated design that stores them.

use super::appearance_fixture::FaceEntry;
use super::body_map_fixture::f3d_with_breps_design_and_assets;
use super::component_design::{
    nested_local_component_design_with_body, BodyMapForm, ComponentBody, ExtraRecord,
};
use super::protein_fixture::{generated_colored_instance_properties, GENERATED_COLOR};
use super::smbh_geometry_fixture::synthetic_geometry_smbh;
use super::zip_fixture::protein_asset;
use super::{lp_utf16, push_reference_u64};
use cadmpeg_f3d_native::records::presentation::{
    APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID,
    BODY_SCENE_NODE_TYPE_VERSION, PHYSICAL_MATERIAL_LIBRARY_ID,
};

const TYPE_GUID: &str = "10506394-5BEB-4090-9B33-CF4AC5EBF26D";

#[derive(Clone, Copy)]
pub(crate) enum StoredPath {
    References,
    ReferencesAndNumbers,
    Numbers,
}

#[derive(Clone)]
pub(crate) struct Record {
    pub(crate) path: Vec<u64>,
    pub(crate) beside: Option<u64>,
    pub(crate) stored: StoredPath,
    pub(crate) visual: &'static str,
    pub(crate) library: &'static str,
    pub(crate) version: u32,
    pub(crate) component: u32,
}

impl Record {
    pub(crate) fn set(path: &[u64], visual: &'static str) -> Self {
        Self {
            path: path.to_vec(),
            beside: None,
            stored: StoredPath::References,
            visual,
            library: APPEARANCE_LIBRARY_ID,
            version: 2,
            component: 300,
        }
    }

    pub(crate) fn stored(self, stored: StoredPath) -> Self {
        Self { stored, ..self }
    }

    /// The record at the record index `entity` of a component design.
    pub(crate) fn at(&self, entity: u32) -> ExtraRecord {
        ExtraRecord {
            type_guid: TYPE_GUID,
            version: self.version,
            module: "Component",
            entity,
            payload: self.payload(),
        }
    }

    pub(crate) fn payload(&self) -> Vec<u8> {
        let mut out = vec![0; 8];
        out.push(1);
        let members = std::iter::once(u64::from(self.component))
            .chain(self.path.iter().rev().copied())
            .chain(self.beside)
            .collect::<Vec<_>>();
        let listed = u32::try_from(members.len()).expect("member count");
        let count = u32::try_from(self.path.len() + 1).expect("path length");
        out.extend_from_slice(&listed.to_le_bytes());
        for (position, member) in (0_u32..).zip(members) {
            push_reference_u64(&mut out, member);
            out.extend_from_slice(&position.to_le_bytes());
        }
        out.extend_from_slice(&[0; 2]);
        for component in [0.0_f32, 0.0, 0.0, 1.0] {
            out.extend_from_slice(&component.to_le_bytes());
        }
        push_reference_u64(&mut out, 990);
        out.push(0);
        lp_utf16(&mut out, self.visual);
        lp_utf16(&mut out, self.library);
        out.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut out, "Prism-093");
        out.extend_from_slice(&0.0_f32.to_le_bytes());
        out.extend_from_slice(&1.0_f32.to_le_bytes());
        let numbers = |out: &mut Vec<u8>, form: u8| {
            out.push(form);
            out.extend_from_slice(&(count - 1).to_le_bytes());
            for number in 1..count {
                out.extend_from_slice(&number.to_le_bytes());
            }
        };
        if matches!(self.stored, StoredPath::Numbers) {
            out.extend_from_slice(&0_u32.to_le_bytes());
            numbers(&mut out, 3);
        } else {
            out.extend_from_slice(&(count - 1).to_le_bytes());
            for occurrence in &self.path {
                push_reference_u64(&mut out, *occurrence);
            }
            if matches!(self.stored, StoredPath::ReferencesAndNumbers) {
                numbers(&mut out, 2);
            }
        }
        push_reference_u64(&mut out, 100);
        push_reference_u64(&mut out, 991);
        out
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BodyRecord {
    pub(crate) material: &'static str,
    pub(crate) visual: &'static str,
    pub(crate) library: &'static str,
    pub(crate) form: BodyRecordForm,
}

/// How a body-presentation record stores the appearance of its body.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyRecordForm {
    /// Strings that no field of the record ties to its body.
    Strings,
    /// The appearance entry that ends the record.
    Entry,
    /// The named-owner form with a colour, which states a material assignment.
    Named,
    /// As `Named`, with the preset that each generated asset has.
    NamedWithPreset,
}

/// The Body container that lists body `350`.
const CONTAINER: u64 = 501;
/// The scene node of body `350`.
const SCENE_NODE: u32 = 351;
/// The preset of each generated asset.
const GENERATED_PRESET: &str = "Prism-001";
const COLOR: [f32; 4] = [0.2, 0.4, 0.6, 1.0];

impl BodyRecordForm {
    fn is_named(self) -> bool {
        matches!(self, Self::Named | Self::NamedWithPreset)
    }
}

impl BodyRecord {
    /// The bytes after the indexed header of the record of body `350`.
    fn payload(self, faces: &[FaceEntry]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let colored_asset_manager = |bytes: &mut Vec<u8>| {
            for channel in COLOR {
                bytes.extend_from_slice(&channel.to_le_bytes());
            }
            push_reference_u64(bytes, 1);
        };
        if self.form.is_named() {
            bytes.extend_from_slice(&[0; 10]);
            lp_utf16(&mut bytes, "0_350");
            if !faces.is_empty() {
                let count = u32::try_from(faces.len()).expect("entry count");
                bytes.extend_from_slice(&count.to_le_bytes());
                bytes.extend(faces.iter().flat_map(FaceEntry::bytes));
            }
            colored_asset_manager(&mut bytes);
            lp_utf16(&mut bytes, "22222222-2222-3333-4444-555555555551");
        }
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, self.material);
        match self.form {
            BodyRecordForm::Strings => {}
            BodyRecordForm::Entry => {
                colored_asset_manager(&mut bytes);
                bytes.push(0);
            }
            BodyRecordForm::Named | BodyRecordForm::NamedWithPreset => {
                push_reference_u64(&mut bytes, CONTAINER);
                bytes.push(0);
                push_reference_u64(&mut bytes, u64::from(SCENE_NODE));
                lp_utf16(&mut bytes, "Plate");
                bytes.extend_from_slice(&1.0_f32.to_le_bytes());
                bytes.extend_from_slice(&[1, 1]);
            }
        }
        lp_utf16(&mut bytes, self.visual);
        lp_utf16(&mut bytes, self.library);
        if self.form == BodyRecordForm::NamedWithPreset {
            lp_utf16(&mut bytes, GENERATED_PRESET);
        }
        if self.form == BodyRecordForm::Entry {
            lp_utf16(&mut bytes, "");
            lp_utf16(&mut bytes, "Prism-256");
            bytes.extend_from_slice(&0.0_f32.to_le_bytes());
            bytes.extend_from_slice(&1.0_f32.to_le_bytes());
            bytes.extend_from_slice(&[0; 5]);
            push_reference_u64(&mut bytes, CONTAINER);
        }
        bytes
    }

    /// The version of the record type.
    fn version(self) -> u32 {
        match self.form {
            BodyRecordForm::Strings | BodyRecordForm::Entry => 15,
            BodyRecordForm::Named | BodyRecordForm::NamedWithPreset => {
                BODY_PRESENTATION_TYPE_VERSION
            }
        }
    }
}

pub(crate) fn f3d_with_occurrence_appearances(
    map: BodyMapForm,
    own: Option<BodyRecord>,
    appearances: &[Record],
) -> Vec<u8> {
    let mut visuals = appearances
        .iter()
        .map(|record| record.visual)
        .collect::<Vec<_>>();
    visuals.sort_unstable();
    visuals.dedup();
    f3d_with_occurrence_appearances_and_assets(
        map,
        own.map(|own| (own, &[][..])),
        appearances,
        &visuals,
        &synthetic_geometry_smbh(),
    )
}

/// As [`f3d_with_occurrence_appearances`], with an asset for each token of
/// `visuals` alone, the face entries of the body record, and the BREP stream.
pub(crate) fn f3d_with_occurrence_appearances_and_assets(
    map: BodyMapForm,
    own: Option<(BodyRecord, &[FaceEntry])>,
    appearances: &[Record],
    visuals: &[&str],
    brep: &[u8],
) -> Vec<u8> {
    let payload = own.map_or_else(Vec::new, |(own, faces)| own.payload(faces));
    let own = own.map(|(own, _)| own);
    let body = ComponentBody {
        map,
        version: own.map_or(15, BodyRecord::version),
        payload: &payload,
    };
    let scene_node = ExtraRecord {
        type_guid: BODY_SCENE_NODE_TYPE_GUID,
        version: BODY_SCENE_NODE_TYPE_VERSION,
        module: "Scene",
        entity: SCENE_NODE,
        payload: Vec::new(),
    };
    let extra = (600_u32..)
        .zip(appearances)
        .map(|(entity, record)| record.at(entity))
        .chain([scene_node])
        .collect::<Vec<_>>();
    let (bulk, meta) = nested_local_component_design_with_body(&[300], body, &extra);
    let assets = visuals
        .iter()
        .enumerate()
        .map(|(ordinal, visual)| {
            let mut color = GENERATED_COLOR;
            color[ordinal % 3] += 0.5;
            (
                format!(
                    "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.{ordinal}.protein"
                ),
                protein_asset(&generated_colored_instance_properties(visual, color)),
            )
        })
        .collect::<Vec<_>>();
    let assets = assets
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect::<Vec<_>>();
    f3d_with_breps_design_and_assets(&[(map.blob_name(), brep)], &bulk, &meta, &assets)
}
