// SPDX-License-Identifier: Apache-2.0
//! Generated designs whose Design stream stores appearance records beside the
//! body-presentation record of the generated body.

use super::protein_fixture::{generated_colored_instance_properties, GENERATED_COLOR};
use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{lp_ascii, lp_utf16};
use crate::records::presentation::{
    APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
    BODY_PRESENTATION_TYPE_VERSION, PHYSICAL_MATERIAL_LIBRARY_ID,
};

/// The generated body and the browser-node GUID that names it.
const BODY: u64 = 985;
const NODE_GUID: &str = "ABCD0000-1111-8222-A333-444444444444";
/// The visual token of the generated body-presentation record.
pub(crate) const BODY_VISUAL: &str = "11111111-2222-3333-4444-555555555555";
pub(crate) const FACE_GUID: &str = "9a771b97-502c-4105-8693-54105a75c1dc";

const APPEARANCE_RECORD: u64 = 1985;
const MATERIAL_RECORD: u64 = 1986;

/// The list entity of a snapshot body map.
const LIST_RECORD: u64 = 1987;
/// The generated Body container.
const CONTAINER: u64 = 7;
/// The BREP blob that a snapshot body map names.
const SNAPSHOT_BLOB: &str = "BREP.synthetic.smb";

/// The visual token and the colour of an appearance of an archive.
pub(crate) type Asset<'a> = (&'a str, [f64; 4]);

/// The type registration of an appearance record.
#[derive(Clone, Copy)]
pub(crate) struct RecordType {
    pub(crate) guid: &'static str,
    pub(crate) base: &'static str,
    pub(crate) version: u32,
}

/// An earlier version of the body-presentation record.
pub(crate) const EARLIER_BODY_PRESENTATION: RecordType = RecordType {
    guid: BODY_PRESENTATION_TYPE_GUID,
    base: BODY_PRESENTATION_BASE_TYPE_GUID,
    version: BODY_PRESENTATION_TYPE_VERSION - 1,
};

/// The record that sets an appearance on a feature.
pub(crate) const FEATURE_APPEARANCE: RecordType = RecordType {
    guid: "BFB592FE-03DD-4DAA-A4AC-14D02ABB672A",
    base: "5662F619-2281-4AD9-93DC-1FCFDA1062E7",
    version: 0,
};

/// Type GUID, base type GUID, version, module, and entities.
type TypeRow = (
    &'static str,
    &'static str,
    u32,
    &'static str,
    &'static [u64],
);

/// A generated Design stream with its type rows and primary record index.
struct Design {
    bulk: Vec<u8>,
    records: Vec<(u64, u64)>,
    types: Vec<TypeRow>,
}

impl Design {
    fn generated() -> Self {
        let (bulk, records) = generated_design_bulkstream();
        Self {
            bulk,
            records,
            types: generated_design_types(GeneratedDesignMetastreamVariant::Base),
        }
    }

    /// Insert `bytes` at `at`, and move the records that start there or later.
    fn insert(&mut self, at: usize, bytes: &[u8]) {
        self.bulk.splice(at..at, bytes.iter().copied());
        let added = u64::try_from(bytes.len()).expect("inserted length");
        for (_, offset) in &mut self.records {
            if usize::try_from(*offset).expect("record offset") >= at {
                *offset += added;
            }
        }
    }

    /// Register `entity` as a record of `of`, and return its indexed header.
    fn register(&mut self, of: RecordType, entity: u64, entities: &'static [u64]) -> Vec<u8> {
        let mut header = Vec::new();
        lp_ascii(&mut header, &(256 + self.types.len()).to_string());
        header.extend_from_slice(&entity.to_le_bytes());
        self.types
            .push((of.guid, of.base, of.version, "Body", entities));
        header
    }

    /// Give the body-presentation records the type version `version`.
    fn set_body_version(&mut self, version: u32) {
        for row in &mut self.types {
            if row.0 == BODY_PRESENTATION_TYPE_GUID {
                row.2 = version;
            }
        }
    }

    /// Replace the first string `from` of the body record by `to`.
    fn replace_in_body(&mut self, from: &str, to: &str) {
        let (ordinal, start) = self.body_record();
        let end = usize::try_from(self.records[ordinal + 1].1).expect("record offset");
        let (mut old, mut new) = (Vec::new(), Vec::new());
        lp_utf16(&mut old, from);
        lp_utf16(&mut new, to);
        let at = self.bulk[start..end]
            .windows(old.len())
            .position(|window| window == old)
            .expect("the replaced string")
            + start;
        self.bulk.drain(at..at + old.len());
        self.bulk.splice(at..at, new.iter().copied());
        for (_, offset) in &mut self.records {
            let moved = usize::try_from(*offset).expect("record offset");
            if moved > at {
                *offset = u64::try_from(moved + new.len() - old.len()).expect("record offset");
            }
        }
    }

    fn body_record(&self) -> (usize, usize) {
        let ordinal = self
            .records
            .iter()
            .position(|(entity, _)| *entity == BODY)
            .expect("the generated body record");
        let start = usize::try_from(self.records[ordinal].1).expect("record offset");
        (ordinal, start)
    }

    /// Replace the modern body map by a snapshot map with the same pair, which
    /// names [`SNAPSHOT_BLOB`].
    fn store_snapshot_map(&mut self) {
        use crate::design::body::{
            BODY_MAP_CARRIER_TYPE_GUID, SNAPSHOT_BODY_LIST_TYPE_GUID,
            SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
        };
        use crate::test_support::push_reference_u64;

        let row = self
            .types
            .iter_mut()
            .find(|row| row.0 == BODY_MAP_CARRIER_TYPE_GUID)
            .expect("the generated body map");
        (row.0, row.2) = (SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID, 1);
        let [carrier] = *row.4 else {
            panic!("one generated body map")
        };
        let list = (
            SNAPSHOT_BODY_LIST_TYPE_GUID,
            "",
            0,
            "Body",
            &[LIST_RECORD][..],
        );
        self.types.push(list);
        assert_eq!(self.records[0], (carrier, 0));
        let end = usize::try_from(self.records[1].1).expect("record offset");
        // The class tag and the entity.
        let mut map = self.bulk[..7].to_vec();
        map.extend_from_slice(&carrier.to_le_bytes());
        map.extend_from_slice(&[0; 6]);
        push_reference_u64(&mut map, LIST_RECORD);
        map.extend_from_slice(&1_u32.to_le_bytes());
        map.extend_from_slice(&42_u64.to_le_bytes());
        map.extend_from_slice(&BODY.to_le_bytes());
        push_reference_u64(&mut map, CONTAINER);
        map.push(0);
        lp_utf16(&mut map, SNAPSHOT_BLOB);
        let length = map.len();
        self.bulk.splice(..end, map);
        for (_, offset) in &mut self.records[1..] {
            let moved = usize::try_from(*offset).expect("record offset") - end + length;
            *offset = u64::try_from(moved).expect("record offset");
        }
    }

    fn archive(&self, smbh: &[u8], visuals: &[&str]) -> Vec<u8> {
        let assets = visuals.iter().map(|visual| (*visual, GENERATED_COLOR));
        self.archive_with_assets(smbh, &assets.collect::<Vec<_>>())
    }

    /// As [`Design::archive`], with the BREP blob that a snapshot map names.
    fn snapshot_archive(&self, smb: &[u8], visuals: &[&str]) -> Vec<u8> {
        use crate::test_support::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream_and_entries;

        let assets = visuals.iter().map(|visual| (*visual, GENERATED_COLOR));
        f3d_with_smbh_and_instance_properties_and_design_with_metastream_and_entries(
            &[],
            &asset_properties(&assets.collect::<Vec<_>>()),
            &self.bulk,
            &design_metastream_with_records(&self.types, &self.records),
            &[(
                &format!("FusionAssetName[Active]/Breps.BlobParts/{SNAPSHOT_BLOB}"),
                smb,
            )],
        )
    }

    fn archive_with_assets(&self, smbh: &[u8], assets: &[Asset<'_>]) -> Vec<u8> {
        f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            smbh,
            &asset_properties(assets),
            &self.bulk,
            &design_metastream_with_records(&self.types, &self.records),
        )
    }
}

fn asset_properties(assets: &[Asset<'_>]) -> Vec<Vec<u8>> {
    assets
        .iter()
        .map(|(visual, color)| generated_colored_instance_properties(visual, *color))
        .collect()
}

/// One face entry of a body-presentation record.
#[derive(Clone, Copy)]
pub(crate) struct FaceEntry {
    pub(crate) face_guid: &'static str,
    pub(crate) color: [f32; 3],
    /// The inline type GUID of the reference to record `target`.
    pub(crate) type_guid: Option<&'static str>,
    pub(crate) target: u64,
    pub(crate) form: u8,
    pub(crate) visual: &'static str,
    pub(crate) library: &'static str,
    pub(crate) selector: &'static str,
    /// The two values after the selector.
    pub(crate) end: [f32; 2],
}

impl FaceEntry {
    /// An entry without an inline type GUID, which names `visual` and stores
    /// the default colour.
    pub(crate) const fn new(visual: &'static str) -> Self {
        Self {
            face_guid: FACE_GUID,
            color: [0.0; 3],
            type_guid: None,
            target: 1,
            form: 0,
            visual,
            library: APPEARANCE_LIBRARY_ID,
            selector: "Prism-093",
            end: [0.0, 1.0],
        }
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut entry = Vec::new();
        lp_utf16(&mut entry, self.face_guid);
        for component in self.color.into_iter().chain([1.0]) {
            entry.extend_from_slice(&component.to_le_bytes());
        }
        entry.push(1);
        entry.extend_from_slice(&self.target.to_le_bytes());
        if let Some(type_guid) = self.type_guid {
            lp_ascii(&mut entry, type_guid);
        }
        entry.extend_from_slice(&[0, 0, self.form]);
        lp_utf16(&mut entry, self.visual);
        lp_utf16(&mut entry, self.library);
        entry.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut entry, self.selector);
        for value in self.end {
            entry.extend_from_slice(&value.to_le_bytes());
        }
        entry
    }
}

/// An archive whose body-presentation record of type version `version` holds
/// `entry`. A material record with the browser-node GUID of the body
/// precedes the body record, as in a design with one component.
pub(crate) fn f3d_with_painted_face(smbh: &[u8], entry: &FaceEntry, version: u32) -> Vec<u8> {
    f3d_with_face_entries(smbh, std::slice::from_ref(entry), version)
}

/// As [`f3d_with_painted_face`], with several entries.
pub(crate) fn f3d_with_face_entries(smbh: &[u8], faces: &[FaceEntry], version: u32) -> Vec<u8> {
    f3d_with_face_entries_of_two_bodies(smbh, faces, &[], version)
}

/// As [`f3d_with_face_entries`], with a body-presentation record of another
/// body that stores the entries `others`.
pub(crate) fn f3d_with_face_entries_of_two_bodies(
    smbh: &[u8],
    faces: &[FaceEntry],
    others: &[FaceEntry],
    version: u32,
) -> Vec<u8> {
    let (design, visuals) = design_with_face_entries_of_two_bodies(faces, others, version);
    design.archive(smbh, &visuals)
}

/// As [`f3d_with_face_entries_of_two_bodies`], with a snapshot body map in
/// place of the modern one.
pub(crate) fn f3d_with_face_entries_and_a_snapshot_map(
    smb: &[u8],
    faces: &[FaceEntry],
    others: &[FaceEntry],
    version: u32,
) -> Vec<u8> {
    let (mut design, visuals) = design_with_face_entries_of_two_bodies(faces, others, version);
    design.store_snapshot_map();
    design.snapshot_archive(smb, &visuals)
}

fn design_with_face_entries_of_two_bodies(
    faces: &[FaceEntry],
    others: &[FaceEntry],
    version: u32,
) -> (Design, Vec<&'static str>) {
    let mut design = Design::generated();
    design.set_body_version(version);
    let (_, start) = design.body_record();
    let mut entity_id = Vec::new();
    lp_utf16(&mut entity_id, "0_985");
    let header_end = design.bulk[start..]
        .windows(entity_id.len())
        .position(|window| window == entity_id)
        .expect("the entity id of the body record")
        + start
        + entity_id.len();
    let count = u32::try_from(faces.len()).expect("entry count");
    let mut entries = count.to_le_bytes().to_vec();
    entries.extend(faces.iter().flat_map(FaceEntry::bytes));
    design.insert(header_end, &entries);

    let (ordinal, start) = design.body_record();
    let mut material = design.register(
        RecordType {
            guid: "55555555-6666-7777-8888-999999999999",
            base: "",
            version: 1,
        },
        MATERIAL_RECORD,
        &[MATERIAL_RECORD],
    );
    for value in [
        BODY_VISUAL,
        PHYSICAL_MATERIAL_LIBRARY_ID,
        "PrismMaterial-018",
        NODE_GUID,
    ] {
        lp_utf16(&mut material, value);
    }
    design.insert(start, &material);
    design.records.insert(
        ordinal,
        (
            MATERIAL_RECORD,
            u64::try_from(start).expect("record offset"),
        ),
    );
    if !others.is_empty() {
        let start = u64::try_from(design.bulk.len()).expect("record offset");
        let of = RecordType {
            version,
            ..EARLIER_BODY_PRESENTATION
        };
        let mut record = design.register(of, APPEARANCE_RECORD, &[APPEARANCE_RECORD]);
        let count = u32::try_from(others.len()).expect("entry count");
        record.extend_from_slice(&count.to_le_bytes());
        record.extend(others.iter().flat_map(FaceEntry::bytes));
        design.bulk.extend(record);
        design.records.push((APPEARANCE_RECORD, start));
    }
    let mut visuals = vec![BODY_VISUAL];
    for face in faces.iter().chain(others) {
        if !visuals.contains(&face.visual) {
            visuals.push(face.visual);
        }
    }
    (design, visuals)
}

/// How the body-presentation record of an earlier type version states the
/// appearance of the material of its body.
#[derive(Clone, Copy)]
pub(crate) struct MaterialAppearance {
    /// Whether the browser-node GUID of the record names its body.
    pub(crate) names_body: bool,
    /// Whether the archive holds the appearance.
    pub(crate) asset: bool,
    /// The type version of the record.
    pub(crate) version: u32,
}

/// An archive whose body-presentation record has an earlier type version and
/// stores the physical-material library id after its visual token.
pub(crate) fn f3d_with_material_appearance(smbh: &[u8], stated: MaterialAppearance) -> Vec<u8> {
    let mut design = Design::generated();
    design.replace_in_body(APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID);
    if !stated.names_body {
        design.replace_in_body(NODE_GUID, "BCDE0000-1111-8222-A333-444444444444");
    }
    design.set_body_version(stated.version);
    let visuals: &[&str] = if stated.asset { &[BODY_VISUAL] } else { &[] };
    design.archive(smbh, visuals)
}

/// An archive whose body-presentation record of type version `version` ends
/// with the appearance entry of its body, which stores the default colour and
/// `library`, and the bytes `tail`.
pub(crate) fn f3d_with_body_entry(
    smbh: &[u8],
    version: u32,
    library: &str,
    tail: &[u8],
) -> Vec<u8> {
    let mut design = Design::generated();
    design.set_body_version(version);
    let (ordinal, start) = design.body_record();
    let end = usize::try_from(design.records[ordinal + 1].1).expect("record offset");
    let mut visual = Vec::new();
    lp_utf16(&mut visual, BODY_VISUAL);
    let at = design.bulk[start..end]
        .windows(visual.len())
        .position(|window| window == visual)
        .expect("the visual token of the body record")
        + start;
    let mut face_guid = Vec::new();
    lp_utf16(&mut face_guid, FACE_GUID);
    let mut bytes = FaceEntry::new(BODY_VISUAL)
        .bytes()
        .split_off(face_guid.len());
    bytes.extend_from_slice(tail);
    design.bulk.drain(at..end);
    for (_, offset) in &mut design.records[ordinal + 1..] {
        *offset -= u64::try_from(end - at).expect("removed length");
    }
    design.insert(at, &bytes);
    design.replace_in_body(APPEARANCE_LIBRARY_ID, library);
    design.archive(smbh, &[BODY_VISUAL])
}

/// An archive whose body-presentation record stores `physical` as the library
/// id and the token of the physical material, and `visual` as the library id
/// of the visual token.
pub(crate) fn f3d_with_body_libraries(
    smbh: &[u8],
    physical: (&str, &str),
    visual: &str,
) -> Vec<u8> {
    let mut design = Design::generated();
    let (physical, token) = physical;
    design.replace_in_body("PrismMaterial-018", token);
    design.replace_in_body(PHYSICAL_MATERIAL_LIBRARY_ID, physical);
    design.replace_in_body(APPEARANCE_LIBRARY_ID, visual);
    design.archive(smbh, &[BODY_VISUAL])
}

/// An archive whose body-presentation record stores the visual token `visual`
/// before the library id `library`.
pub(crate) fn f3d_with_body_visual(smbh: &[u8], visual: &str, library: &str) -> Vec<u8> {
    f3d_with_body_visual_and_assets(smbh, visual, library, &[(visual, GENERATED_COLOR)])
}

/// As [`f3d_with_body_visual`], with the appearances `assets`, all of one
/// preset.
pub(crate) fn f3d_with_body_visual_and_assets(
    smbh: &[u8],
    visual: &str,
    library: &str,
    assets: &[Asset<'_>],
) -> Vec<u8> {
    let mut design = Design::generated();
    design.replace_in_body(APPEARANCE_LIBRARY_ID, library);
    design.replace_in_body(BODY_VISUAL, visual);
    design.archive_with_assets(smbh, assets)
}

/// An archive with a further record of type `of`, which stores `visual` after
/// the browser-node GUID of the body.
pub(crate) fn f3d_with_appearance_record(smbh: &[u8], of: RecordType, visual: &str) -> Vec<u8> {
    let assets = [(BODY_VISUAL, GENERATED_COLOR), (visual, GENERATED_COLOR)];
    f3d_with_appearance_record_and_assets(smbh, of, visual, &assets)
}

/// As [`f3d_with_appearance_record`], with the appearances `assets`.
pub(crate) fn f3d_with_appearance_record_and_assets(
    smbh: &[u8],
    of: RecordType,
    visual: &str,
    assets: &[Asset<'_>],
) -> Vec<u8> {
    let mut design = Design::generated();
    let start = u64::try_from(design.bulk.len()).expect("record offset");
    let mut record = design.register(of, APPEARANCE_RECORD, &[APPEARANCE_RECORD]);
    for value in [
        "e966e81d-2581-4d41-821d-839938974425",
        NODE_GUID,
        "DE897CF7-F483-4D31-A2D8-41671FE36D3D",
        PHYSICAL_MATERIAL_LIBRARY_ID,
        "PrismMaterial-018",
        "ba2d3026-32c4-4584-b0e1-a738e387fa35",
        visual,
        APPEARANCE_LIBRARY_ID,
        "Prism-090",
    ] {
        lp_utf16(&mut record, value);
    }
    design.bulk.extend(record);
    design.records.push((APPEARANCE_RECORD, start));
    design.archive_with_assets(smbh, assets)
}
