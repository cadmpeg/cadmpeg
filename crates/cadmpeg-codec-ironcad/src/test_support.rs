// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::compound::directory_entry;
use std::io::Write as _;

use flate2::write::ZlibEncoder;
use flate2::Compression;

pub(crate) const BLOCK_SIZE: u32 = 0x40000;

/// A framed stream whose zlib blocks each inflate to `block` bytes: as many
/// blocks as `payload` needs, and at least one.
pub(crate) fn framed_with(payload: &[u8], block: u32, declared: u64) -> Vec<u8> {
    let size = usize::try_from(block).unwrap();
    let blocks: Vec<Vec<u8>> = if payload.is_empty() {
        vec![Vec::new()]
    } else {
        payload.chunks(size).map(<[u8]>::to_vec).collect()
    };
    let compressed: Vec<Vec<u8>> = blocks
        .into_iter()
        .map(|mut inflated| {
            inflated.resize(size, 0);
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(&inflated).unwrap();
            encoder.finish().unwrap()
        })
        .collect();
    let mut stream = 0x3de3_de00_u32.to_le_bytes().to_vec();
    stream.extend_from_slice(&block.to_le_bytes());
    stream.extend_from_slice(&declared.to_le_bytes());
    for zlib in &compressed {
        stream.extend_from_slice(&u32::try_from(zlib.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(zlib);
    }
    stream
}

pub(crate) fn framed(payload: &[u8]) -> Vec<u8> {
    framed_with(payload, BLOCK_SIZE, u64::try_from(payload.len()).unwrap())
}

pub(crate) fn node(items: &[Vec<u8>]) -> Vec<u8> {
    let content: Vec<u8> = items.concat();
    let mut bytes = u64::try_from(content.len() + 8)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    bytes.extend_from_slice(&content);
    bytes
}

pub(crate) fn record_with(kernel: u32, words: [u32; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(24 + body.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    bytes.extend_from_slice(&0x0009_b401_u32.to_le_bytes());
    bytes.extend_from_slice(&kernel.to_le_bytes());
    for word in words {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(body);
    bytes
}

pub(crate) fn record(kernel: u32, body: &[u8]) -> Vec<u8> {
    record_with(kernel, [1, 1, 1, 0], body)
}

/// The prologue of a little-endian Parasolid transmit.
pub(crate) fn parasolid_prologue(description: &str, schema: &str) -> Vec<u8> {
    let mut bytes = vec![0x41];
    bytes.extend_from_slice(&u16::try_from(description.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(description.as_bytes());
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(schema.as_bytes());
    bytes
}

pub(crate) fn corpus(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/ironcad")
        .join(name);
    std::fs::read(path).unwrap()
}

#[derive(Clone, Copy)]
pub(crate) enum Sab {
    Name(&'static str),
    SubName(&'static str),
    Ref(i32),
    Long(i32),
    Enum(i32),
    Double(f64),
    Open,
    Close,
    Position([f64; 3]),
    Vector([f64; 3]),
    True,
    False,
    End,
}

pub(crate) fn acis_stream(items: &[Sab]) -> Vec<u8> {
    let mut bytes = b"ACIS BinaryFile".to_vec();
    for word in [3200_u32, 0, 1, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for text in ["IronCAD - 32.0", "ACIS 32.0 NT", "date"] {
        bytes.push(0x07);
        bytes.push(u8::try_from(text.len()).unwrap());
        bytes.extend_from_slice(text.as_bytes());
    }
    for value in [10.0_f64, 1.0e-6, 0.0] {
        bytes.push(0x06);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0x0a, 0x07, 3]);
    bytes.extend_from_slice(b"key");
    let mut defined = 0_u32;
    let name = |bytes: &mut Vec<u8>, tag: u8, text: &str, id: u32| {
        bytes.push(tag);
        bytes.push(u8::try_from(text.len() + 5).unwrap());
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(b'%');
        bytes.extend_from_slice(&id.to_le_bytes());
    };
    for item in items {
        match item {
            Sab::Name(text) | Sab::SubName(text) => {
                defined += 1;
                let tag = if matches!(item, Sab::Name(_)) {
                    0x0d
                } else {
                    0x0e
                };
                name(&mut bytes, tag, text, defined);
            }
            Sab::Ref(value) => {
                bytes.push(0x0c);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            Sab::Long(value) | Sab::Enum(value) => {
                bytes.push(if matches!(item, Sab::Long(_)) {
                    0x04
                } else {
                    0x15
                });
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            Sab::Double(value) => {
                bytes.push(0x06);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            Sab::Open => bytes.push(0x0f),
            Sab::Close => bytes.push(0x10),
            Sab::Position(value) | Sab::Vector(value) => {
                bytes.push(if matches!(item, Sab::Position(_)) {
                    0x13
                } else {
                    0x14
                });
                for component in value {
                    bytes.extend_from_slice(&component.to_le_bytes());
                }
            }
            Sab::True => bytes.push(0x0a),
            Sab::False => bytes.push(0x0b),
            Sab::End => bytes.push(0x11),
        }
    }
    bytes.extend_from_slice(&[0x0d, 16]);
    bytes.extend_from_slice(b"End-of-ACIS-data");
    bytes
}

pub(crate) fn plane_face_body() -> Vec<u8> {
    face_body("plane")
}

pub(crate) fn face_body(surface: &'static str) -> Vec<u8> {
    face_body_on(surface, 4)
}

pub(crate) fn plane_face_body_with_extension(extension: i32) -> Vec<u8> {
    acis_stream(&face_items("plane", 4, extension, -1))
}

/// A plane face bounded by one closed edge. Its curve is an intersection that
/// stores a parameter curve on the first support and no support surface.
pub(crate) fn plane_face_body_with_unmapped_support() -> Vec<u8> {
    use Sab::{Close, Double, End, Enum, False, Long, Name, Open, Position, Ref, SubName};
    const CORNERS: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
    ];
    let prefix = [Ref(-1), Long(-1), Long(-1), Ref(-1)];
    let polyline = |dimension: usize| {
        let mut items = vec![Name("nubs"), Long(1), Enum(0), Long(4)];
        for knot in [0.0, 1.0, 2.0, 3.0] {
            items.extend([Double(knot), Long(1)]);
        }
        items.extend(
            CORNERS
                .iter()
                .flat_map(|corner| &corner[..dimension])
                .map(|&value| Double(value)),
        );
        items
    };
    let mut items = face_items("plane", 4, -1, 5);
    let mut record = |name, fields: &[Sab]| {
        items.push(Name(name));
        items.extend(prefix);
        items.extend_from_slice(fields);
        items.push(End);
    };
    record("loop", &[Ref(-1), Ref(6), Ref(3)]);
    record(
        "coedge",
        &[Ref(6), Ref(6), Ref(-1), Ref(7), False, Ref(5), Ref(-1)],
    );
    record(
        "edge",
        &[
            Ref(8),
            Double(0.0),
            Ref(8),
            Double(3.0),
            Ref(6),
            Ref(10),
            False,
        ],
    );
    record("vertex", &[Ref(7), Ref(9)]);
    record("point", &[Position(CORNERS[0])]);
    items.extend([SubName("intcurve"), Name("curve")]);
    items.extend(prefix);
    items.extend([False, Open, Name("int_int_cur")]);
    items.extend(polyline(3));
    items.extend([Double(0.0), Name("null_surface"), Name("null_surface")]);
    items.extend(polyline(2));
    items.extend([Name("nullbs"), Close, End]);
    acis_stream(&items)
}

pub(crate) fn face_body_on(surface: &'static str, surface_ref: i32) -> Vec<u8> {
    acis_stream(&face_items(surface, surface_ref, -1, -1))
}

fn face_items(surface: &'static str, surface_ref: i32, extension: i32, loop_ref: i32) -> Vec<Sab> {
    use Sab::{End, False, Long, Name, Position, Ref, SubName, True, Vector};
    let low = Position([0.0, 0.0, 0.0]);
    let high = Position([1.0, 1.0, 0.0]);
    let prefix = [Ref(-1), Long(-1), Long(extension), Ref(-1)];
    let mut items = vec![Name("body")];
    items.extend(prefix);
    items.extend([
        Long(0),
        Ref(1),
        Ref(-1),
        Ref(-1),
        True,
        low,
        high,
        End,
        Name("lump"),
    ]);
    items.extend(prefix);
    items.extend([Ref(-1), Ref(2), Ref(0), True, low, high, End, Name("shell")]);
    items.extend(prefix);
    items.extend([
        Ref(-1),
        Ref(-1),
        Ref(3),
        Ref(-1),
        Ref(1),
        True,
        low,
        high,
        End,
        Name("face"),
    ]);
    items.extend(prefix);
    items.extend([
        Ref(-1),
        Ref(loop_ref),
        Ref(2),
        Ref(-1),
        Ref(surface_ref),
        False,
        False,
        True,
        low,
        high,
        False,
        End,
    ]);
    items.extend([SubName(surface), Name("surface")]);
    items.extend(prefix);
    items.extend([
        Position([0.0, 0.0, 0.0]),
        Vector([0.0, 0.0, 1.0]),
        Vector([1.0, 0.0, 0.0]),
        False,
        False,
        False,
        False,
        False,
        End,
    ]);
    items
}

pub(crate) fn parasolid_record(description: &str, user_fields: u32) -> Vec<u8> {
    let mut bytes = parasolid_prologue(description, "SCH_3401176_34101_13006");
    bytes.extend_from_slice(&231_u16.to_le_bytes());
    bytes.extend_from_slice(&user_fields.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
    bytes
}

/// A counted UTF-16 name behind the name marker.
pub(crate) fn name(text: &str) -> Vec<u8> {
    let mut out = crate::placement::NAME_MARKER.to_vec();
    out.push(u8::try_from(text.encode_utf16().count()).unwrap());
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

struct CfbEntry<'a> {
    name: String,
    data: Option<&'a [u8]>,
    children: Vec<usize>,
}

fn cfb_entries<'a>(streams: &[(&str, &'a [u8])]) -> Vec<CfbEntry<'a>> {
    let mut entries = vec![CfbEntry {
        name: "Root Entry".to_owned(),
        data: None,
        children: Vec::new(),
    }];
    for &(path, data) in streams {
        let mut parent = 0;
        for segment in path.split('/') {
            let known = entries[parent]
                .children
                .iter()
                .copied()
                .find(|&child| entries[child].name == segment);
            parent = known.unwrap_or_else(|| {
                let child = entries.len();
                entries.push(CfbEntry {
                    name: segment.to_owned(),
                    data: None,
                    children: Vec::new(),
                });
                entries[parent].children.push(child);
                child
            });
        }
        entries[parent].data = Some(data);
    }
    for at in 0..entries.len() {
        let mut children = std::mem::take(&mut entries[at].children);
        children.sort_by_key(|&child| {
            let name = &entries[child].name;
            (name.encode_utf16().count(), name.to_ascii_uppercase())
        });
        entries[at].children = children;
    }
    entries
}

/// A compound file of the scene class that holds `streams`, each named by its
/// `/`-separated path.
pub(crate) fn scene_cfb(streams: &[(&str, &[u8])]) -> Vec<u8> {
    cfb_with_class(
        [
            0x2b, 0xc5, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
        ],
        streams,
    )
}

/// A compound file of the drawing class (`0002c52c-...`) that holds `streams`,
/// each named by its `/`-separated path.
pub(crate) fn drawing_cfb(streams: &[(&str, &[u8])]) -> Vec<u8> {
    cfb_with_class(
        [
            0x2c, 0xc5, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46,
        ],
        streams,
    )
}

/// A compound file with an explicit 16-byte root CLSID and `streams`.
pub(crate) fn cfb_with_class(root_class: [u8; 16], streams: &[(&str, &[u8])]) -> Vec<u8> {
    const SECTOR: usize = 512;
    const MINI: usize = 64;
    const END_CHAIN: u32 = 0xffff_fffe;
    const FREE: u32 = 0xffff_ffff;
    let word = |value: usize| u32::try_from(value).unwrap();
    let chain = |table: &mut Vec<u32>, count: usize| {
        let first = table.len();
        table.extend((1..count).map(|step| word(first + step)));
        table.push(END_CHAIN);
        word(first)
    };
    let entries = cfb_entries(streams);

    let mut mini_table = Vec::new();
    let mut mini_stream = Vec::new();
    let mut starts = vec![END_CHAIN; entries.len()];
    for (start, entry) in starts.iter_mut().zip(&entries) {
        if let Some(data) = entry
            .data
            .filter(|data| !data.is_empty() && data.len() < 4096)
        {
            *start = chain(&mut mini_table, data.len().div_ceil(MINI));
            mini_stream.extend_from_slice(data);
            mini_stream.resize(mini_table.len() * MINI, 0);
        }
    }

    // Sector 0 holds the FAT; the directory follows it.
    let mut fat = vec![0xffff_fffd];
    let mut sectors = vec![0; SECTOR];
    let mut store = |fat: &mut Vec<u32>, data: &[u8], fill: u8| {
        if data.is_empty() {
            return END_CHAIN;
        }
        sectors.extend_from_slice(data);
        sectors.resize(sectors.len().next_multiple_of(SECTOR), fill);
        chain(fat, data.len().div_ceil(SECTOR))
    };
    let mut directory = vec![0; (entries.len() * 128).next_multiple_of(SECTOR)];
    let directory_start = store(&mut fat, &directory, 0);
    let mini_table: Vec<u8> = mini_table.into_iter().flat_map(u32::to_le_bytes).collect();
    let mini_table_start = store(&mut fat, &mini_table, 0xff);
    starts[0] = store(&mut fat, &mini_stream, 0);
    for (start, entry) in starts.iter_mut().zip(&entries) {
        if let Some(data) = entry.data.filter(|data| data.len() >= 4096) {
            *start = store(&mut fat, data, 0);
        }
    }
    assert!(fat.len() <= SECTOR / 4, "one FAT sector maps the file");
    fat.resize(SECTOR / 4, FREE);
    for (slot, next) in sectors.chunks_exact_mut(4).zip(fat) {
        slot.copy_from_slice(&next.to_le_bytes());
    }

    let mut siblings = vec![FREE; entries.len()];
    for entry in &entries {
        for pair in entry.children.windows(2) {
            siblings[pair[0]] = word(pair[1]);
        }
    }
    for (at, entry) in entries.iter().enumerate() {
        let (kind, start, size) = match (at, entry.data) {
            (0, _) => (5, starts[0], mini_stream.len()),
            (_, Some(data)) => (2, starts[at], data.len()),
            (_, None) => (1, 0, 0),
        };
        let child = entry.children.first().map_or(FREE, |&child| word(child));
        let size = u64::try_from(size).unwrap();
        directory_entry(&mut directory, at, &entry.name, kind, child, start, size);
        directory[at * 128 + 72..at * 128 + 76].copy_from_slice(&siblings[at].to_le_bytes());
    }
    directory[80..96].copy_from_slice(&root_class);
    sectors[SECTOR..SECTOR + directory.len()].copy_from_slice(&directory);

    let mut bytes = vec![0; SECTOR];
    bytes[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    for (offset, value) in [(24, 0x003e_u16), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (44, 1),
        (48, directory_start),
        (56, 4096),
        (60, mini_table_start),
        (64, word(mini_table.len().div_ceil(SECTOR))),
        (68, END_CHAIN),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[76..].fill(0xff);
    bytes[76..80].copy_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&sectors);
    bytes
}

/// The public scene `name` with the streams that hold its bodies, its
/// placements, and its shapes, after `edit` of the `Shape Data` payload.
pub(crate) fn scene_with_shape_data(name: &str, edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    use crate::container::{BREP_DATA, DOCUMENT_DATA, PUBLIC_ACCESS, SHAPE_CONTENTS, SHAPE_DATA};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let bytes = corpus(name);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let snapshot = crate::container::open(&ctx, root).unwrap();
    let open = |path: &str| {
        let entry = snapshot.stream(path).unwrap();
        snapshot.open_part(&ctx, entry).unwrap()
    };
    let mut shape_data = crate::frame::payload(&ctx, open(SHAPE_DATA))
        .unwrap()
        .payload
        .window()
        .to_vec();
    edit(&mut shape_data);
    let shape_data = framed(&shape_data);
    let mut streams: Vec<(&str, &[u8])> = [BREP_DATA, DOCUMENT_DATA, PUBLIC_ACCESS, SHAPE_CONTENTS]
        .map(|path| (path, open(path).window()))
        .to_vec();
    streams.push((SHAPE_DATA, &shape_data));
    scene_cfb(&streams)
}
