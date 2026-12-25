// SPDX-License-Identifier: Apache-2.0
//! Occurrence-appearance records, and a generated design that stores them.

use super::body_map_fixture::f3d_with_breps_design_and_assets;
use super::component_design::{nested_local_component_design_with, ExtraRecord};
use super::protein_fixture::generated_instance_properties_for;
use super::smbh_geometry_fixture::synthetic_geometry_smbh;
use super::zip_fixture::protein_asset;
use super::{lp_utf16, push_reference_u64};
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID};

const TYPE_GUID: &str = "10506394-5BEB-4090-9B33-CF4AC5EBF26D";

/// How a record stores its path.
#[derive(Clone, Copy)]
pub(crate) enum StoredPath {
    /// References, outermost first.
    References,
    /// References and occurrence numbers.
    ReferencesAndNumbers,
    /// Occurrence numbers alone.
    Numbers,
}

/// One occurrence-appearance record.
#[derive(Clone)]
pub(crate) struct Record {
    /// The occurrence records of the path, outermost first. The map of the
    /// record lists them innermost first.
    pub(crate) path: Vec<u64>,
    /// An occurrence record in the map that is not in the path.
    pub(crate) beside: Option<u64>,
    pub(crate) stored: StoredPath,
    pub(crate) visual: &'static str,
    pub(crate) library: &'static str,
    pub(crate) version: u32,
    /// The first member of the record.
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

    /// The bytes after the indexed header.
    pub(crate) fn payload(&self) -> Vec<u8> {
        // The indexed header ends with eight zero bytes.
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
        // The root component and the attribute container.
        push_reference_u64(&mut out, 100);
        push_reference_u64(&mut out, 991);
        out
    }
}

/// The strings of the body-presentation record of the generated body.
#[derive(Clone, Copy)]
pub(crate) struct BodyRecord {
    /// The token of the physical material.
    pub(crate) material: &'static str,
    pub(crate) visual: &'static str,
    /// The library id after the visual token.
    pub(crate) library: &'static str,
}

/// The nested module design, whose body belongs to component `300`, with
/// `appearances` and with the strings `own` in the record of the body.
pub(crate) fn f3d_with_occurrence_appearances(
    own: Option<BodyRecord>,
    appearances: &[Record],
) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some(own) = own {
        lp_utf16(&mut body, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut body, own.material);
        lp_utf16(&mut body, own.visual);
        lp_utf16(&mut body, own.library);
    }
    let extra = (600_u32..)
        .zip(appearances)
        .map(|(entity, record)| ExtraRecord {
            type_guid: TYPE_GUID,
            version: record.version,
            module: "Component",
            entity,
            payload: record.payload(),
        })
        .collect::<Vec<_>>();
    let (bulk, meta) = nested_local_component_design_with(&[300], &body, &extra);
    let mut visuals = appearances
        .iter()
        .map(|record| record.visual)
        .collect::<Vec<_>>();
    visuals.sort_unstable();
    visuals.dedup();
    let assets = visuals
        .iter()
        .enumerate()
        .map(|(ordinal, visual)| {
            (
                format!(
                    "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.{ordinal}.protein"
                ),
                protein_asset(&generated_instance_properties_for(visual)),
            )
        })
        .collect::<Vec<_>>();
    let assets = assets
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect::<Vec<_>>();
    f3d_with_breps_design_and_assets(
        &[("BREP.module.smbh", &synthetic_geometry_smbh())],
        &bulk,
        &meta,
        &assets,
    )
}
