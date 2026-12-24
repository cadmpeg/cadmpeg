// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::compound::CompoundClassId;
use cadmpeg_test_support::bytes::{put_u16, put_u32};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};

use crate::SolidEdgeCodec;

const SECTOR: usize = 512;
const MINI_SECTOR: usize = 64;
const MINI_CUTOFF: usize = 4096;
const FAT_ENTRIES: usize = SECTOR / 4;
const END_OF_CHAIN: u32 = 0xffff_fffe;
const FAT_SECTOR: u32 = 0xffff_fffd;
const FREE: u32 = 0xffff_ffff;

/// A compound document node of [`document`].
struct Node {
    name: String,
    stream: Option<Vec<u8>>,
    parent: usize,
}

/// The sort key of a compound directory name: length, then upper case.
fn name_key(name: &str) -> (usize, String) {
    (name.encode_utf16().count(), name.to_uppercase())
}

fn chunks(len: usize, size: usize) -> usize {
    len.div_ceil(size)
}

/// The four sides of the square of side 10 mm at the sketch origin.
pub(crate) fn square() -> Vec<Member2d> {
    vec![
        Member2d::Line([0.0, 0.0, 0.01, 0.0]),
        Member2d::Line([0.01, 0.0, 0.01, 0.01]),
        Member2d::Line([0.01, 0.01, 0.0, 0.01]),
        Member2d::Line([0.0, 0.01, 0.0, 0.0]),
    ]
}

/// The one target that `selection` picks.
#[track_caller]
pub(crate) fn picked_sketch(selection: &OrderedSelection) -> PickTarget {
    let Picks::Named(members) = &selection.picks else {
        panic!("expected a named selection");
    };
    let [pick] = members.as_slice() else {
        panic!("expected one pick");
    };
    pick.target.clone()
}

/// Decodes the Solid Edge document `bytes`.
pub(crate) fn decode(bytes: Vec<u8>) -> DecodeResult {
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the document decodes")
}

/// A compound document with a Solid Edge directory signature and the streams
/// `streams`, each named by its path (`PSMspacemap/0x00000000` puts a stream
/// in a storage). A stream under 4096 bytes lives in the mini stream, so its
/// length is exact.
pub(crate) fn document(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    document_with_root(
        PART,
        &[("PSMroots", Vec::new()), ("JSitesList", Vec::new())],
        streams,
    )
}

/// As [`document`], with the root class `class` and the root streams `root`
/// in place of the two that identify an ordinary document.
pub(crate) fn document_with_root(
    class: CompoundClassId,
    root: &[(&str, Vec<u8>)],
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut nodes = vec![Node {
        name: "Root Entry".into(),
        stream: None,
        parent: 0,
    }];
    for (name, data) in root {
        nodes.push(Node {
            name: (*name).into(),
            stream: Some(data.clone()),
            parent: 0,
        });
    }
    for (path, data) in streams {
        let mut parent = 0;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                parent = match nodes.iter().position(|node| {
                    node.parent == parent && node.name == part && node.stream.is_none()
                }) {
                    Some(found) => found,
                    None => {
                        nodes.push(Node {
                            name: part.into(),
                            stream: None,
                            parent,
                        });
                        nodes.len() - 1
                    }
                };
            } else {
                nodes.push(Node {
                    name: part.into(),
                    stream: Some(data.clone()),
                    parent,
                });
            }
        }
    }

    // Sector plan: directory, mini FAT, mini stream, regular streams, FAT.
    let directory_sectors = chunks(nodes.len(), 4);
    let mut mini = Vec::new();
    let mut mini_start = vec![END_OF_CHAIN; nodes.len()];
    let mut regular_start = vec![END_OF_CHAIN; nodes.len()];
    let mut regular = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let Some(data) = &node.stream else { continue };
        if data.is_empty() {
            continue;
        }
        if data.len() < MINI_CUTOFF {
            mini_start[index] = u32::try_from(mini.len() / MINI_SECTOR).unwrap();
            mini.extend_from_slice(data);
            mini.resize(chunks(mini.len(), MINI_SECTOR) * MINI_SECTOR, 0);
        } else {
            regular_start[index] = u32::try_from(regular.len() / SECTOR).unwrap();
            regular.extend_from_slice(data);
            regular.resize(chunks(regular.len(), SECTOR) * SECTOR, 0);
        }
    }
    let mini_sectors = mini.len() / MINI_SECTOR;
    let mini_fat_sectors = chunks(mini_sectors * 4, SECTOR);
    let mini_stream_sectors = chunks(mini.len(), SECTOR);
    let regular_sectors = regular.len() / SECTOR;
    let base = directory_sectors + mini_fat_sectors + mini_stream_sectors + regular_sectors;
    let mut fat_sectors = 1;
    while base + fat_sectors > fat_sectors * FAT_ENTRIES {
        fat_sectors += 1;
    }
    assert!(fat_sectors <= 109);
    let total = base + fat_sectors;
    let mini_fat_at = directory_sectors;
    let mini_stream_at = mini_fat_at + mini_fat_sectors;
    let regular_at = mini_stream_at + mini_stream_sectors;
    let fat_at = regular_at + regular_sectors;

    let mut fat = vec![FREE; fat_sectors * FAT_ENTRIES];
    let chain = |table: &mut [u32], first: usize, count: usize| {
        for (offset, entry) in table[first..first + count].iter_mut().enumerate() {
            *entry = if offset + 1 == count {
                END_OF_CHAIN
            } else {
                u32::try_from(first + offset + 1).unwrap()
            };
        }
    };
    chain(&mut fat, 0, directory_sectors);
    chain(&mut fat, mini_fat_at, mini_fat_sectors);
    chain(&mut fat, mini_stream_at, mini_stream_sectors);
    for (index, node) in nodes.iter().enumerate() {
        if let Some(data) = node
            .stream
            .as_ref()
            .filter(|data| data.len() >= MINI_CUTOFF)
        {
            chain(
                &mut fat,
                regular_at + usize::try_from(regular_start[index]).unwrap(),
                chunks(data.len(), SECTOR),
            );
        }
    }
    fat[fat_at..total].fill(FAT_SECTOR);
    let mut mini_fat = vec![FREE; mini_fat_sectors * FAT_ENTRIES];
    for (index, node) in nodes.iter().enumerate() {
        if let Some(data) = node
            .stream
            .as_ref()
            .filter(|data| (1..MINI_CUTOFF).contains(&data.len()))
        {
            let first = usize::try_from(mini_start[index]).unwrap();
            let count = chunks(data.len(), MINI_SECTOR);
            chain(&mut mini_fat, first, count);
        }
    }

    // Directory entries; every sibling run is a sorted right-linked chain of
    // black nodes.
    let mut directory = vec![0_u8; directory_sectors * SECTOR];
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    for (index, node) in nodes.iter().enumerate() {
        let entry = &mut directory[index * 128..(index + 1) * 128];
        for (unit_at, unit) in node.name.encode_utf16().enumerate() {
            put_u16(entry, unit_at * 2, unit);
        }
        put_u16(
            entry,
            64,
            u16::try_from((node.name.encode_utf16().count() + 1) * 2).unwrap(),
        );
        entry[67] = 1;
        let mut siblings: Vec<usize> = (1..nodes.len())
            .filter(|&other| nodes[other].parent == index && other != index)
            .collect();
        siblings.sort_by_key(|&other| name_key(&nodes[other].name));
        if index == 0 {
            entry[66] = 5;
            entry[80..96].copy_from_slice(&class.to_bytes());
            put_u32(
                entry,
                116,
                if mini.is_empty() {
                    END_OF_CHAIN
                } else {
                    u32::try_from(mini_stream_at).unwrap()
                },
            );
            entry[120..128].copy_from_slice(&u64::try_from(mini.len()).unwrap().to_le_bytes());
        } else if let Some(data) = &node.stream {
            entry[66] = 2;
            let start = if data.is_empty() {
                END_OF_CHAIN
            } else if data.len() < MINI_CUTOFF {
                mini_start[index]
            } else {
                u32::try_from(regular_at).unwrap() + regular_start[index]
            };
            put_u32(entry, 116, start);
            entry[120..128].copy_from_slice(&u64::try_from(data.len()).unwrap().to_le_bytes());
        } else {
            entry[66] = 1;
        }
        if let Some(&first) = siblings.first() {
            put_u32(entry, 76, u32::try_from(first).unwrap());
        }
    }
    for index in 0..nodes.len() {
        let mut siblings: Vec<usize> = (1..nodes.len())
            .filter(|&other| nodes[other].parent == index && other != index)
            .collect();
        siblings.sort_by_key(|&other| name_key(&nodes[other].name));
        for pair in siblings.windows(2) {
            put_u32(
                &mut directory,
                pair[0] * 128 + 72,
                u32::try_from(pair[1]).unwrap(),
            );
        }
    }

    let mut file = vec![0_u8; SECTOR];
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, u32::try_from(fat_sectors).unwrap());
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, u32::try_from(MINI_CUTOFF).unwrap());
    put_u32(
        &mut file,
        60,
        if mini_fat_sectors == 0 {
            END_OF_CHAIN
        } else {
            u32::try_from(mini_fat_at).unwrap()
        },
    );
    put_u32(&mut file, 64, u32::try_from(mini_fat_sectors).unwrap());
    put_u32(&mut file, 68, END_OF_CHAIN);
    for index in 0..109 {
        let value = if index < fat_sectors {
            u32::try_from(fat_at + index).unwrap()
        } else {
            FREE
        };
        put_u32(&mut file, 76 + index * 4, value);
    }
    file.extend_from_slice(&directory);
    for entry in &mini_fat {
        file.extend_from_slice(&entry.to_le_bytes());
    }
    let mut padded = mini.clone();
    padded.resize(mini_stream_sectors * SECTOR, 0);
    file.extend_from_slice(&padded);
    file.extend_from_slice(&regular);
    for entry in &fat {
        file.extend_from_slice(&entry.to_le_bytes());
    }
    assert_eq!(file.len(), (total + 1) * SECTOR);
    file
}

/// One object of a synthetic PSM cluster.
pub(crate) struct Object {
    pub(crate) id: u32,
    pub(crate) form: u16,
    pub(crate) flags: u16,
    /// The bytes after the 8-byte frame.
    pub(crate) body: Vec<u8>,
}

/// The form of an [`Object`] that the document deleted: the space map lists
/// its serial as free and the cluster does not hold it.
const DELETED_FORM: u16 = u16::MAX;

/// The cluster stream and the space-map stream of `objects`, in order.
pub(crate) fn cluster_and_map(objects: &[Object]) -> (Vec<u8>, Vec<u8>) {
    let (deleted, objects): (Vec<&Object>, Vec<&Object>) = objects
        .iter()
        .partition(|object| object.form == DELETED_FORM);
    let count = u32::try_from(objects.len()).unwrap();
    let mut cluster = Vec::new();
    cluster.extend_from_slice(&0x6C90_F544_u32.to_le_bytes());
    cluster.extend_from_slice(&count.to_le_bytes());
    let mut map = b"sseg".to_vec();
    map.extend_from_slice(&u16::try_from(objects.len()).unwrap().to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&u16::try_from(objects.len() + 1).unwrap().to_le_bytes());
    map.extend_from_slice(&u16::try_from(deleted.len()).unwrap().to_le_bytes());
    for object in deleted {
        map.extend_from_slice(&u16::try_from(object.id & 0x1FFF).unwrap().to_le_bytes());
    }
    for object in objects {
        let offset = u32::try_from(cluster.len()).unwrap();
        cluster.extend_from_slice(&0x5151_u16.to_le_bytes());
        cluster.extend_from_slice(&object.form.to_le_bytes());
        cluster.extend_from_slice(&object.id.to_le_bytes());
        cluster.extend_from_slice(&object.body);
        map.extend_from_slice(&16_u16.to_le_bytes());
        map.extend_from_slice(&offset.to_le_bytes());
        map.extend_from_slice(&object.id.to_le_bytes());
        map.extend_from_slice(&(object.form << 6).to_le_bytes());
        map.extend_from_slice(&0_u16.to_le_bytes());
        map.extend_from_slice(&0_u16.to_le_bytes());
        map.extend_from_slice(&object.flags.to_le_bytes());
    }
    (cluster, map)
}

fn section_header(count: usize) -> Vec<u8> {
    let count = u16::try_from(count).unwrap();
    let mut header = b"ePyT".to_vec();
    header.resize(20, 0);
    header[10..12].copy_from_slice(&count.to_le_bytes());
    header[14..16].copy_from_slice(&count.to_le_bytes());
    header
}

/// A type table whose named declarations are `names` in order and whose
/// compact records carry the values `links`.
pub(crate) fn type_table(names: &[&str], links: &[u16]) -> Vec<u8> {
    type_table_with_declaration_words(names, links, &vec![0xffff; names.len()])
}

pub(crate) fn type_table_with_declaration_words(
    names: &[&str],
    links: &[u16],
    words: &[u16],
) -> Vec<u8> {
    assert_eq!(names.len(), words.len());
    let mut table = section_header(names.len());
    for (index, name) in names.iter().enumerate() {
        table.extend_from_slice(&[u8::try_from(index).unwrap() ^ 0xa5; 16]);
        table.extend_from_slice(&u32::try_from(index).unwrap().to_le_bytes());
        table.extend_from_slice(&1_u16.to_le_bytes());
        table.extend_from_slice(&words[index].to_le_bytes());
        table.extend_from_slice(&7_u32.to_le_bytes());
        table.extend_from_slice(&u16::try_from(name.len() + 1).unwrap().to_le_bytes());
        table.extend_from_slice(name.as_bytes());
        table.push(0);
        table.extend_from_slice(&2_u16.to_le_bytes());
        table.extend_from_slice(b"x\0");
    }
    table.extend_from_slice(&section_header(links.len()));
    for link in links {
        let mut record = [0_u8; 26];
        record[18..20].copy_from_slice(&link.to_le_bytes());
        table.extend_from_slice(&record);
    }
    table
}

/// One feature of [`feature_document`].
pub(crate) enum Feature<'a> {
    /// A `CLSID_JMPart` with this function name.
    Part(&'a str),
    PartCopy {
        plane: bool,
        valid_source: bool,
        linked: bool,
        suppressed: bool,
        /// Declare the source and site classes under their older names.
        older_classes: bool,
    },
    /// A `CLSID_JMPart` with this function name and state word.
    PartState(&'a str, u32),
    /// A `CLSID_JMGroup` whose object ends before its suppressed state.
    Group,
    /// A `CLSID_JMGroup` with this `u32` suppressed state.
    GroupState(u32),
    /// A `CLSID_JMFeatureGroup` that lists these member object identifiers.
    Folder(&'a [u32]),
    /// A `CLSID_JMFeatureGroup` whose pairs carry the marker 2.
    FolderBadMarker(&'a [u32]),
    /// An object of this other class.
    Other(&'a str),
}

/// A document whose cluster 0 holds the three base planes, the given
/// features and a navigator that lists them in order. Every object's form is
/// its declaration index, since the compact table is empty.
pub(crate) fn feature_document(features: &[Feature<'_>]) -> Vec<u8> {
    feature_document_last(features, None)
}

/// As [`feature_document`], with the navigator's last-feature identifier
/// `last` when given.
pub(crate) fn feature_document_last(features: &[Feature<'_>], last: Option<u32>) -> Vec<u8> {
    feature_document_named(features, last, &[])
}

/// As [`feature_document_last`], with a `PartsLiteData` stream of `names`
/// when it is not empty.
pub(crate) fn feature_document_named(
    features: &[Feature<'_>],
    last: Option<u32>,
    names: &[(u32, &str)],
) -> Vec<u8> {
    feature_document_streams(features, last, names, &[])
}

pub(crate) fn feature_document_streams(
    features: &[Feature<'_>],
    last: Option<u32>,
    names: &[(u32, &str)],
    extra: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut classes = vec![
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "CLSID_JMPartOwner",
        "FeatureNavigatorObject",
        "CLSID_JMFeatureGroup",
    ];
    let mut objects = Vec::new();
    for id in 1..=3 {
        objects.push(Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
    }
    let mut listed = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        let id = 10 + u32::try_from(index).unwrap();
        listed.push(id);
        let (form, body) = match feature {
            Feature::Part(function) => (1, part_body(function)),
            Feature::PartCopy {
                plane,
                valid_source,
                linked,
                suppressed,
                older_classes,
            } => {
                let mut body = part_body_state("JMPartCopyFunction", u32::from(*suppressed) * 0x10);
                let end = body.len();
                body.resize(end + crate::layout::part_copy::SECOND_SOURCE + 4, 0);
                let source_id = 1000 + id * 10;
                classes.push(match (*valid_source, *older_classes) {
                    (true, false) => "CLSID_JMPartReference",
                    (true, true) => "JMPartReference Object",
                    (false, _) => "OtherObject",
                });
                objects.push(Object {
                    id: source_id,
                    form: u16::try_from(classes.len() - 1).unwrap(),
                    flags: 0,
                    body: vec![0; 16],
                });
                for offset in [
                    crate::layout::part_copy::SOURCE,
                    crate::layout::part_copy::SECOND_SOURCE,
                ] {
                    body[end + offset..end + offset + 4].copy_from_slice(&source_id.to_le_bytes());
                }
                if *linked {
                    let source = objects.last_mut().unwrap();
                    source.body.resize(24, 0);
                    source.body[20..24].copy_from_slice(&4000_u32.to_le_bytes());
                    classes.push(if *older_classes {
                        "JSite"
                    } else {
                        "CLSID_JSite"
                    });
                    objects.push(Object {
                        id: 4000,
                        form: u16::try_from(classes.len() - 1).unwrap(),
                        flags: 0,
                        body: vec![0; 4],
                    });
                }
                classes.push("Double Value Object");
                let form = u16::try_from(classes.len() - 1).unwrap();
                for (index, offset) in [
                    crate::layout::part_copy::DOUBLE_1,
                    crate::layout::part_copy::DOUBLE_2,
                    crate::layout::part_copy::DOUBLE_3,
                    crate::layout::part_copy::DOUBLE_4,
                ]
                .into_iter()
                .enumerate()
                {
                    let value_id = source_id + 1 + u32::try_from(index).unwrap();
                    objects.push(Object {
                        id: value_id,
                        form,
                        flags: 0,
                        body: 1.0_f64.to_le_bytes().to_vec(),
                    });
                    body[end + offset..end + offset + 4].copy_from_slice(&value_id.to_le_bytes());
                }
                if *plane {
                    let at = end + crate::layout::part_copy::OPTIONAL_PLANE;
                    body[at..at + 4].copy_from_slice(&1_u32.to_le_bytes());
                }
                (1, body)
            }

            Feature::PartState(function, state) => (1, part_body_state(function, *state)),
            Feature::Group => (2, vec![0; 4]),
            Feature::GroupState(state) => (2, [1_u32.to_le_bytes(), state.to_le_bytes()].concat()),
            Feature::Folder(members) => (5, folder_body(members, 1)),
            Feature::FolderBadMarker(members) => (5, folder_body(members, 2)),
            Feature::Other(class) => {
                classes.push(class);
                (u16::try_from(classes.len() - 1).unwrap(), vec![0; 8])
            }
        };
        objects.push(Object {
            id,
            form,
            flags: 0,
            body,
        });
    }
    objects.push(Object {
        id: 7,
        form: 3,
        flags: 0,
        body: vec![0; 8],
    });
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body_last(
            [1, 2, 3],
            &listed,
            last.unwrap_or(listed.last().copied().unwrap_or(0)),
        ),
    });
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut streams = vec![
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ];
    if features
        .iter()
        .any(|f| matches!(f, Feature::PartCopy { linked: true, .. }))
        && !extra.iter().any(|(name, _)| *name == "JSite4000/\u{1}Ole")
    {
        streams.push((
            "JSite4000/\u{1}Ole",
            assembly::link_stream(["source.par", "source.par"], [None, None]),
        ));
    }
    if !names.is_empty() {
        let mut data = names_stream(names);
        for (_, bytes) in extra.iter().filter(|(name, _)| *name == "PartsLiteData") {
            data.extend_from_slice(bytes);
        }
        streams.push(("PartsLiteData", data));
    }
    streams.extend(
        extra
            .iter()
            .filter(|(name, _)| names.is_empty() || *name != "PartsLiteData")
            .cloned(),
    );
    document(&streams)
}

/// A member of a synthetic profile.
#[derive(Clone, Copy)]
pub(crate) enum Member2d {
    /// A line from (x0, y0) to (x1, y1).
    Line([f64; 4]),
    /// A line with its own object identifier.
    KeyedLine(u32, [f64; 4]),
    /// A circle by centre x, y and radius.
    Circle([f64; 3]),
    /// An arc by centre x, y, radius, start angle and end angle.
    Arc([f64; 5]),
    /// An arc with its direction byte.
    DirectedArc([f64; 5], u8),
    /// An elliptical arc by centre x, y, axis vector x, y, ratio, start angle
    /// and end angle, with its direction byte.
    EllipticalArc([f64; 7], u8),
    /// A keypoint.
    Keypoint,
    /// A constraint.
    Constraint,
    /// The identifier `0xFFFFFFFF`, which names no object.
    None,
    /// A member whose object the document deleted.
    Deleted,
    /// The identifier of the member at this earlier index, listed again.
    Repeat(usize),
    /// The identifier of a member object that another profile group stores.
    Shared(u32),
    /// A hole position by x and y.
    Hole([f64; 2]),
    /// A spline by its poles and its knots with their multiplicities.
    Spline(&'static [[f64; 2]], &'static [(u32, f64)]),
}

/// The body bytes of a `CLSID_JProfileSet` object (§5.1) listing `first` and
/// `second`, with an optional `u32 0` before the trailing list marker.
pub(crate) fn profile_set_body(first: &[u32], second: &[u32], with_zero: bool) -> Vec<u8> {
    const TRAILER: [u8; 20] = [
        0x01, 0x00, 0x00, 0x00, 0x40, 0x11, 0x7d, 0xba, 0x44, 0x76, 0x1b, 0x10, 0xac, 0x07, 0x08,
        0x00, 0x36, 0x01, 0xb1, 0x4e,
    ];
    let mut body = Vec::new();
    body.push(crate::layout::profile_set::MARKER_VALUE);
    body.extend_from_slice(&crate::layout::profile_set::CLASS_VALUE);
    body.extend_from_slice(&u32::try_from(first.len()).unwrap().to_le_bytes());
    for id in first {
        body.extend_from_slice(&id.to_le_bytes());
    }
    body.extend_from_slice(&u32::try_from(second.len()).unwrap().to_le_bytes());
    for id in second {
        body.extend_from_slice(&id.to_le_bytes());
    }
    if with_zero {
        body.extend_from_slice(&0_u32.to_le_bytes());
    }
    body.extend_from_slice(&TRAILER);
    body
}

/// The cluster objects of a profile group `set`, `set + 1`, `set + 2`, with the
/// member objects `first_member`, `first_member + 1`, ... Forms are declaration
/// indices of [`SKETCH_CLASSES`].
pub(crate) fn profile_group(
    set: u32,
    frame: &ProfileFrame,
    plane: u32,
    first_member: u32,
    members: &[Member2d],
) -> Vec<Object> {
    let mut objects = vec![
        Object {
            id: set,
            form: 5,
            flags: 0,
            body: profile_set_body(&[set + 1], &[], true),
        },
        Object {
            id: set + 1,
            form: 6,
            flags: 0,
            body: profile_body(frame, set + 2, plane),
        },
    ];
    let mut ids = Vec::new();
    let mut stored = Vec::new();
    for (index, member) in members.iter().enumerate() {
        if matches!(member, Member2d::None) {
            ids.push(u32::MAX);
            continue;
        }
        if let Member2d::Repeat(earlier) = member {
            ids.push(ids[*earlier]);
            continue;
        }
        if let Member2d::Shared(id) = member {
            ids.push(*id);
            continue;
        }
        let id = match member {
            Member2d::KeyedLine(id, _) => *id,
            _ => first_member + u32::try_from(index).unwrap(),
        };
        ids.push(id);
        let (form, body) = match member {
            Member2d::None | Member2d::Repeat(_) | Member2d::Shared(_) => {
                panic!("handled above")
            }
            Member2d::Line(values) | Member2d::KeyedLine(_, values) => {
                (8, curve_body(&values[..], 42))
            }
            Member2d::Circle(values) => (9, curve_body(&values[..3], 34)),
            Member2d::Arc(values) => (10, arc_body(values, 1)),
            Member2d::DirectedArc(values, direction) => (10, arc_body(values, *direction)),
            Member2d::EllipticalArc(values, direction) => {
                (18, elliptical_arc_body(values, *direction))
            }
            Member2d::Keypoint => (11, vec![0; 8]),
            Member2d::Deleted => (DELETED_FORM, Vec::new()),
            Member2d::Constraint => (12, vec![0; 8]),
            Member2d::Hole(values) => {
                let mut bytes = vec![0_u8; 24 - 8];
                put_reals(&mut bytes, 8, &values[..]);
                (17, bytes)
            }
            Member2d::Spline(poles, knots) => (14, spline_body(poles, knots)),
        };
        stored.push(Object {
            id,
            form,
            flags: 0,
            body,
        });
    }
    let mut list_body = profile_2d_body(&ids);
    list_body.extend(second_member_table(&ids, 1));
    objects.push(Object {
        id: set + 2,
        form: 7,
        flags: 0,
        body: list_body,
    });
    objects.extend(stored);
    objects
}

/// A line or circle body: `values` at object offset 10, `size` bytes in all.
fn curve_body(values: &[f64], size: usize) -> Vec<u8> {
    let mut body = vec![0_u8; size - 8];
    put_reals(&mut body, 10, values);
    body
}

fn spline_body(poles: &[[f64; 2]], knots: &[(u32, f64)]) -> Vec<u8> {
    use crate::layout::{bsp_curve_2d, object_frame};

    let mut body = vec![0_u8; bsp_curve_2d::POLE_COUNT - object_frame::LEN];
    body.extend_from_slice(&u32::try_from(poles.len()).unwrap().to_le_bytes());
    body.resize(bsp_curve_2d::FIRST_POLE_X - object_frame::LEN, 0);
    for value in poles.iter().flatten() {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.push(0);
    body.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_le_bytes());
    for (multiplicity, _) in knots {
        body.extend_from_slice(&multiplicity.to_le_bytes());
    }
    for (_, value) in knots {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body
}

fn arc_body(values: &[f64; 5], direction: u8) -> Vec<u8> {
    let mut body = vec![0_u8; 51 - 8];
    put_reals(&mut body, 10, &values[..3]);
    body[34 - 8] = direction;
    put_reals(&mut body, 35, &values[3..]);
    body
}

fn elliptical_arc_body(values: &[f64; 7], direction: u8) -> Vec<u8> {
    let mut body = vec![0_u8; 71 - 8];
    put_reals(&mut body, 10, &values[..5]);
    body[50 - 8] = direction;
    put_reals(&mut body, 51, &values[5..]);
    body
}

/// The class names of [`sketch_document`], by form.
pub(crate) const SKETCH_CLASSES: [&str; 15] = [
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMGroup",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "CLSID_JConstraint2d",
    "CLSID_JPatternProfile",
    "CLSID_JBspCurve2d",
];

/// A document with one base-plane triple, one feature of `function` whose
/// function block names the object `named` as its profile, and the profile
/// groups `groups`. The feature is object 10 and the navigator lists it.
pub(crate) fn sketch_document(
    function: &str,
    after: usize,
    named: u32,
    groups: Vec<Vec<Object>>,
) -> Vec<u8> {
    sketch_document_with_classes(function, after, named, groups, &SKETCH_CLASSES)
}

/// [`sketch_document`] whose type table names its forms `classes`.
pub(crate) fn sketch_document_with_classes(
    function: &str,
    after: usize,
    named: u32,
    groups: Vec<Vec<Object>>,
    classes: &[&str],
) -> Vec<u8> {
    feature_with_groups(
        part_body_with_profile(function, after, named),
        groups.into_iter().flatten().collect(),
        classes,
    )
}

/// A document with one base-plane triple, the feature object 10 with body
/// `body`, the objects `extra` and a navigator that lists the feature.
pub(crate) fn feature_with_groups(body: Vec<u8>, extra: Vec<Object>, classes: &[&str]) -> Vec<u8> {
    feature_with_streams(body, extra, classes, &[])
}

/// [`feature_with_groups`] with the streams `streams` beside the cluster.
fn feature_with_streams(
    body: Vec<u8>,
    extra: Vec<Object>,
    classes: &[&str],
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut objects = Vec::new();
    for id in 1..=3 {
        objects.push(Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
    }
    objects.push(Object {
        id: 10,
        form: 1,
        flags: 0,
        body,
    });
    objects.push(Object {
        id: 7,
        form: 3,
        flags: 0,
        body: vec![0; 8],
    });
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body([1, 2, 3], &[10]),
    });
    objects.push(Object {
        id: 300,
        form: 13,
        flags: 0,
        body: vec![0; 8],
    });
    objects.extend(extra);
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut all = vec![
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(classes, &[])),
    ];
    all.extend(streams.iter().cloned());
    document(&all)
}

/// The class names of [`extent_document`], by form.
pub(crate) const EXTENT_CLASSES: [&str; 20] = [
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMGroup",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "CLSID_JConstraint2d",
    "CLSID_JPatternProfile",
    "Double Value Object",
    "CLSID_JDim",
    "CLSID_JMRefAxis",
    "CLSID_JMKeyPointExtent",
    "CLSID_JMTopologyProxy",
    "CLSID_JExtRefObject",
];

/// An object a feature's parameter slot names.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    /// A key-point extent that names a vertex proxy with a model point in metres.
    KeyPoint([f64; 3]),
    /// An external reference with an optional stored vertex point.
    ExternalKeyPoint(Option<[f64; 3]>),
    /// The slot holds `0`.
    Empty,
    /// A `Double Value Object` with this value.
    Double(f64),
    /// A `CLSID_JDim` with this value, in the layout with `p` = 148.
    Dim(f64),
    /// A `CLSID_JDim` with this value, in the layout with `p` = 144.
    DimCompact(f64),
    DimPrefix {
        target_offset: usize,
        value: f64,
    },
    /// A `CLSID_JDim` of `length` bytes with its target at `target` and the
    /// repeated target at `repeat`.
    DimLegacy {
        length: usize,
        target: usize,
        repeat: usize,
        value: f64,
    },
    /// A `CLSID_JDim` whose repeated target differs from its target.
    DimBroken(f64),
    /// A `CLSID_JMRefAxis` through `point` along `direction`.
    Axis {
        point: [f64; 3],
        direction: [f64; 3],
    },
}

/// The four parameter slots of a feature (§6.1).
#[derive(Clone, Copy)]
pub(crate) struct Slots {
    pub(crate) kind: Slot,
    pub(crate) side: Slot,
    /// The depth or the axis.
    pub(crate) third: Slot,
    pub(crate) angle: Slot,
}

/// The first identifier of the slot objects of [`extent_document`].
const SLOT_OBJECT: u32 = 400;
/// The profile set of [`extent_document`].
pub(crate) const EXTENT_SET: u32 = 100;

/// The bytes after the frame of a `CLSID_JDim` with `p`, the target and its
/// repeat, and the value (§7.1).
fn dim_body(p: usize, target: u32, repeat: u32, value: f64) -> Vec<u8> {
    let mut body = vec![0_u8; p + 62 - 8];
    put_words(&mut body, p - 4, &[1, target]);
    put_words(&mut body, p + 50, &[repeat]);
    put_reals(&mut body, p + 54, &[value]);
    body
}

pub(crate) fn slot_object(id: u32, slot: Slot) -> Option<Object> {
    let (form, body) = match slot {
        Slot::KeyPoint(_) | Slot::ExternalKeyPoint(_) => {
            let mut body = vec![0_u8; 360 - 8];
            put_words(&mut body, 200, &[id + 1000]);
            (17, body)
        }
        Slot::Empty => return None,
        Slot::Double(value) => (14, value.to_le_bytes().to_vec()),
        Slot::Dim(value) => (15, dim_body(148, 7, 7, value)),
        Slot::DimCompact(value) => (15, dim_body(144, 7, 7, value)),
        Slot::DimPrefix {
            target_offset,
            value,
        } => (15, dim_body(target_offset, 7, 7, value)),
        Slot::DimLegacy {
            length,
            target,
            repeat,
            value,
        } => {
            let mut body = vec![0_u8; length - 8];
            put_words(&mut body, target - 4, &[1, 7]);
            put_words(&mut body, repeat, &[7]);
            put_reals(&mut body, repeat + 4, &[value]);
            (15, body)
        }
        Slot::DimBroken(value) => (15, dim_body(148, 7, 8, value)),
        Slot::Axis { point, direction } => {
            let mut body = vec![0_u8; 61 - 8];
            body[12 - 8] = 3;
            put_reals(&mut body, 13, &point);
            put_reals(&mut body, 37, &direction);
            (16, body)
        }
    };
    Some(Object {
        id,
        form,
        flags: 0,
        body,
    })
}

/// [`extent_document`] of an extent between two planes, each a point in
/// metres and a normal.
pub(crate) fn limit_plane_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    planes: [([f64; 3], [f64; 3]); 2],
) -> Vec<u8> {
    limit_extent_document(function, frame, members, planes, EndLimits::PLANE, 1)
}

/// The side and the end operands of [`limit_extent_document`]. `face` holds the
/// end-face topology proxy object, frame included.
#[derive(Clone, Copy)]
pub(crate) struct EndLimits<'a> {
    /// The side value, or `None` for an empty side slot.
    pub(crate) side: Option<f64>,
    pub(crate) plane: bool,
    pub(crate) face: Option<&'a [u8]>,
}

/// A topology proxy object of `entity_kind`, frame included. It states the body
/// identifier `key`, the geometry record count `count`, and the concatenated
/// `records`, each a geometry class identifier and its record (§7.6).
pub(crate) fn topology_proxy(entity_kind: u8, key: u32, count: u32, records: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 34];
    bytes[16] = 0xc8;
    bytes[17] = entity_kind;
    bytes[21..25].copy_from_slice(&key.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    bytes.extend([0_u8; 5]);
    bytes.extend(records);
    bytes
}

/// A planar (`14`) or cylindrical (`23`) face record with its geometry class
/// identifier. Its point is `origin` in metres, its axis is +Z and its radius
/// vector is `radius` along +X.
pub(crate) fn face_record(kind: u8, origin: [f64; 3], radius: f64) -> Vec<u8> {
    let class: [u8; 6] = if kind == 14 {
        [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a]
    } else {
        [0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a]
    };
    let mut bytes = class.to_vec();
    bytes.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    bytes.push(kind);
    for value in origin
        .into_iter()
        .chain([0.0, 0.0, 1.0])
        .chain([radius, 0.0, 0.0])
    {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

impl EndLimits<'_> {
    pub(crate) const PLANE: Self = Self {
        side: Some(2.0),
        plane: true,
        face: None,
    };
}

pub(crate) fn limit_extent_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    planes: [([f64; 3], [f64; 3]); 2],
    limits: EndLimits<'_>,
    count: usize,
) -> Vec<u8> {
    let mut body = part_body_with_profile(function, 72, EXTENT_SET + 1);
    let base = body.len() - 72 - 4;
    let end = base + 20 * (count - 1);
    body.resize(end + 304, 0);
    let mut extra = Vec::new();
    for index in 0..count {
        let set = EXTENT_SET + u32::try_from(index).unwrap() * 1000;
        let at = base + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
        extra.extend(profile_group(set, frame, 1, set + 100, members));
    }
    let mut classes = EXTENT_CLASSES.to_vec();
    number_profile_classes(&mut extra, &mut classes);
    for (after, id, value) in [
        (100, SLOT_OBJECT, Some(15.0)),
        (128, SLOT_OBJECT + 3, limits.side),
    ] {
        let Some(value) = value else { continue };
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        extra.extend(slot_object(id, Slot::Double(value)));
    }
    for (id, after, (point, normal)) in [
        (SLOT_OBJECT + 1, 268, planes[0]),
        (SLOT_OBJECT + 2, 296, planes[1]),
    ] {
        if after == 296 && !limits.plane {
            continue;
        }
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
        let mut plane = vec![0_u8; 61 - 8];
        put_reals(&mut plane, 13, &point);
        put_reals(&mut plane, 37, &normal);
        extra.push(Object {
            id,
            form: 0,
            flags: 0,
            body: plane,
        });
    }
    if let Some(face) = limits.face {
        let id = SLOT_OBJECT + 4;
        body[end + 240..end + 244].copy_from_slice(&id.to_le_bytes());
        extra.push(Object {
            id,
            form: 18,
            flags: 0,
            body: face.get(8..).unwrap_or_default().to_vec(),
        });
    }
    feature_with_groups(body, extra, &classes)
}

/// A document with one feature of `function` whose profile is a group of
/// `members` on `frame` and whose slots hold `slots`. The feature is object
/// 10.
pub(crate) fn extent_document(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
) -> Vec<u8> {
    extent_document_with_streams(function, frame, members, slots, &[])
}

/// [`extent_document`] with the streams `streams` beside the cluster.
pub(crate) fn extent_document_with_streams(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    extent_document_with_profile_side(function, frame, 200, members, slots, Slot::Empty, streams)
}

/// Adds to `classes` the classes that a profile group numbers by another class
/// list than [`EXTENT_CLASSES`], and renumbers their `objects`.
fn number_profile_classes(objects: &mut [Object], classes: &mut Vec<&str>) {
    for (code, class) in [
        (14, "CLSID_JBspCurve2d"),
        (17, "CLSID_JHole2d"),
        (18, "Elliptical Arc Object"),
    ] {
        let index = classes.len();
        let mut used = false;
        for object in objects.iter_mut().filter(|object| object.form == code) {
            object.form = index.try_into().unwrap();
            used = true;
        }
        if used {
            classes.push(class);
        }
    }
}

/// How [`extent_document_in_form`] stores its profile and its classes.
struct ExtentForm<'a> {
    first_member: u32,
    profile_side: Slot,
    classes: &'a [&'a str],
    profile: legacy::ProfileForm,
}

pub(crate) fn extent_document_with_profile_side(
    function: &str,
    frame: &ProfileFrame,
    first_member: u32,
    members: &[Member2d],
    slots: Slots,
    profile_side: Slot,
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let form = ExtentForm {
        first_member,
        profile_side,
        classes: &EXTENT_CLASSES,
        profile: legacy::ProfileForm::Current,
    };
    extent_document_in_form(function, frame, members, slots, streams, &form)
}

fn extent_document_with_classes(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
    streams: &[(&str, Vec<u8>)],
    classes: &[&str],
    profile: legacy::ProfileForm,
) -> Vec<u8> {
    let form = ExtentForm {
        first_member: 200,
        profile_side: Slot::Empty,
        classes,
        profile,
    };
    extent_document_in_form(function, frame, members, slots, streams, &form)
}

fn extent_document_in_form(
    function: &str,
    frame: &ProfileFrame,
    members: &[Member2d],
    slots: Slots,
    streams: &[(&str, Vec<u8>)],
    form: &ExtentForm<'_>,
) -> Vec<u8> {
    let mut body = part_body_with_profile(function, 72, EXTENT_SET + 1);
    let end = body.len() - 72 - 4;
    body.resize(end + 216 + 4, 0);
    let mut classes = form.classes.to_vec();
    let mut extra = profile_group(EXTENT_SET, frame, 1, form.first_member, members);
    number_profile_classes(&mut extra, &mut classes);
    if !matches!(form.profile, legacy::ProfileForm::Current) {
        let profile = extra
            .iter_mut()
            .find(|object| object.id == EXTENT_SET + 1)
            .unwrap();
        profile.body = legacy::profile_body(frame, EXTENT_SET + 2, 1);
        if matches!(form.profile, legacy::ProfileForm::WrongMarkers) {
            put_words(&mut profile.body, 300, &[0]);
        }
        if matches!(form.profile, legacy::ProfileForm::Both) {
            put_words(&mut profile.body, 127, &[EXTENT_SET + 2]);
            put_words(&mut profile.body, 148, &[EXTENT_SET + 3]);
            let mut empty_list = profile_2d_body(&[]);
            empty_list.extend(second_member_table(&[], 1));
            extra.push(Object {
                id: EXTENT_SET + 3,
                form: 7,
                flags: 0,
                body: empty_list,
            });
        }
    }
    let table = [
        (100, slots.kind),
        (128, slots.side),
        (184, slots.third),
        (212, slots.angle),
        (156, form.profile_side),
    ];
    for (index, (after, slot)) in table.into_iter().enumerate() {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, slot) {
            let at = end + after;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
            if matches!(slot, Slot::KeyPoint(_) | Slot::ExternalKeyPoint(_)) {
                let point = match slot {
                    Slot::KeyPoint(point) | Slot::ExternalKeyPoint(Some(point)) => Some(point),
                    _ => None,
                };
                let mut proxy = vec![0_u8; 16];
                if let Some(point) = point {
                    proxy.extend_from_slice(&[0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a]);
                    proxy
                        .extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0, 0x36, 0x9b, 0x41, 2]);
                    for value in point {
                        proxy.extend_from_slice(&value.to_le_bytes());
                    }
                }
                extra.push(Object {
                    id: id + 1000,
                    form: if matches!(slot, Slot::ExternalKeyPoint(_)) {
                        19
                    } else {
                        18
                    },
                    flags: 0,
                    body: proxy,
                });
            }
        }
    }
    feature_with_streams(body, extra, &classes, streams)
}

/// A feature of `count` profiles. Profile `broken` has a frame without a
/// normal, which does not read.
pub(crate) fn multi_profile_extent_document(
    function: &str,
    count: usize,
    duplicate: bool,
    broken: Option<usize>,
    profile_side: Slot,
    depth: Slot,
) -> Vec<u8> {
    let circle = |x| Member2d::Circle([x, 0.0, 0.001]);
    multi_profile_document_of(
        function,
        count,
        duplicate,
        broken,
        [profile_side, depth],
        circle,
    )
}

/// The document of [`multi_profile_extent_document`] with the slots
/// `[profile side, depth]`, where profile `n` holds `member` at `n` centimetres.
pub(crate) fn multi_profile_document_of(
    function: &str,
    count: usize,
    duplicate: bool,
    broken: Option<usize>,
    [profile_side, depth]: [Slot; 2],
    member: fn(f64) -> Member2d,
) -> Vec<u8> {
    let profiles = (0..count)
        .map(|index| {
            let frame = ProfileFrame {
                origin: [0.0, 0.0, 0.0],
                normal: if broken == Some(index) {
                    [0.0; 3]
                } else {
                    [0.0, 0.0, 1.0]
                },
                x_axis: [1.0, 0.0, 0.0],
            };
            let at = f64::from(u32::try_from(index).unwrap()) * 0.01;
            (frame, vec![member(at)])
        })
        .collect::<Vec<_>>();
    profile_run_document(function, &profiles, duplicate, profile_side, depth)
}

/// The profile object of the profile at `index` of [`profile_run_document`].
pub(crate) fn run_profile(index: usize) -> u32 {
    101 + u32::try_from(index).unwrap() * 1000
}

/// A finite feature with the given profiles, each a frame and its members.
/// With `duplicate`, the last entry names the first profile again.
pub(crate) fn profile_run_document(
    function: &str,
    profiles: &[(ProfileFrame, Vec<Member2d>)],
    duplicate: bool,
    profile_side: Slot,
    depth: Slot,
) -> Vec<u8> {
    let count = profiles.len();
    let mut body = part_body_with_profile(function, 72, run_profile(0));
    let end = body.len() - 72 - 4;
    let shift = 20 * (count - 1);
    body.resize(end + shift + 216 + 4, 0);
    let mut extra = Vec::new();
    for (index, (frame, members)) in profiles.iter().enumerate() {
        let set = run_profile(index) - 1;
        let profile = if duplicate && index == count - 1 {
            run_profile(0)
        } else {
            set + 1
        };
        let at = end + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&profile.to_le_bytes());
        extra.extend(profile_group(set, frame, 1, set + 100, members));
    }
    for (index, (after, slot)) in [
        (100, Slot::Double(13.0)),
        (128, Slot::Double(2.0)),
        (156, profile_side),
        (184, depth),
    ]
    .into_iter()
    .enumerate()
    {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, slot) {
            let at = end + after + shift;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    feature_with_groups(body, extra, &EXTENT_CLASSES)
}

/// A `CustomPropertyVariableInfo` stream that lists `records` as (index,
/// value) pairs (§15.1). The table states `count` records.
pub(crate) fn variable_table(count: u32, records: &[(u32, f64)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for &(index, value) in records {
        let mut record = [0_u8; 24];
        let key = if index < 4 {
            ((index - 1) << 24) | 2
        } else {
            index << 24
        };
        record[0..4].copy_from_slice(&key.to_le_bytes());
        record[4..8].copy_from_slice(&index.to_le_bytes());
        record[8..12].copy_from_slice(&(1000 + index).to_le_bytes());
        record[12..14].copy_from_slice(&1_u16.to_le_bytes());
        record[16..24].copy_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&record);
    }
    bytes
}

/// A feature of `count` readable profiles whose profile-side slot stores
/// `profile_side`.
pub(crate) fn multi_profile_extent_with_side(
    function: &str,
    count: usize,
    duplicate: bool,
    depth: Slot,
    profile_side: Slot,
) -> Vec<u8> {
    multi_profile_extent_document(function, count, duplicate, None, profile_side, depth)
}

/// The class names of [`dressup_document`], by form.
pub(crate) const DRESSUP_CLASSES: [&str; 20] = [
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMGroup",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "CLSID_JConstraint2d",
    "CLSID_JPatternProfile",
    "Double Value Object",
    "CLSID_JDim",
    "CLSID_JMRefAxis",
    "CLSID_JHole2d",
    "CLSID_JMHolePropData",
    "CLSID_JMTopologyProxy",
];

/// The parameters of a `CLSID_JMHolePropData` object (§7.2).
#[derive(Clone, Copy)]
pub(crate) struct HoleProps {
    pub(crate) kind: u32,
    pub(crate) diameter: f64,
    pub(crate) head_diameter: f64,
    pub(crate) head_depth: f64,
    pub(crate) sink_degrees: f64,
    pub(crate) depth: f64,
    /// The thread depth at object offset 92, in millimetres; `0` leaves the
    /// bytes zero and the object at its other length.
    pub(crate) thread_depth: f64,
    /// The thread block at object offset 1053: minor and major diameter in
    /// millimetres and the designation. `None` leaves the object 80 bytes.
    pub(crate) thread: Option<(f64, f64, &'static str)>,
}

/// An object a hole, round or chamfer slot names.
#[derive(Clone, Copy)]
pub(crate) enum Dress {
    /// A slot object of [`Slot`].
    Value(Slot),
    /// A `CLSID_JMTopologyProxy` without a geometry record.
    Proxy,
    /// A `CLSID_JMTopologyProxy` that holds a straight edge, in metres.
    Edge {
        start: [f64; 3],
        direction: [f64; 3],
        length: f64,
    },
    /// A `CLSID_JMTopologyProxy` that holds straight edges by start, direction
    /// and length, in metres.
    Edges(&'static [([f64; 3], [f64; 3], f64)]),
    /// A `CLSID_JMTopologyProxy` that holds a vertex, in metres.
    Vertex([f64; 3]),
    /// A `CLSID_JMTopologyProxy` that holds one polynomial spline edge, with
    /// its poles in metres and its knots.
    Spline {
        poles: &'static [[f64; 3]],
        knots: &'static [f64],
    },
    /// A `CLSID_JMHolePropData`.
    Props(HoleProps),
    /// The object that the bytes hold, from its 8-byte frame.
    Proxied(fn() -> Vec<u8>),
}

/// The body of a synthetic topology proxy up to its geometry record: leading
/// bytes and the end of the geometry class identifier.
fn proxy_geometry_prefix() -> Vec<u8> {
    let mut bytes = vec![0_u8; 16];
    bytes.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    bytes
}

/// Bytes after the function name that every synthetic hole, round or chamfer
/// block holds, so that an empty slot reads as `0`.
const MIN_BLOCK: usize = 264;

/// A document with one feature of `function` whose slots hold `slots`, each
/// by its byte count after the function name. A `profile` is stored 68 bytes
/// after the name, as a hole stores it. The feature is object 10.
pub(crate) fn dressup_document(
    function: &str,
    profile: Option<(&ProfileFrame, &[Member2d])>,
    slots: &[(usize, Dress)],
) -> Vec<u8> {
    let (words, extra) = match profile {
        Some((frame, members)) => (
            vec![(68, EXTENT_SET + 1)],
            profile_group(EXTENT_SET, frame, 1, 200, members),
        ),
        None => (Vec::new(), Vec::new()),
    };
    slotted_document(function, &words, extra, slots, &DRESSUP_CLASSES)
}

/// A document with one feature of `function` that stores each word of `words`
/// at its byte count after the function name, and whose slots hold `slots`.
fn slotted_document(
    function: &str,
    words: &[(usize, u32)],
    mut extra: Vec<Object>,
    slots: &[(usize, Dress)],
    classes: &[&str],
) -> Vec<u8> {
    let mut body = part_body(function);
    let end = body.len();
    let afters = slots.iter().map(|(after, _)| *after);
    let last = afters.chain(words.iter().map(|(after, _)| *after)).max();
    body.resize(end + last.unwrap_or(0).max(MIN_BLOCK) + 4, 0);
    for (after, word) in words {
        body[end + after..end + after + 4].copy_from_slice(&word.to_le_bytes());
    }
    for (index, (after, dress)) in slots.iter().enumerate() {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        let object = match dress {
            Dress::Value(slot) => slot_object(id, *slot),
            Dress::Proxy => Some(Object {
                id,
                form: 19,
                flags: 0,
                body: vec![0; 8],
            }),
            Dress::Edge {
                start,
                direction,
                length,
            } => {
                let mut bytes = proxy_geometry_prefix();
                bytes.push(3);
                for value in start.iter().chain(direction.iter()) {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                for value in [0.0, *length, 0.0] {
                    bytes.extend_from_slice(&f64::to_le_bytes(value));
                }
                Some(Object {
                    id,
                    form: 19,
                    flags: 0,
                    body: bytes,
                })
            }
            Dress::Edges(edges) => {
                let mut bytes = Vec::new();
                for (start, direction, length) in *edges {
                    bytes.extend(proxy_geometry_prefix());
                    bytes.push(3);
                    for value in start.iter().chain(direction).chain(&[0.0, *length]) {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
                Some(Object {
                    id,
                    form: 19,
                    flags: 0,
                    body: bytes,
                })
            }
            Dress::Spline { poles, knots } => Some(Object {
                id,
                form: 19,
                flags: 0,
                body: spline_edge_record(0, poles, knots),
            }),
            Dress::Vertex(point) => {
                let mut bytes = proxy_geometry_prefix();
                for value in point {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                Some(Object {
                    id,
                    form: 19,
                    flags: 0,
                    body: bytes,
                })
            }
            Dress::Proxied(bytes) => Some(Object {
                id,
                form: 19,
                flags: 0,
                body: bytes().split_off(8),
            }),
            Dress::Props(props) => {
                let mut bytes = vec![0_u8; 80 - 8];
                put_words(&mut bytes, 8, &[props.kind]);
                put_reals(&mut bytes, 12, &[props.diameter, props.head_diameter]);
                put_reals(&mut bytes, 28, &[props.head_depth, props.sink_degrees]);
                put_reals(&mut bytes, 72, &[props.depth]);
                if props.thread_depth != 0.0 {
                    bytes.resize(bytes.len().max(100 - 8), 0);
                    put_reals(&mut bytes, 92, &[props.thread_depth]);
                }
                if let Some((minor, major, designation)) = props.thread {
                    let units: Vec<u16> = designation.encode_utf16().collect();
                    bytes.resize(1073 - 8 + units.len() * 2, 0);
                    put_reals(&mut bytes, 1053, &[minor, major]);
                    put_words(&mut bytes, 1069, &[u32::try_from(units.len()).unwrap()]);
                    for (index, unit) in units.iter().enumerate() {
                        let at = 1073 - 8 + index * 2;
                        bytes[at..at + 2].copy_from_slice(&unit.to_le_bytes());
                    }
                }
                Some(Object {
                    id,
                    form: 18,
                    flags: 0,
                    body: bytes,
                })
            }
        };
        if let Some(object) = object {
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    feature_with_groups(body, extra, classes)
}

pub(crate) mod pattern_profile;

pub(crate) mod sweep;

pub(crate) mod loft;

mod spline_edge;
pub(crate) use spline_edge::spline_edge_record;

mod container;
use container::name;
pub(crate) use container::{
    cluster_table, compound, compound_with, property_set, property_set_of_form, with_cluster,
    RecordValue, ASSEMBLY, FAMILY, OTHER, PART, SHEET_METAL,
};

mod navigator;
use navigator::folder_body;
pub(crate) use navigator::{
    names_stream, navigator_body, navigator_body_last, navigator_body_sections, part_body,
    part_body_state, NavigatorSection,
};

mod profiles;
pub(crate) use profiles::{
    part_body_with_profile, profile_2d_body, profile_body, second_member_table, ProfileFrame,
};
use profiles::{put_reals, put_words};

mod patterns;
pub(crate) use patterns::{
    fast_mirror_document, mirror_document, mirror_document_listing, mirror_of_mirror_document,
    older_pattern_document, pattern_document, MirrorSpec, PatternSpec, FIRST_COPY, SECOND_MIRROR,
};

mod assembly;
pub(crate) use assembly::{
    assembly_document, assembly_document_unprefixed, assembly_document_with_list,
    assembly_document_with_names, assembly_document_with_relation_classes,
    assembly_document_with_relations, assembly_document_with_structure,
    assembly_document_with_table, assembly_document_with_visibility, assembly_pattern_document,
    assembly_pattern_document_named, assembly_with_embedded_document, family_document,
    family_document_with_streams, family_info, link_stream, member_table, member_table_of,
    member_table_with_replacements, plane_pick_bytes, relation_list_body, structure_entry,
    structure_items, structure_node, structure_stream, visibility_stream, words_bytes,
    AssemblyPatternSpec, BodyCopySpec, CopySpec, MemberSpec, OccurrenceSpec, RecordSpec,
    RelationSpec, SiteSpec, PATTERN_OBJECT, PATTERN_SITE,
};

mod flange;
pub(crate) use flange::{flange_document, FlangeSpec};

mod kinds;
pub(crate) use kinds::{bends_proxy, kind_document, BendSpec, EdgeSpec, Operand};

mod helix;
pub(crate) use helix::{helix_document, HelixSpec};

mod charts;
pub(crate) use charts::{
    chart_partition, drawing_group, drawing_sheet, nurbs_isoline_intersection_partition,
    trimmed_chart_partition,
};

pub(crate) fn with_partitions(streams: &[Vec<u8>]) -> Vec<u8> {
    let fat = 2 + 8 * streams.len();
    let mut file = vec![0u8; (fat + 2) * 512];
    let base = compound();
    file[..512].copy_from_slice(&base[..512]);
    put_u32(&mut file, 76, u32::try_from(fat).unwrap());
    let directory = &mut file[512..1536];
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(255);
    }
    entry(directory, 0, "Root Entry", 5, 1, None);
    directory[80..96].copy_from_slice(&PART.to_bytes());
    entry(directory, 1, "PSMroots", 2, u32::MAX, None);
    put_u32(directory, 128 + 72, 3);
    entry(directory, 2, "JSitesList", 2, u32::MAX, None);
    put_u32(directory, 384 + 72, 2);
    entry(directory, 3, "PARASOLID", 1, 4, None);
    for (index, stream) in streams.iter().enumerate() {
        assert!(stream.len() <= 4096);
        let slot = 4 + index;
        entry(
            directory,
            slot,
            &format!("STREAM{index}.P_B"),
            2,
            u32::MAX,
            Some(2 + 8 * index),
        );
        if index + 1 < streams.len() {
            put_u32(directory, slot * 128 + 72, u32::try_from(slot + 1).unwrap());
        }
    }
    for (index, stream) in streams.iter().enumerate() {
        let start = (3 + 8 * index) * 512;
        file[start..start + stream.len()].copy_from_slice(stream);
    }
    let table = &mut file[(fat + 1) * 512..(fat + 2) * 512];
    table.fill(255);
    put_u32(table, 0, 1);
    put_u32(table, 4, 0xffff_fffe);
    for index in 0..streams.len() {
        for sector in 2 + index * 8..10 + index * 8 {
            put_u32(
                table,
                sector * 4,
                if sector == 9 + index * 8 {
                    0xffff_fffe
                } else {
                    u32::try_from(sector + 1).unwrap()
                },
            );
        }
    }
    put_u32(table, fat * 4, 0xffff_fffd);
    file
}

fn entry(
    directory: &mut [u8],
    index: usize,
    value: &str,
    kind: u8,
    child: u32,
    sector: Option<usize>,
) {
    let bytes = &mut directory[index * 128..(index + 1) * 128];
    name(bytes, value);
    bytes[66] = kind;
    bytes[67] = 1;
    put_u32(bytes, 76, child);
    put_u32(
        bytes,
        116,
        sector.map_or(0xffff_fffe, |value| u32::try_from(value).unwrap()),
    );
    bytes[120..128].copy_from_slice(&(if sector.is_some() { 4096u64 } else { 0 }).to_le_bytes());
}

/// Point the directory entry `value` at a sector that no chain holds, so the
/// stream does not open.
pub(crate) fn break_stream(mut file: Vec<u8>, value: &str) -> Vec<u8> {
    let mut key: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    key.extend_from_slice(&[0, 0]);
    let at = file
        .windows(key.len())
        .position(|window| window == key)
        .unwrap();
    put_u32(&mut file[at..at + 128], 116, 0xffff_fff0);
    file
}

mod partitions;
pub(crate) use partitions::{
    body_entry, construction_tolerant_partition, cube_partition, disc_partition, edge_sp_partition,
    intersection_ring_partition, intersection_swept_support_partition, older_body_entry,
    role_partition, role_partition_with_identifier, solid_regions_with_void_shell_partition,
    solid_with_cavity_partition, sphere_partition, spun_partition, swept_ring_partition,
    two_solid_regions_partition, uncarried_ring_partition, uncarried_swept_ring_partition,
    wire_members_partition,
};
use partitions::{integer, node, partition_header, pointer, pointers, real, vector};

mod reference_planes;
pub(crate) use reference_planes::reference_plane_document;
pub(crate) mod standalone_profiles;

pub(crate) fn drawing_text(id: u32, balloon: bool, text: &str) -> Object {
    let (offset, width) = if balloon { (57, 2) } else { (16, 4) };
    let mut units: Vec<_> = text.encode_utf16().collect();
    if balloon {
        units.push(0);
    }
    let mut body = vec![0; offset];
    if !balloon {
        body[..8].copy_from_slice(&0.03_f64.to_le_bytes());
        body[8..16].copy_from_slice(&0.07_f64.to_le_bytes());
    }
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes()[..width]);
    for unit in units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    Object {
        id,
        form: 0,
        flags: 0,
        body,
    }
}

pub(crate) mod scale;

/// The name and links of an assembly copy definition (§9.16).
pub(crate) fn assembly_copy_body(name: &str, reference: u32, plane: u32) -> Vec<u8> {
    let units: Vec<_> = name.encode_utf16().collect();
    let mut body = vec![0; 4];
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&reference.to_le_bytes());
    body.extend_from_slice(&plane.to_le_bytes());
    body
}

pub(crate) mod legacy;

/// One body record of a `CLSID_JMPartOwner` object (§12.3).
pub(crate) fn body_record(
    kind: u8,
    form: u32,
    creator: u32,
    features: &[u32],
    name: &str,
) -> Vec<u8> {
    let mut bytes = vec![1, 0, kind, 0x84];
    bytes.extend(form.to_le_bytes());
    if form & 0x8000_0000 != 0 {
        bytes.extend([0; 8]);
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(creator.to_le_bytes());
    bytes.extend(u32::try_from(features.len()).unwrap().to_le_bytes());
    for feature in features {
        bytes.extend(feature.to_le_bytes());
    }
    if form & 1 == 0 {
        bytes.extend(1_u32.to_le_bytes());
    } else {
        bytes.extend(
            u32::try_from(name.encode_utf16().count())
                .unwrap()
                .to_le_bytes(),
        );
        for unit in name.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend(1_u32.to_le_bytes());
    }
    bytes
}

/// A `CLSID_JMPartOwner` object, frame included, with `entries` table entries,
/// at least one (§12.3).
pub(crate) fn part_owner_bodies(entries: u32, records: &[Vec<u8>]) -> Vec<u8> {
    let count = usize::try_from(entries).unwrap();
    let mut bytes = vec![0; 59 + count.div_ceil(8) + 16 * count + 399];
    bytes[33..37].copy_from_slice(&entries.to_le_bytes());
    bytes.extend(u32::try_from(records.len()).unwrap().to_le_bytes());
    for record in records {
        bytes.extend(record);
    }
    bytes.extend(15_u32.to_le_bytes());
    bytes
}

/// A body record of an older part owner (§12.3).
pub(crate) fn older_body_record(kind: u8, creator: u32, features: &[u32]) -> Vec<u8> {
    let mut bytes = vec![1, 0, kind, if kind == 1 { 0x06 } else { 0x05 }];
    bytes.extend(creator.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(creator.to_le_bytes());
    if kind == 1 {
        bytes.extend([1_u32, 1].iter().flat_map(|word| word.to_le_bytes()));
    }
    bytes.extend(u32::try_from(features.len()).unwrap().to_le_bytes());
    bytes.extend(features.iter().flat_map(|id| id.to_le_bytes()));
    bytes
}

/// An older part owner, frame included, with `entries` table entries, at least
/// one, and data after its body records (§12.3).
pub(crate) fn older_part_owner_bodies(entries: u32, records: &[Vec<u8>]) -> Vec<u8> {
    let count = usize::try_from(entries).unwrap();
    let mut bytes = vec![0; 59 + count.div_ceil(8) + 16 * count + 399];
    bytes[33..37].copy_from_slice(&entries.to_le_bytes());
    bytes.extend([1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    for record in records {
        bytes.extend(record);
    }
    bytes.extend(15_u32.to_le_bytes());
    bytes.extend([0; 7]);
    bytes
}

/// An older part owner, frame included, that ends without body records (§12.3).
pub(crate) fn older_owner_without_records() -> Vec<u8> {
    let name = b"JMPartOwnerTransFunction\0";
    let mut bytes = vec![0; 96];
    bytes.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    bytes.extend(name);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 64]);
    bytes
}

/// The messages of the validation errors on the model `result` decodes,
/// checked without its source.
pub(crate) fn design_errors(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    let mut ir = result.ir().clone();
    ir.source = None;
    cadmpeg_ir::validate::validate_neutral(&ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| finding.message)
        .collect()
}

/// The messages of the losses of `result` whose `family.detail` code is `code`.
pub(crate) fn messages(result: &cadmpeg_ir::codec::DecodeResult, code: &str) -> Vec<String> {
    cadmpeg_test_support::losses::charged_local(&result.report().losses, code)
        .into_iter()
        .map(str::to_owned)
        .collect()
}
