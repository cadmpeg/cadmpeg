// SPDX-License-Identifier: Apache-2.0
//! Occurrence-appearance records, and a generated design that stores them.

use std::io::{Cursor, Write};

use super::assembly_fixture::{f3d_with_xref_placements_and_records, XREF_ROLE};
use super::body_map_fixture::f3d_with_breps_design_and_assets;
use super::component_design::{nested_local_component_design_with, BodyMapForm, ExtraRecord};
use super::protein_fixture::generated_instance_properties_for;
use super::smbh_geometry_fixture::synthetic_geometry_smbh;
use super::zip_fixture::protein_asset;
use super::{indexed_header, lp_utf16, push_reference_u64};
use crate::records::body_ownership::COMPONENT_GUID;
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

/// The occurrence record that places the component of another document.
pub(crate) const EXTERNAL_OCCURRENCE: u64 = 10;

/// A design without a body, which places a component of another document at
/// [`EXTERNAL_OCCURRENCE`] and stores `record`. With `asset`, it holds the
/// appearance of the record.
pub(crate) fn f3d_without_body_with_occurrence_appearance(record: &Record, asset: bool) -> Vec<u8> {
    let mut records = Vec::new();
    indexed_header(&mut records, *b"257", record.component);
    records.extend_from_slice(&[0; 8]);
    let appearance = u64::try_from(records.len()).expect("record offset");
    indexed_header(&mut records, *b"258", 600);
    records.extend(record.payload());
    let archive = f3d_with_xref_placements_and_records(
        "assembly-design",
        "root.f3d",
        &[("part.f3d", XREF_ROLE, crate::xref::IDENTITY_ROWS)],
        None,
        &records,
        &[
            (COMPONENT_GUID, u64::from(record.component), 0),
            (TYPE_GUID, 600, appearance),
        ],
    );
    if !asset {
        return archive;
    }
    let mut zip = zip::ZipWriter::new_append(Cursor::new(archive)).expect("the archive");
    zip.start_file(
        "FusionAssetName[Active]/ProteinAssets.BlobParts/ProteinAsset.0.protein",
        crate::zip_write::file_options(zip::CompressionMethod::Stored),
    )
    .expect("the asset entry");
    zip.write_all(&protein_asset(&generated_instance_properties_for(
        record.visual,
    )))
    .expect("the asset");
    zip.finish().expect("the archive").into_inner()
}

/// The strings of the body-presentation record of the generated body.
#[derive(Clone, Copy)]
pub(crate) struct BodyRecord {
    /// The token of the physical material.
    pub(crate) material: &'static str,
    pub(crate) visual: &'static str,
    /// The library id after the visual token.
    pub(crate) library: &'static str,
    /// Whether the record has the named-owner form with a colour, which states
    /// a material assignment.
    pub(crate) named: bool,
}

impl BodyRecord {
    /// The bytes after the indexed header of the record of body `350`.
    fn payload(self) -> Vec<u8> {
        let mut bytes = Vec::new();
        if self.named {
            bytes.extend_from_slice(&[0; 10]);
            lp_utf16(&mut bytes, "0_350");
            for channel in [0.2_f32, 0.4, 0.6, 1.0] {
                bytes.extend_from_slice(&channel.to_le_bytes());
            }
            bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            lp_utf16(&mut bytes, "22222222-2222-3333-4444-555555555551");
        }
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, self.material);
        if self.named {
            push_reference_u64(&mut bytes, 7);
            bytes.push(0);
            push_reference_u64(&mut bytes, 351);
            lp_utf16(&mut bytes, "Plate");
            bytes.extend_from_slice(&1.0_f32.to_le_bytes());
            bytes.extend_from_slice(&[1, 1]);
        }
        lp_utf16(&mut bytes, self.visual);
        lp_utf16(&mut bytes, self.library);
        bytes
    }
}

/// The nested module design, whose body belongs to component `300`, with
/// `appearances` and with the strings `own` in the record of the body.
/// The body map has the form `map`.
pub(crate) fn f3d_with_occurrence_appearances(
    map: BodyMapForm,
    own: Option<BodyRecord>,
    appearances: &[Record],
) -> Vec<u8> {
    let body = own.map_or_else(Vec::new, BodyRecord::payload);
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
    let (bulk, meta) = nested_local_component_design_with(&[300], map, &body, &extra);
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
        &[(map.blob_name(), &synthetic_geometry_smbh())],
        &bulk,
        &meta,
        &assets,
    )
}
