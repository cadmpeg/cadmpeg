// SPDX-License-Identifier: Apache-2.0
//! A generated design with one mesh collection. `docs/formats/f3d.md` §3.1
//! gives the records and §1.1.2 the `.paramesh` container.

use super::inline_mesh_fixture::{mesh_record, mesh_scope, EDGES, POSITIONS, TRIANGLES};
use super::streams_fixture::design_metastream_with_records;
use super::timeline_fixture::{append_timeline_of, TIMELINE_TYPE};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream_and_entries as f3d_with_entries;
use super::{indexed_header, lp_ascii, lp_utf16, push_marked_reference, write_marked_reference};
use crate::layout::{
    paramesh_collection_owner_backlink_prefix as collection_owner,
    paramesh_mesh_body_join_prefix as mesh_body, paramesh_scene_state as scene_state,
};

const COLLECTION: u32 = 100;
const TEXTURES: u32 = 101;
const COLLECTION_OWNER: u32 = 102;
const BODY_OWNER: u32 = 103;
const IMPORT_SCOPE: u32 = 104;
/// A scope that the design does not store as a `Base Mesh Feature`.
const OPERATION_SCOPE: u32 = 105;
/// A `Mesh` scope and the mesh record that it stores.
const INLINE_SCOPE_RECORD: u32 = 106;
const INLINE_MESH_RECORD: u32 = 107;
const TEXTURE_FILENAME_RECORD: u32 = 108;
/// The body at list position `n` holds the records from `BODIES + 20 * n`.
const BODIES: u32 = 200;
const RECORDS_PER_BODY: u32 = 20;

const ENTRY: usize = 0;
const GUID: usize = 1;
const BODY: usize = 2;
const MESH_COLLECTION: usize = 3;
const COLLECTION_BASE: usize = 4;
const TEXTURE_TABLE: usize = 5;
const WRAPPER: usize = 6;
const SCOPE: usize = 7;
const SCOPE_BASE: usize = 8;
const STATE: usize = 9;
const NODE: usize = 10;
const AUXILIARY: usize = 11;
const OWNER_OF_COLLECTION: usize = 12;
const OWNER_OF_BODY: usize = 13;
const DIRECT_STATE: usize = 14;
const FACE_GROUPS: usize = 15;
const REDUCE: usize = 16;
const INLINE_SCOPE: usize = 17;
const INLINE_MESH: usize = 18;
const TEXTURE_FILENAME: usize = 19;

/// Type GUID, base-type GUID, version and add-in of each record type, in the
/// order of the indices above.
const TYPES: [(&str, &str, u32, &str); 20] = [
    (
        "A1BAA3F6-4B67-4A0D-BACC-75F38A2230F3",
        "130A0711-4E92-4FCD-AADE-B9C82238BB27",
        0,
        "ParaMesh",
    ),
    (
        crate::records::mesh::MESH_GUID_TYPE_GUID,
        crate::records::mesh::MESH_GUID_BASE_TYPE_GUID,
        crate::records::mesh::MESH_GUID_TYPE_VERSION,
        "ParaMesh",
    ),
    (
        "EA90DA22-556C-4C61-89BB-20C2681B7A9D",
        "CB844AB6-240D-4FC9-9C9F-3679DC896D6F",
        7,
        "ParaMesh",
    ),
    (
        "443807AD-8025-41A3-8A50-5157579C3D78",
        "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
        0,
        "ParaMesh",
    ),
    (
        "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
        "834C9DEF-4C39-4587-A08D-A5BD1267B7B4",
        0,
        "CommonData",
    ),
    (
        "6FC173DC-C7E3-402C-A8C0-891A26DADF8D",
        "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
        0,
        "ParaMesh",
    ),
    (
        "E5B3F49A-D8D0-4EEF-BC2B-FCDDAEF9745E",
        "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
        0,
        "ParaMesh",
    ),
    (
        "99F6967E-ED35-4222-B906-5CCF0AC70B53",
        "2FCB0587-233E-449B-9724-9AAE5AA23647",
        0,
        "Fusion",
    ),
    (
        "CB844AB6-240D-4FC9-9C9F-3679DC896D6F",
        "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
        1,
        "DataModel",
    ),
    (
        "F85F2E62-7627-4922-A16D-53E1275D2AAC",
        "D0EDEF7C-5879-45A4-9651-900659CC4FDD",
        0,
        "Scene",
    ),
    (
        "702B9CD2-537C-429E-8CC4-22BEEEB98C37",
        "EB7847AF-E60D-4AB0-A736-4AC00C1F1D21",
        1,
        "Scene",
    ),
    (
        "2343B7AB-A2E0-4C66-8B74-99A05E4C670B",
        "74D7FEF9-44E9-494D-A25D-81EC33D2841E",
        1,
        "Scene",
    ),
    (
        "E03784ED-5E19-4E14-B9F2-3B07017018CD",
        "42054630-20A0-40E1-B969-CFE9E742F5C9",
        23,
        "Fusion",
    ),
    (
        "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA",
        "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
        4,
        "Body",
    ),
    (
        "4912A0EC-8A3D-4FE2-9F0F-A5C2CB493A07",
        "804A1AC8-DCA8-4204-AED5-1E64BE8B7CAB",
        0,
        "Scene",
    ),
    (
        "CA2AE956-FD81-4EBD-A601-F93A0F335722",
        "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF",
        3,
        "Fusion",
    ),
    (
        "BE693D4C-741E-4794-A93E-5BFED71E9E13",
        "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF",
        2,
        "Fusion",
    ),
    (
        "6050B41C-C7D0-49DF-B5B9-DEC19A6682D2",
        "2FCB0587-233E-449B-9724-9AAE5AA23647",
        1,
        "Fusion",
    ),
    (
        "A8D4060F-FDFA-4149-B877-5D651339221E",
        "CB844AB6-240D-4FC9-9C9F-3679DC896D6F",
        9,
        "Fusion",
    ),
    (
        "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573",
        "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
        0,
        "",
    ),
];

/// The scope that a mesh body names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyScope {
    /// The import scope, which lists the body.
    Import,
    /// The scope of an operation that makes the body.
    Operation,
}

/// The Scene record that a mesh body names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyScene {
    /// The Scene node, which names the Scene state.
    Node,
    /// The Scene state itself.
    State,
}

/// One mesh body record and the geometry state that its GUID slot names. The
/// mesh of a state is one triangle whose legs are `size` centimetres.
#[derive(Clone, Copy)]
pub(crate) struct MeshBodyCase {
    pub(crate) size: f32,
    /// The leg of the state before the last operation, whose GUID and
    /// entry-name records stay in the segment.
    pub(crate) earlier: Option<f32>,
    /// Whether the collection lists the body.
    pub(crate) listed: bool,
    pub(crate) scope: BodyScope,
    pub(crate) scene: BodyScene,
    /// Whether the wrapper that the body names is stored.
    pub(crate) wrapped: bool,
    /// Whether a `GenerateFaceGroups` scope names the current state and then
    /// the earlier one.
    pub(crate) face_groups: bool,
    /// The leg of the state from which a `MeshReduce` scope made the earlier
    /// one.
    pub(crate) reduced: Option<f32>,
}

impl MeshBodyCase {
    /// An imported body that no operation changed.
    pub(crate) const fn imported(size: f32) -> Self {
        Self {
            size,
            earlier: None,
            listed: true,
            scope: BodyScope::Import,
            scene: BodyScene::Node,
            wrapped: true,
            face_groups: false,
            reduced: None,
        }
    }
}

struct Stream {
    bulk: Vec<u8>,
    records: Vec<(u64, u64)>,
    entities: Vec<Vec<u64>>,
}

impl Stream {
    /// Append one record of type `kind`: its header, then `payload`.
    fn push(&mut self, kind: usize, index: u32, payload: &[u8]) {
        let mut record = Vec::new();
        indexed_header(&mut record, tag(kind), index);
        record.extend_from_slice(payload);
        self.push_record(kind, index, &record);
    }

    /// Append the complete record `record` of type `kind`.
    fn push_record(&mut self, kind: usize, index: u32, record: &[u8]) {
        let offset = u64::try_from(self.bulk.len()).expect("record offset");
        self.records.push((u64::from(index), offset));
        self.entities[kind].push(u64::from(index));
        self.bulk.extend_from_slice(record);
    }
}

fn tag(kind: usize) -> [u8; 3] {
    (256 + kind)
        .to_string()
        .into_bytes()
        .try_into()
        .expect("three digits")
}

/// `count` zero bytes and one reference.
fn reference_after(count: usize, target: u32) -> Vec<u8> {
    let mut out = vec![0; count];
    push_marked_reference(&mut out, target);
    out
}

fn counted(out: &mut Vec<u8>, targets: &[u32]) {
    let count = u32::try_from(targets.len()).expect("reference count");
    out.extend_from_slice(&count.to_le_bytes());
    for target in targets {
        push_marked_reference(out, *target);
    }
}

/// The Scene footer without bounds.
fn unset_footer() -> Vec<u8> {
    let mut footer = vec![0xff; 50];
    footer[0] = 1;
    for at in [6, 14, 22, 30, 38, 46] {
        footer[1 + at] = 0xef;
    }
    for at in [31, 39, 47] {
        footer[1 + at] = 0x7f;
    }
    footer[49] = 1;
    footer
}

/// The GUID text of geometry state `ordinal`; the archive entry has it too.
fn state_guid(ordinal: u32) -> String {
    format!("AAAAAAAA-BBBB-4CCC-8DDD-{ordinal:012}")
}

fn entry_name(ordinal: u32) -> String {
    format!("ParaMeshGeometry.{}.paramesh", state_guid(ordinal))
}

/// One protobuf field of wire type 2.
fn field(number: u8, payload: &[u8]) -> Vec<u8> {
    let key = u16::from(number) << 3 | 2;
    let mut out = Vec::new();
    if key < 0x80 {
        out.push(u8::try_from(key).expect("one-byte key"));
    } else {
        out.push(u8::try_from(key & 0x7f).expect("low bits") | 0x80);
        out.push(u8::try_from(key >> 7).expect("high bits"));
    }
    let length = u8::try_from(payload.len()).expect("payload length");
    assert!(length < 0x80);
    out.push(length);
    out.extend_from_slice(payload);
    out
}

fn chunk(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut out = u64::try_from(body.len())
        .expect("chunk length")
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// A stream chunk in the stored mode: its bytes follow uncompressed.
fn stored_stream(descriptor: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut body = u16::try_from(descriptor.len())
        .expect("descriptor length")
        .to_le_bytes()
        .to_vec();
    body.extend_from_slice(descriptor);
    let length = u32::try_from(payload.len()).expect("stream length");
    body.extend_from_slice(&length.to_le_bytes());
    body.extend_from_slice(&[0x5d, 0xfe]);
    body.extend_from_slice(payload);
    chunk(4, &body)
}

/// The container of the triangle (0, 0, 0), (size, 0, 0), (0, size, 0).
fn container(ordinal: u32, size: f32) -> Vec<u8> {
    let mut property = field(1, b"fusion_uuid");
    property.extend(field(3, state_guid(ordinal).as_bytes()));
    let mut registry = field(8, &property);
    // Field 9: no face groups.
    registry.extend_from_slice(&[9 << 3, 0]);
    registry.extend(field(12, b"f14c5fd0-4831-41dc-802d-145a4a5fb6bd"));
    registry.extend(field(21, b"v"));
    registry.extend(field(22, b"t"));

    let mut out = crate::paramesh::MAGIC.to_vec();
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&[0; 32]);
    let length = u64::try_from(registry.len()).expect("registry length");
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&registry);
    out.extend(chunk(3, &[0x82, 0xa1, b'v', 2, 0xa1, b't', 3]));
    let vertices = [[0.0, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0]]
        .iter()
        .flatten()
        .flat_map(|value: &f32| value.to_le_bytes())
        .collect::<Vec<_>>();
    out.extend(stored_stream(
        &[0x82, 0xa1, b'D', 3, 0xa1, b'T', 3],
        &vertices,
    ));
    let corners = [1_i32, 1, 2]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect::<Vec<_>>();
    out.extend(stored_stream(
        &[0x82, 0xa1, b'T', 1, 0xa1, b'd', 1],
        &corners,
    ));
    out
}

/// The records of the geometry state with GUID record `guid`.
fn push_state(stream: &mut Stream, guid: u32) {
    let entry = guid + 1;
    let mut payload = reference_after(10, guid);
    lp_utf16(&mut payload, &entry_name(guid));
    stream.push(ENTRY, entry, &payload);
    let mut payload = vec![0; 21];
    lp_ascii(&mut payload, &state_guid(guid));
    push_marked_reference(&mut payload, entry);
    payload.extend_from_slice(&[0; 4]);
    stream.push(GUID, guid, &payload);
}

fn push_body(stream: &mut Stream, first: u32, case: MeshBodyCase) {
    let [guid, earlier, body, wrapper, state, node, auxiliary] =
        [0, 2, 4, 5, 6, 7, 8].map(|at| first + at);
    push_state(stream, guid);
    if case.earlier.is_some() {
        push_state(stream, earlier);
    }

    let mut payload = vec![0_u8; 600 - 11];
    for transform in [mesh_body::FIRST_TRANSFORM, mesh_body::SECOND_TRANSFORM] {
        for diagonal in 0..4 {
            let at = transform - 11 + diagonal * 5 * 8;
            payload[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
    }
    let scope = match case.scope {
        BodyScope::Import => IMPORT_SCOPE,
        BodyScope::Operation => OPERATION_SCOPE,
    };
    for (at, target) in [
        (mesh_body::FEATURE_SCOPE_REFERENCE, scope),
        (mesh_body::WRAPPER_REFERENCE, wrapper),
        (mesh_body::BODY_OWNER_REFERENCE, BODY_OWNER),
        (mesh_body::CONTAINER_GUID_REFERENCE, guid),
        (
            mesh_body::SCENE_NODE_REFERENCE,
            match case.scene {
                BodyScene::Node => node,
                BodyScene::State => state,
            },
        ),
        (600 - 11, COLLECTION),
    ] {
        write_marked_reference(&mut payload, at - 11, target);
    }
    stream.push(BODY, body, &payload);
    if case.wrapped {
        let mut payload = reference_after(10, body);
        payload.extend_from_slice(&[0; 8]);
        stream.push(WRAPPER, wrapper, &payload);
    }

    let mut payload = vec![0; scene_state::FOOTER_MARKER - 11];
    payload.extend(unset_footer());
    if case.scene == BodyScene::State {
        stream.push(DIRECT_STATE, state, &payload);
        return;
    }
    stream.push(STATE, state, &payload);
    let mut payload = vec![0; 14];
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    push_marked_reference(&mut payload, state);
    payload.extend_from_slice(&3_u32.to_le_bytes());
    push_marked_reference(&mut payload, auxiliary);
    payload.extend_from_slice(&[0; 24]);
    payload.extend(unset_footer());
    stream.push(NODE, node, &payload);
    stream.push(AUXILIARY, auxiliary, &[]);
}

/// The `Base Mesh Feature` scope that lists `bodies`.
fn push_import_scope(stream: &mut Stream, bodies: &[u32]) {
    let mut payload = vec![0; 10];
    counted(&mut payload, bodies);
    payload.extend_from_slice(&[0; 24]);
    counted(&mut payload, &[BODY_OWNER]);
    payload.extend_from_slice(&7_u32.to_le_bytes());
    lp_utf16(&mut payload, "Base Mesh Feature");
    let mut tail = [0; 78];
    tail[..4].copy_from_slice(&1_u32.to_le_bytes());
    tail[31..35].copy_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&tail);
    indexed_header(&mut payload, tag(SCOPE_BASE), IMPORT_SCOPE);
    payload.extend(reference_after(8, BODY_OWNER));
    stream.push(SCOPE, IMPORT_SCOPE, &payload);
}

/// The `GenerateFaceGroups` scope `index`, whose first mesh reference names the
/// GUID record `related` and whose second names `source`.
fn push_face_groups(stream: &mut Stream, index: u32, related: u32, source: u32) {
    let mut payload = reference_after(10, BODY_OWNER);
    payload.extend(reference_after(1, BODY_OWNER));
    payload.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut payload, related);
    push_marked_reference(&mut payload, source);
    payload.extend_from_slice(&0_u32.to_le_bytes());
    push_operation_scope(stream, FACE_GROUPS, "GenerateFaceGroups", index, payload);
}

/// The scope `index` of the operation `name`: its `prefix`, then the common
/// scope payload.
fn push_operation_scope(stream: &mut Stream, kind: usize, name: &str, index: u32, prefix: Vec<u8>) {
    let mut payload = prefix;
    push_marked_reference(&mut payload, BODY_OWNER);
    payload.push(0);
    lp_utf16(&mut payload, "00000000-0000-0000-0000-000000000000");
    payload.extend_from_slice(&[0; 3]);
    counted(&mut payload, &[BODY_OWNER]);
    payload.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut payload, name);
    let mut tail = [0; 77];
    tail[..4].copy_from_slice(&1_u32.to_le_bytes());
    tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
    payload.extend_from_slice(&tail);
    indexed_header(&mut payload, tag(SCOPE_BASE), index);
    payload.extend(reference_after(8, BODY_OWNER));
    stream.push(kind, index, &payload);
}

/// An archive whose Design stores `cases` and the container of each state.
pub(crate) fn f3d_with_mesh_bodies(cases: &[MeshBodyCase]) -> Vec<u8> {
    archive(cases, false, None)
}

/// [`f3d_with_mesh_bodies`] with a `Mesh` scope after the import scope. It
/// stores the tetrahedron of the inline-mesh fixture in the Design stream.
pub(crate) fn f3d_with_mesh_bodies_and_inline_mesh(cases: &[MeshBodyCase]) -> Vec<u8> {
    archive(cases, true, None)
}

/// An archive with one mesh body whose texture table names the file
/// `filename`. The archive holds `image` as that file, where stated.
pub(crate) fn f3d_with_textured_mesh(filename: &str, image: Option<&[u8]>) -> Vec<u8> {
    archive(
        &[MeshBodyCase::imported(1.0)],
        false,
        Some((filename, image)),
    )
}

fn archive(
    cases: &[MeshBodyCase],
    inline: bool,
    texture: Option<(&str, Option<&[u8]>)>,
) -> Vec<u8> {
    let mut stream = Stream {
        bulk: Vec::new(),
        records: Vec::new(),
        entities: vec![Vec::new(); TYPES.len()],
    };
    let placed = (0..)
        .map(|ordinal| BODIES + RECORDS_PER_BODY * ordinal)
        .zip(cases.iter().copied())
        .collect::<Vec<_>>();
    let bodies = |select: fn(&MeshBodyCase) -> bool| {
        placed
            .iter()
            .filter(|(_, case)| select(case))
            .map(|(first, _)| first + 4)
            .collect::<Vec<_>>()
    };

    let listed = bodies(|case| case.listed);
    let count = u32::try_from(listed.len()).expect("body count");
    let mut payload = vec![0; 10];
    payload.extend_from_slice(&count.to_le_bytes());
    payload.extend_from_slice(&[1, 1]);
    push_marked_reference(&mut payload, TEXTURES);
    indexed_header(&mut payload, tag(COLLECTION_BASE), COLLECTION);
    payload.extend_from_slice(&[0; 9]);
    counted(&mut payload, &listed);
    push_marked_reference(&mut payload, COLLECTION_OWNER);
    stream.push(MESH_COLLECTION, COLLECTION, &payload);
    let mut payload = vec![0; 10];
    let textures = u32::from(texture.is_some()).to_le_bytes();
    payload.extend_from_slice(&textures);
    if texture.is_some() {
        lp_ascii(&mut payload, &state_guid(0));
        payload.extend_from_slice(&[0; 4]);
    }
    payload.extend_from_slice(&textures);
    if let Some((filename, _)) = texture {
        lp_ascii(&mut payload, &state_guid(0));
        push_marked_reference(&mut payload, TEXTURE_FILENAME_RECORD);
        let mut name = vec![0; 10];
        lp_utf16(&mut name, filename);
        stream.push(TEXTURE_FILENAME, TEXTURE_FILENAME_RECORD, &name);
    }
    stream.push(TEXTURE_TABLE, TEXTURES, &payload);
    let backlink = collection_owner::COLLECTION_BACKLINK - 11;
    stream.push(
        OWNER_OF_COLLECTION,
        COLLECTION_OWNER,
        &reference_after(backlink, COLLECTION),
    );
    stream.push(OWNER_OF_BODY, BODY_OWNER, &[]);
    let imported = bodies(|case| case.scope == BodyScope::Import);
    if !imported.is_empty() {
        push_import_scope(&mut stream, &imported);
    }
    let mut containers = Vec::new();
    for (first, case) in &placed {
        push_body(&mut stream, *first, *case);
        containers.push((entry_name(*first), container(*first, case.size)));
        if let Some(size) = case.earlier {
            containers.push((entry_name(first + 2), container(first + 2, size)));
        }
        if let Some(size) = case.reduced {
            let oldest = first + 10;
            push_state(&mut stream, oldest);
            containers.push((entry_name(oldest), container(oldest, size)));
            let mut prefix = reference_after(10, first + 2);
            push_marked_reference(&mut prefix, oldest);
            push_operation_scope(&mut stream, REDUCE, "MeshReduce", first + 12, prefix);
        }
        if case.face_groups {
            push_face_groups(&mut stream, first + 9, *first, first + 2);
        }
    }
    let mut items = Vec::new();
    if !imported.is_empty() {
        items.push(u64::from(IMPORT_SCOPE));
    }
    if inline {
        items.push(u64::from(INLINE_SCOPE_RECORD));
        stream.push_record(
            INLINE_SCOPE,
            INLINE_SCOPE_RECORD,
            &mesh_scope(
                &tag(INLINE_SCOPE),
                INLINE_SCOPE_RECORD,
                1,
                INLINE_MESH_RECORD,
            ),
        );
        stream.push_record(
            INLINE_MESH,
            INLINE_MESH_RECORD,
            &mesh_record(
                &tag(INLINE_MESH),
                INLINE_MESH_RECORD,
                INLINE_SCOPE_RECORD,
                &POSITIONS,
                &TRIANGLES,
                &EDGES,
            ),
        );
    }
    let timed = !items.is_empty();
    if timed {
        append_timeline_of(&mut stream.bulk, &mut stream.records, TYPES.len(), &items);
    }

    let types = TYPES
        .iter()
        .zip(&stream.entities)
        .map(|((guid, base, version, add_in), entities)| {
            (*guid, *base, *version, *add_in, entities.as_slice())
        })
        .chain(timed.then_some(TIMELINE_TYPE))
        .collect::<Vec<_>>();
    let entries = containers
        .iter()
        .map(|(name, bytes)| {
            (
                format!("FusionAssetName[Active]/ParaMeshGeometry.BlobParts/{name}"),
                bytes.as_slice(),
            )
        })
        .chain(texture.and_then(|(filename, image)| {
            Some((
                format!("FusionAssetName[Active]/Images.BlobParts/{filename}"),
                image?,
            ))
        }))
        .collect::<Vec<_>>();
    f3d_with_entries(
        &[],
        &[],
        &stream.bulk,
        &design_metastream_with_records(&types, &stream.records),
        &entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), *bytes))
            .collect::<Vec<_>>(),
    )
}
