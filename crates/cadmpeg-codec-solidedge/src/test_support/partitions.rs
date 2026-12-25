// SPDX-License-Identifier: Apache-2.0
//! Synthetic Parasolid partitions and `PartsLiteData` body entries (`docs/formats/solidedge.md`, Transmit envelope and Geometry).

pub(crate) fn sphere_partition() -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    sphere_body(&mut bytes, 2);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// The sphere partition with a second sphere body, of nodes 32 to 35.
pub(crate) fn two_sphere_bodies_partition() -> Vec<u8> {
    let mut bytes = sphere_partition();
    bytes.truncate(bytes.len() - 4);
    sphere_body(&mut bytes, 32);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// The nodes of one sphere body: the body at index `base`, then its shell,
/// face and surface at the three following indices.
fn sphere_body(bytes: &mut Vec<u8>, base: u16) {
    node(bytes, 12, base);
    integer(bytes, 0);
    for _ in 0..6 {
        pointer(bytes, 1);
    }
    real(bytes, 1.0e-8);
    real(bytes, 1.0e-8);
    for _ in 0..3 {
        pointer(bytes, 1);
    }
    bytes.push(0);
    pointer(bytes, 1);
    bytes.extend_from_slice(&[1, 0]);
    pointer(bytes, base + 1);
    for _ in 0..6 {
        pointer(bytes, 1);
    }
    node(bytes, 13, base + 1);
    integer(bytes, 0);
    pointer(bytes, 1);
    pointer(bytes, base);
    pointer(bytes, 1);
    pointer(bytes, base + 2);
    for _ in 0..4 {
        pointer(bytes, 1);
    }
    node(bytes, 14, base + 2);
    integer(bytes, 0);
    pointer(bytes, 1);
    real(bytes, 0.0);
    for _ in 0..3 {
        pointer(bytes, 1);
    }
    pointer(bytes, base + 1);
    pointer(bytes, base + 3);
    bytes.push(b'+');
    for _ in 0..5 {
        pointer(bytes, 1);
    }
    node(bytes, 53, base + 3);
    integer(bytes, 0);
    pointer(bytes, 1);
    pointer(bytes, base);
    for _ in 0..3 {
        pointer(bytes, 1);
    }
    bytes.push(b'+');
    for value in [0.0, 0.0, 0.0, 0.007, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        real(bytes, value);
    }
}

/// The sphere partition whose body owns one attribute of the definition
/// named `definition`, with the character value `role`.
pub(crate) fn role_partition(definition: &str, role: &str) -> Vec<u8> {
    role_partition_with_identifier(definition, role, None)
}

/// [`role_partition`] whose attribute also holds a `REAL_VALUES` node of the
/// body identifier and the entry ordinal, when `identifier` is set.
pub(crate) fn role_partition_with_identifier(
    definition: &str,
    role: &str,
    identifier: Option<f64>,
) -> Vec<u8> {
    const KEY: u16 = 20;
    const DEFINITION: u16 = 21;
    const VALUES: u16 = 22;
    const ATTRIBUTE: u16 = 23;
    const IDENTIFIER: u16 = 24;
    const BODY: u16 = 2;
    let mut bytes = sphere_partition();
    bytes.truncate(bytes.len() - 4);
    for (kind, index, text) in [(79, KEY, definition), (84, VALUES, role)] {
        bytes.extend_from_slice(&u16::to_be_bytes(kind));
        integer(&mut bytes, u32::try_from(text.len()).unwrap());
        pointer(&mut bytes, index);
        bytes.extend_from_slice(text.as_bytes());
    }
    if let Some(identifier) = identifier {
        bytes.extend_from_slice(&83u16.to_be_bytes());
        integer(&mut bytes, 2);
        pointer(&mut bytes, IDENTIFIER);
        real(&mut bytes, identifier);
        real(&mut bytes, 1.0);
    }
    bytes.extend_from_slice(&80u16.to_be_bytes());
    integer(&mut bytes, 2);
    pointer(&mut bytes, DEFINITION);
    pointer(&mut bytes, 1);
    pointer(&mut bytes, KEY);
    integer(&mut bytes, 9);
    bytes.extend_from_slice(&[0; 8]);
    pointer(&mut bytes, 1);
    bytes.extend_from_slice(&[1; 14]);
    bytes.extend_from_slice(&[1, 2]);
    bytes.extend_from_slice(&81u16.to_be_bytes());
    integer(&mut bytes, if identifier.is_some() { 2 } else { 1 });
    pointer(&mut bytes, ATTRIBUTE);
    integer(&mut bytes, 7);
    pointer(&mut bytes, DEFINITION);
    pointer(&mut bytes, BODY);
    for _ in 0..4 {
        pointer(&mut bytes, 1);
    }
    if identifier.is_some() {
        pointer(&mut bytes, IDENTIFIER);
    }
    pointer(&mut bytes, VALUES);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// A `PartsLiteData` body entry (`solidedge.md` §12.2) with the given flag
/// word, entry kind, body identifier and body name.
pub(crate) fn body_entry(flags: u32, kind: u32, identifier: u32, name: &str) -> Vec<u8> {
    let feature: Vec<u16> = "Feature_1".encode_utf16().chain([0]).collect();
    let mut bytes = b"QQQQ".to_vec();
    for word in [
        8,
        flags,
        0,
        kind,
        identifier,
        1,
        u32::try_from(feature.len()).unwrap(),
    ] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for unit in feature {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let units: Vec<u16> = name.encode_utf16().collect();
    bytes.extend([0; crate::layout::parts_lite_body_name::COUNT]);
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// A `PartsLiteData` body entry of the older layout.
pub(crate) fn older_body_entry(flags: u32, kind: u32, identifier: u32) -> Vec<u8> {
    let feature: Vec<u16> = "Feature_1".encode_utf16().chain([0]).collect();
    let mut bytes = b"QQQQ".to_vec();
    for word in [
        4,
        flags,
        kind,
        identifier,
        u32::try_from(feature.len()).unwrap(),
    ] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for unit in feature {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// One solid body holding two solid regions and the void region, each solid
/// region owning one shell with one face on the shared sphere surface.
pub(crate) fn two_solid_regions_partition() -> Vec<u8> {
    shell_regions_partition(b'S', false)
}

/// One solid body holding a solid region with one face and a void region with
/// one cavity shell and one face, besides the exterior void region that owns
/// no shell.
pub(crate) fn solid_with_cavity_partition() -> Vec<u8> {
    shell_regions_partition(b'V', false)
}

/// The two solid regions of [`two_solid_regions_partition`], with a shell that
/// holds no face under the exterior void region.
pub(crate) fn solid_regions_with_void_shell_partition() -> Vec<u8> {
    shell_regions_partition(b'S', true)
}

/// A body with a region of type `S` owning shell 3 and a region of type
/// `second` owning shell 6, each shell with one face, then the exterior void
/// region, which owns shell 11 without a face when `exterior_shell` is set.
fn shell_regions_partition(second: u8, exterior_shell: bool) -> Vec<u8> {
    let mut bytes = body_partition(1, [1, 1, 1, 8, 1, 1]);
    for (shell, face, region) in [(3u16, 4u16, 8u16), (6, 7, 9)] {
        node(&mut bytes, 13, shell);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, face, 1, 1, region, 1]);
        node(&mut bytes, 14, face);
        integer(&mut bytes, 0);
        pointer(&mut bytes, 1);
        real(&mut bytes, 0.0);
        pointers(&mut bytes, &[1, 1, 1, shell, 5]);
        bytes.push(b'+');
        pointers(&mut bytes, &[1; 5]);
    }
    if exterior_shell {
        node(&mut bytes, 13, 11);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1, 1, 1, 10, 1]);
    }
    node(&mut bytes, 53, 5);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    for value in [0.0, 0.0, 0.0, 0.007, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        real(&mut bytes, value);
    }
    for (region, next, previous, shell, kind) in [
        (8u16, 9u16, 1u16, 3u16, b'S'),
        (9, 10, 8, 6, second),
        (10, 1, 9, if exterior_shell { 11 } else { 1 }, b'V'),
    ] {
        node(&mut bytes, 19, region);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, next, previous, shell]);
        bytes.push(kind);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// `sphere_partition` up to its first node.
pub(super) fn partition_header() -> Vec<u8> {
    let mut sphere = sphere_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&sphere)
        .unwrap()
        .unwrap();
    let header_len = records.nodes().next().unwrap().range().start;
    sphere.truncate(header_len);
    sphere
}

/// The partition header and a body node (12) of body kind `kind` with the
/// trailing references `links`.
fn body_partition(kind: u8, links: [u16; 6]) -> Vec<u8> {
    let mut bytes = partition_header();
    node(&mut bytes, 12, 2);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1; 6]);
    real(&mut bytes, 1.0e-8);
    real(&mut bytes, 1.0e-8);
    pointers(&mut bytes, &[1; 3]);
    bytes.push(0);
    pointer(&mut bytes, 1);
    bytes.extend_from_slice(&[kind, 0]);
    pointer(&mut bytes, 3);
    pointers(&mut bytes, &links);
    bytes
}

pub(super) fn node(bytes: &mut Vec<u8>, kind: u16, index: u16) {
    bytes.extend_from_slice(&kind.to_be_bytes());
    pointer(bytes, index);
}
pub(super) fn pointer(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_be_bytes());
}
pub(super) fn integer(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}
pub(super) fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

pub(crate) fn cube_partition() -> Vec<u8> {
    let mut bytes = partition_header();
    let coordinates = [
        [0.0, 0.0, 0.0],
        [0.002, 0.0, 0.0],
        [0.002, 0.002, 0.0],
        [0.0, 0.002, 0.0],
        [0.0, 0.0, 0.002],
        [0.002, 0.0, 0.002],
        [0.002, 0.002, 0.002],
        [0.0, 0.002, 0.002],
    ];
    let rings = [
        [0usize, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let edge_ends = [
        [0usize, 1],
        [1, 2],
        [2, 3],
        [3, 0],
        [4, 5],
        [5, 6],
        [6, 7],
        [7, 4],
        [0, 4],
        [1, 5],
        [2, 6],
        [3, 7],
    ];
    let normals = [
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
    ];
    let x_axes = [
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let mut incidences = Vec::new();
    for (face, ring) in rings.iter().enumerate() {
        for side in 0..4 {
            let ends = [ring[side], ring[(side + 1) % 4]];
            let edge = edge_ends
                .iter()
                .position(|pair| *pair == ends || *pair == [ends[1], ends[0]])
                .unwrap();
            incidences.push((face, side, edge, ends, edge_ends[edge] == ends));
        }
    }
    node(&mut bytes, 12, 2);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1; 6]);
    real(&mut bytes, 1.0e-8);
    real(&mut bytes, 1.0e-8);
    pointers(&mut bytes, &[1; 3]);
    bytes.push(0);
    pointer(&mut bytes, 1);
    bytes.extend_from_slice(&[1, 0]);
    pointer(&mut bytes, 3);
    pointers(&mut bytes, &[1; 6]);
    node(&mut bytes, 13, 3);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 4, 1, 1, 1, 1]);
    for face in 0..6 {
        node(&mut bytes, 14, wire_id(4, face));
        integer(&mut bytes, 0);
        pointer(&mut bytes, 1);
        real(&mut bytes, 0.0);
        pointers(
            &mut bytes,
            &[
                if face == 5 { 1 } else { wire_id(5, face) },
                if face == 0 { 1 } else { wire_id(3, face) },
                wire_id(16, face),
                3,
                wire_id(10, face),
            ],
        );
        bytes.push(b'+');
        pointers(&mut bytes, &[1; 5]);
        node(&mut bytes, 50, wire_id(10, face));
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        vector(&mut bytes, coordinates[rings[face][0]]);
        vector(&mut bytes, normals[face]);
        vector(&mut bytes, x_axes[face]);
        node(&mut bytes, 15, wire_id(16, face));
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, wire_id(62, face * 4), wire_id(4, face), 1]);
    }
    for (vertex, position) in coordinates.iter().enumerate() {
        let point = 37 - u16::try_from(vertex).unwrap();
        node(&mut bytes, 18, wire_id(22, vertex));
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 1, 1, 1, point]);
        real(&mut bytes, 0.0);
        pointer(&mut bytes, 2);
        node(&mut bytes, 29, point);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1]);
        vector(&mut bytes, *position);
    }
    for (edge, [start, end]) in edge_ends.iter().copied().enumerate() {
        let fin = incidences
            .iter()
            .position(|incidence| incidence.2 == edge)
            .unwrap();
        node(&mut bytes, 16, wire_id(38, edge));
        integer(&mut bytes, 0);
        pointer(&mut bytes, 1);
        real(&mut bytes, 0.0);
        pointers(
            &mut bytes,
            &[wire_id(62, fin), 1, 1, wire_id(50, edge), 1, 1, 2],
        );
        node(&mut bytes, 30, wire_id(50, edge));
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        vector(&mut bytes, coordinates[start]);
        vector(
            &mut bytes,
            std::array::from_fn(|axis| (coordinates[end][axis] - coordinates[start][axis]) / 0.002),
        );
    }
    for (fin, (face, side, edge, ends, forward)) in incidences.iter().copied().enumerate() {
        let other = incidences
            .iter()
            .enumerate()
            .position(|(index, incidence)| index != fin && incidence.2 == edge)
            .unwrap();
        node(&mut bytes, 17, wire_id(62, fin));
        pointers(
            &mut bytes,
            &[
                1,
                wire_id(16, face),
                wire_id(62, face * 4 + (side + 1) % 4),
                wire_id(62, face * 4 + (side + 3) % 4),
                wire_id(22, ends[1]),
                wire_id(62, other),
                wire_id(38, edge),
                1,
                1,
            ],
        );
        bytes.push(if forward { b'+' } else { b'-' });
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// A planar disc face of radius 5 mm bounded by one ring edge on a circle, with
/// no vertex: the single fin is its own successor and predecessor.
pub(crate) fn disc_partition() -> Vec<u8> {
    ring_face_partition(None)
}

/// The ring face of `disc_partition` on a `SWEPT_SURF` whose section is the
/// ring's circle, swept along +Z with the stated scale.
pub(crate) fn swept_ring_partition(scale: f64) -> Vec<u8> {
    ring_face_partition(Some(scale))
}

/// The ring face of `disc_partition` whose edge names no curve and whose fin
/// names an `SP_CURVE` (type 137, node 10) on no surface: the edge has
/// neither a vertex nor a carrier.
pub(crate) fn uncarried_ring_partition() -> Vec<u8> {
    uncarried(disc_partition())
}

/// The ring face of `swept_ring_partition` with the edge and fin of
/// `uncarried_ring_partition`.
pub(crate) fn uncarried_swept_ring_partition(scale: f64) -> Vec<u8> {
    uncarried(swept_ring_partition(scale))
}

fn uncarried(mut bytes: Vec<u8>) -> Vec<u8> {
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&bytes)
        .unwrap()
        .unwrap();
    let curve = |kind: u16| {
        records
            .nodes()
            .find(|node| node.kind() == kind)
            .unwrap()
            .field_range("curve")
            .unwrap()
    };
    let (edge, fin) = (curve(16), curve(17));
    bytes[edge].copy_from_slice(&1u16.to_be_bytes());
    bytes[fin].copy_from_slice(&10u16.to_be_bytes());
    bytes.truncate(bytes.len() - 4);
    node(&mut bytes, 137, 10);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1; 5]);
    bytes.push(b'+');
    pointers(&mut bytes, &[1; 3]);
    real(&mut bytes, 0.0);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

fn ring_face_partition(swept: Option<f64>) -> Vec<u8> {
    let mut bytes = body_partition(1, [1; 6]);
    node(&mut bytes, 13, 3);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 4, 1, 1, 1, 1]);
    node(&mut bytes, 14, 4);
    integer(&mut bytes, 0);
    pointer(&mut bytes, 1);
    real(&mut bytes, 0.0);
    pointers(&mut bytes, &[1, 1, 6, 3, 5]);
    bytes.push(b'+');
    pointers(&mut bytes, &[1; 5]);
    if let Some(scale) = swept {
        node(&mut bytes, 67, 5);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        pointer(&mut bytes, 9);
        vector(&mut bytes, [0.0, 0.0, 1.0]);
        real(&mut bytes, scale);
    } else {
        node(&mut bytes, 50, 5);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        vector(&mut bytes, [0.0, 0.0, 0.0]);
        vector(&mut bytes, [0.0, 0.0, 1.0]);
        vector(&mut bytes, [1.0, 0.0, 0.0]);
    }
    node(&mut bytes, 15, 6);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 7, 4, 1]);
    node(&mut bytes, 16, 8);
    integer(&mut bytes, 0);
    pointer(&mut bytes, 1);
    real(&mut bytes, 0.0);
    pointers(&mut bytes, &[7, 1, 1, 9, 1, 1, 2]);
    node(&mut bytes, 31, 9);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    vector(&mut bytes, [0.0, 0.0, 0.0]);
    vector(&mut bytes, [0.0, 0.0, 1.0]);
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    real(&mut bytes, 0.005);
    node(&mut bytes, 17, 7);
    pointers(&mut bytes, &[1, 6, 7, 7, 1, 1, 8, 1, 1]);
    bytes.push(b'+');
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

fn wire_id(base: u16, index: usize) -> u16 {
    base + u16::try_from(index).unwrap()
}
pub(super) fn pointers(bytes: &mut Vec<u8>, values: &[u16]) {
    for value in values {
        pointer(bytes, *value);
    }
}
pub(super) fn vector(bytes: &mut Vec<u8>, values: [f64; 3]) {
    for value in values {
        real(bytes, value);
    }
}

/// The ring face of `disc_partition` whose edge names an `INTERSECTION` of the
/// face's plane and a cylinder (node 10) that no face uses.
pub(crate) fn intersection_ring_partition() -> Vec<u8> {
    intersection_ring_with(|bytes| {
        node(bytes, 51, 10);
        integer(bytes, 0);
        pointers(bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        vector(bytes, [0.0, 0.0, 0.0]);
        vector(bytes, [0.0, 0.0, 1.0]);
        real(bytes, 0.005);
        vector(bytes, [1.0, 0.0, 0.0]);
    })
}

/// `intersection_ring_partition` with a `SWEPT_SURF` (node 10) as the unused
/// support: a line section (node 11) swept along +Z with a null scale.
pub(crate) fn intersection_swept_support_partition() -> Vec<u8> {
    intersection_ring_with(|bytes| {
        node(bytes, 67, 10);
        integer(bytes, 0);
        pointers(bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        pointer(bytes, 11);
        vector(bytes, [0.0, 0.0, 1.0]);
        real(bytes, -3.14158e13);
        node(bytes, 30, 11);
        integer(bytes, 0);
        pointers(bytes, &[1, 2, 1, 1, 1]);
        bytes.push(b'+');
        vector(bytes, [0.005, 0.0, 0.0]);
        vector(bytes, [0.0, 1.0, 0.0]);
    })
}

fn intersection_ring_with(support: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut bytes = disc_partition();
    let circle = cadmpeg_parasolid::records::PrimaryRecords::read(&bytes)
        .unwrap()
        .unwrap()
        .nodes()
        .find(|node| node.kind() == 31)
        .unwrap()
        .range();
    let mut curve = Vec::new();
    node(&mut curve, 38, 9);
    integer(&mut curve, 0);
    pointers(&mut curve, &[1, 2, 1, 1, 1]);
    curve.push(b'+');
    pointers(&mut curve, &[5, 10, 1, 1, 1]);
    bytes.splice(circle, curve);
    bytes.truncate(bytes.len() - 4);
    support(&mut bytes);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}
/// A wire shell with a line edge and a free vertex, in metres.
pub(crate) fn wire_members_partition(broken_chain: bool) -> Vec<u8> {
    let mut bytes = body_partition(2, [1; 6]);
    node(&mut bytes, 13, 3);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 4, 10, 1, 1]);
    node(&mut bytes, 16, 4);
    integer(&mut bytes, 0);
    pointer(&mut bytes, 1);
    real(&mut bytes, 0.0);
    pointers(
        &mut bytes,
        &[5, 1, if broken_chain { 99 } else { 1 }, 7, 1, 1, 2],
    );
    for (fin, vertex, other, sense) in [(5, 9, 6, b'+'), (6, 8, 5, b'-')] {
        node(&mut bytes, 17, fin);
        pointers(&mut bytes, &[1, 1, 1, 1, vertex, other, 4, 1, 1]);
        bytes.push(sense);
    }
    node(&mut bytes, 30, 7);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    vector(&mut bytes, [0.0, 0.0, 0.0]);
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    for (vertex, point, position) in [
        (8, 11, [0.0, 0.0, 0.0]),
        (9, 12, [0.002, 0.0, 0.0]),
        (10, 13, [0.0, 0.003, 0.0]),
    ] {
        node(&mut bytes, 18, vertex);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 1, 1, 1, point]);
        real(&mut bytes, 0.0);
        pointer(&mut bytes, 2);
        node(&mut bytes, 29, point);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 2, 1, 1]);
        vector(&mut bytes, position);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// Which vertex-ownership case [`general_acorn_and_wire_partition`] emits.
#[derive(Clone, Copy)]
pub(crate) enum AcornVertexCase {
    /// Two acorn shells whose vertices chain into the body's edge vertices.
    SharedBodyList,
    /// An acorn shell whose `vertex` names an edge vertex owned by the shell.
    ShellOwnedEdgeVertex,
    /// An acorn shell whose `vertex` names an edge vertex owned by the body.
    BodyOwnedEdgeVertex,
}

/// A general body (type 6) with two acorn shells and a wire shell whose
/// vertices share one `VERTEX.next` list.
pub(crate) fn general_acorn_and_wire_partition(case: AcornVertexCase) -> Vec<u8> {
    struct VertexSpec {
        id: u16,
        halfedge: u16,
        previous: u16,
        next: u16,
        point: u16,
        owner: u16,
        position: [f64; 3],
    }
    const BODY: u16 = 2;
    const REGION: u16 = 3;
    const ACORN_A: u16 = 4;
    const ACORN_B: u16 = 5;
    const WIRE_SHELL: u16 = 6;
    const EDGE: u16 = 7;
    const FIN_A: u16 = 8;
    const FIN_B: u16 = 9;
    const CURVE: u16 = 10;
    const V_A: u16 = 11;
    const V_B: u16 = 12;
    const V_E0: u16 = 13;
    const V_E1: u16 = 14;
    let first_vertex = match case {
        AcornVertexCase::SharedBodyList => V_A,
        AcornVertexCase::ShellOwnedEdgeVertex | AcornVertexCase::BodyOwnedEdgeVertex => V_E0,
    };
    let mut bytes = body_partition(6, [1, 1, 1, REGION, 1, first_vertex]);
    node(&mut bytes, 19, REGION);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, BODY, 1, 1, ACORN_A]);
    bytes.push(b'V');
    for (shell, next, edge, vertex) in [
        (ACORN_A, ACORN_B, 1, first_vertex),
        (ACORN_B, WIRE_SHELL, 1, V_B),
        (WIRE_SHELL, 1, EDGE, 1),
    ] {
        node(&mut bytes, 13, shell);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, 1, next, 1, edge, vertex, REGION, 1]);
    }
    node(&mut bytes, 16, EDGE);
    integer(&mut bytes, 0);
    pointer(&mut bytes, 1);
    real(&mut bytes, 0.0);
    pointers(&mut bytes, &[FIN_A, 1, 1, CURVE, 1, 1, WIRE_SHELL]);
    for (fin, vertex, other, sense) in [(FIN_A, V_E1, FIN_B, b'+'), (FIN_B, V_E0, FIN_A, b'-')] {
        node(&mut bytes, 17, fin);
        pointers(&mut bytes, &[1, 1, 1, 1, vertex, other, EDGE, 1, 1]);
        bytes.push(sense);
    }
    node(&mut bytes, 30, CURVE);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, BODY, 1, 1, 1]);
    bytes.push(b'+');
    vector(&mut bytes, [0.0, 0.0, 0.0]);
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    let v_e0_owner = match case {
        AcornVertexCase::ShellOwnedEdgeVertex => ACORN_A,
        AcornVertexCase::SharedBodyList | AcornVertexCase::BodyOwnedEdgeVertex => BODY,
    };
    let vertices: &[VertexSpec] = match case {
        AcornVertexCase::SharedBodyList => &[
            VertexSpec {
                id: V_A,
                halfedge: 1,
                previous: 1,
                next: V_B,
                point: 21,
                owner: ACORN_A,
                position: [0.0, 0.003, 0.0],
            },
            VertexSpec {
                id: V_B,
                halfedge: 1,
                previous: V_A,
                next: V_E0,
                point: 22,
                owner: ACORN_B,
                position: [0.0, 0.004, 0.0],
            },
            VertexSpec {
                id: V_E0,
                halfedge: FIN_B,
                previous: V_B,
                next: V_E1,
                point: 23,
                owner: v_e0_owner,
                position: [0.0, 0.0, 0.0],
            },
            VertexSpec {
                id: V_E1,
                halfedge: FIN_A,
                previous: V_E0,
                next: 1,
                point: 24,
                owner: BODY,
                position: [0.002, 0.0, 0.0],
            },
        ],
        AcornVertexCase::ShellOwnedEdgeVertex | AcornVertexCase::BodyOwnedEdgeVertex => &[
            VertexSpec {
                id: V_B,
                halfedge: 1,
                previous: 1,
                next: 1,
                point: 22,
                owner: ACORN_B,
                position: [0.0, 0.004, 0.0],
            },
            VertexSpec {
                id: V_E0,
                halfedge: FIN_B,
                previous: 1,
                next: V_E1,
                point: 23,
                owner: v_e0_owner,
                position: [0.0, 0.0, 0.0],
            },
            VertexSpec {
                id: V_E1,
                halfedge: FIN_A,
                previous: V_E0,
                next: 1,
                point: 24,
                owner: BODY,
                position: [0.002, 0.0, 0.0],
            },
        ],
    };
    for vertex in vertices {
        node(&mut bytes, 18, vertex.id);
        integer(&mut bytes, 0);
        pointers(
            &mut bytes,
            &[
                1,
                vertex.halfedge,
                vertex.previous,
                vertex.next,
                vertex.point,
            ],
        );
        real(&mut bytes, 0.0);
        pointer(&mut bytes, vertex.owner);
        node(&mut bytes, 29, vertex.point);
        integer(&mut bytes, 0);
        pointers(&mut bytes, &[1, vertex.id, 1, 1]);
        vector(&mut bytes, vertex.position);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

pub(crate) fn edge_sp_partition(cylinder: bool, trimmed: bool) -> Vec<u8> {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut nodes = XtNodes::default();
    if cylinder {
        nodes.cylinder(10, [0.0; 3], [0.0, 0.0, 1.0], 0.01, [1.0, 0.0, 0.0]);
    } else {
        nodes.plane(10, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    }
    let end = if cylinder {
        std::f64::consts::FRAC_PI_2
    } else {
        0.001
    };
    nodes
        .planar_nurbs_curve(
            20,
            21,
            1,
            &[[0.0, 0.002], [end, 0.002]],
            &[0.0, 1.0],
            &[2, 2],
        )
        .sp_curve(30, 10, 20);
    if trimmed {
        nodes.trimmed_curve(31, 30, [[0.0; 3]; 2], [0.75, 0.25]);
    }
    nodes.edge(40, 1, if trimmed { 31 } else { 30 });
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend(nodes.stream_body());
    bytes
}

pub(crate) fn spun_partition(arc: bool, profile: u16) -> Vec<u8> {
    let mut bytes = partition_header();
    node(&mut bytes, 68, 5);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    pointer(&mut bytes, profile);
    vector(&mut bytes, [0.001, 0.002, 0.003]);
    vector(&mut bytes, [0.0, 0.0, 1.0]);
    vector(&mut bytes, [-3.14158e13; 3]);
    vector(&mut bytes, [-3.14158e13; 3]);
    real(&mut bytes, -3.14158e13);
    real(&mut bytes, -3.14158e13);
    vector(&mut bytes, [1.0, 0.0, 0.0]);
    real(&mut bytes, -3.14158e13);
    node(&mut bytes, if arc { 31 } else { 30 }, 9);
    integer(&mut bytes, 0);
    pointers(&mut bytes, &[1, 2, 1, 1, 1]);
    bytes.push(b'+');
    vector(&mut bytes, [0.005, 0.002, 0.003]);
    vector(
        &mut bytes,
        if arc {
            [0.0, -1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        },
    );
    if arc {
        vector(&mut bytes, [1.0, 0.0, 0.0]);
        real(&mut bytes, 0.002);
    }
    bytes
}

pub(crate) fn construction_tolerant_partition(support: u8, misses: bool) -> Vec<u8> {
    use cadmpeg_parasolid::records::PrimaryRecords;
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
    let mut bytes = cube_partition();
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let fin = records.nodes().find(|node| node.index() == 62).unwrap();
    let edge = records
        .nodes()
        .find(|node| Some(node.index()) == fin.pointer("edge"))
        .unwrap();
    let face = records
        .nodes()
        .find(|node| node.pointer("surface") == Some(10))
        .unwrap();
    let patches = [
        (fin.field_range("curve").unwrap(), 100u16),
        (edge.field_range("curve").unwrap(), 1u16),
        (face.field_range("surface").unwrap(), 110u16),
    ];
    let tolerance = edge.field_range("tolerance").unwrap();
    for (range, value) in patches {
        bytes[range].copy_from_slice(&value.to_be_bytes());
    }
    bytes[tolerance].copy_from_slice(&1e-6_f64.to_be_bytes());
    let shift = if misses { 0.001 } else { 0.0 };
    let mut nodes = XtNodes::default();
    let points = match support {
        0 => {
            nodes
                .line(111, [shift, 0.0, 0.0], [0.0, 1.0, 0.0])
                .swept_surface(110, 111, [1.0, 0.0, 0.0]);
            [[0.0, 0.0], [0.002, 0.0]]
        }
        1 => {
            nodes
                .line(111, [shift, 0.0, 0.0], [0.0, 1.0, 0.0])
                .spun_surface(110, 111, [0.0; 3], [0.0, 0.0, 1.0]);
            [[0.0, 0.0], [0.002, 0.0]]
        }
        2 => {
            nodes.offset_surface(110, 10, 0.0);
            [[shift, 0.0], [shift, -0.002]]
        }
        _ => {
            let supports = if support == 3 { [120, 121] } else { [121, 120] };
            nodes
                .plane(120, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
                .plane(121, [-0.001, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
                .offset_surface(122, 120, 0.001)
                .offset_surface(123, 121, 0.001)
                .chart(
                    125,
                    (0.0, 1.0),
                    1e-9,
                    &[[0.0, -0.01, 0.001], [0.0, 0.01, 0.001]],
                )
                .intersection(124, [122, 123], 125, (1, 1))
                .blend_surface(110, supports, 124, 0.001);
            let section = if support == 3 { 0.0 } else { 1.0 };
            let factor = if misses { 1.2 } else { 1.01 };
            [[0.01 * factor, section], [0.012 * factor, section]]
        }
    };
    nodes
        .planar_nurbs_curve(101, 102, 1, &points, &[0.0, 1.0], &[2, 2])
        .sp_curve(100, 110, 101);
    let terminator = 4;
    bytes.truncate(bytes.len() - terminator);
    bytes.extend(nodes.plain_nodes());
    bytes
}
