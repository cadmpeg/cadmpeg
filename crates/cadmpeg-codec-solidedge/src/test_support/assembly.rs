// SPDX-License-Identifier: Apache-2.0
//! Synthetic assembly documents (`docs/formats/solidedge.md` §9).

use super::{
    cluster_and_map, document, document_with_root, put_reals, put_words, type_table, Object, FAMILY,
};

/// The class names of an assembly document, by form.
const ASSEMBLY_CLASSES: [&str; 3] = [
    "References Collection Object",
    "CLSID_JAsmReference",
    "CLSID_JSite",
];
const COLLECTION_FORM: u16 = 0;
const REFERENCE_FORM: u16 = 1;
const SITE_FORM: u16 = 2;
/// The object identifier of the references collection.
pub(crate) const COLLECTION: u32 = 1;
/// Bytes of an occurrence object, the frame included.
const OCCURRENCE_LEN: usize = 229;
/// The file moniker CLSID in stored byte order.
const MONIKER_CLSID: [u8; 16] = [0x03, 0x03, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

/// The row-major identity rotation.
const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// One occurrence object.
pub(crate) struct OccurrenceSpec {
    pub(crate) id: u32,
    pub(crate) state: u32,
    pub(crate) site: u32,
    pub(crate) rotation: [f64; 9],
    /// The translation in metres.
    pub(crate) translation: [f64; 3],
    pub(crate) unit: f64,
    /// The object length to keep, the frame included, or `None` for all of it.
    pub(crate) keep: Option<usize>,
}

impl OccurrenceSpec {
    /// An occurrence of `site` at identity.
    pub(crate) fn at_identity(id: u32, site: u32) -> Self {
        Self {
            id,
            state: 2,
            site,
            rotation: IDENTITY,
            translation: [0.0; 3],
            unit: 1.0,
            keep: None,
        }
    }
}

/// One site object and its link stream.
pub(crate) struct SiteSpec<'a> {
    pub(crate) id: u32,
    /// The absolute and relative paths of the two monikers, or `None` for a
    /// site with no link stream.
    pub(crate) links: Option<[&'a str; 2]>,
    /// The Unicode path of each moniker's extension, or `None` for a moniker
    /// that stores no Unicode path.
    pub(crate) long: [Option<&'a str>; 2],
}

/// One file moniker: the CLSID, the up-level count, the counted path and the
/// terminating words.
fn moniker(up_level: u16, path: &str, long: Option<&str>) -> Vec<u8> {
    let mut bytes = MONIKER_CLSID.to_vec();
    bytes.extend_from_slice(&up_level.to_le_bytes());
    let length = u32::try_from(path.len() + 1).unwrap();
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(path.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    bytes.extend_from_slice(&0xDEAD_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 20]);
    match long {
        None => bytes.extend_from_slice(&0_u32.to_le_bytes()),
        Some(long) => {
            let units: Vec<u8> = long
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            let count = u32::try_from(units.len()).unwrap();
            bytes.extend_from_slice(&(count + 6).to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.extend_from_slice(&3_u16.to_le_bytes());
            bytes.extend_from_slice(&units);
        }
    }
    bytes
}

/// The link stream of a site: a 12-byte header, the absolute moniker, other
/// bytes, then the relative moniker.
pub(crate) fn link_stream(links: [&str; 2], long: [Option<&str>; 2]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 12];
    bytes.extend_from_slice(&moniker(0, links[0], long[0]));
    bytes.extend_from_slice(&[0x11; 6]);
    bytes.extend_from_slice(&moniker(1, links[1], long[1]));
    bytes
}

fn occurrence_body(spec: &OccurrenceSpec) -> Vec<u8> {
    let mut body = vec![0_u8; OCCURRENCE_LEN - 8];
    put_words(&mut body, 16, &[spec.state]);
    put_words(&mut body, 113, &[spec.site]);
    put_reals(&mut body, 125, &spec.rotation);
    put_reals(&mut body, 197, &spec.translation);
    put_reals(&mut body, 221, &[spec.unit]);
    if let Some(keep) = spec.keep {
        body.truncate(keep.checked_sub(8).unwrap());
    }
    body
}

/// Bytes before the count of the visibility table (§9.12).
const VISIBILITY_HEADER_LEN: usize = 104;
/// The first word of a hidden-occurrence record (§9.12).
const HIDDEN_RECORD_WORD: u32 = 0x4000_0002;

/// The `IOT/Default` stream that states `hidden` as the hidden occurrences.
pub(crate) fn visibility_stream(hidden: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0_u8; VISIBILITY_HEADER_LEN];
    bytes.extend_from_slice(&u32::try_from(hidden.len()).unwrap().to_le_bytes());
    for id in hidden {
        bytes.extend_from_slice(&HIDDEN_RECORD_WORD.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    bytes
}

/// A document whose references collection lists `listed` and that holds the
/// occurrence objects `occurrences` and the sites `sites`. It has no
/// visibility table.
pub(crate) fn assembly_document(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
) -> Vec<u8> {
    assembly_document_with_structure(listed, occurrences, sites, None)
}

/// The stream of an occurrence structure list: a 20-byte header with the entry
/// count at offset 16, then 20-byte entries of `(flags, object)`.
pub(crate) fn structure_stream(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 16];
    bytes.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for (flags, object) in entries {
        bytes.extend_from_slice(&flags.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&object.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes
}

/// As [`assembly_document`], with the `Preview/Structure/IOT` stream `structure`
/// where it is `Some`.
pub(crate) fn assembly_document_with_structure(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    structure: Option<Vec<u8>>,
) -> Vec<u8> {
    document_of(&assembly_streams(
        listed,
        occurrences,
        sites,
        structure,
        None,
    ))
}

pub(crate) fn assembly_document_with_table(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    table: Option<Vec<u8>>,
) -> Vec<u8> {
    document_of(&assembly_streams(listed, occurrences, sites, None, table))
}

fn document_of(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let borrowed: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    document(&borrowed)
}

/// The streams of [`assembly_document`], by path.
fn assembly_streams(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    structure: Option<Vec<u8>>,
    table: Option<Vec<u8>>,
) -> Vec<(String, Vec<u8>)> {
    let mut collection = vec![0_u8; 12];
    put_words(&mut collection, 16, &[u32::try_from(listed.len()).unwrap()]);
    collection.resize(12 + listed.len().div_ceil(8), 0);
    for id in listed {
        collection.extend_from_slice(&id.to_le_bytes());
    }
    let mut objects = vec![Object {
        id: COLLECTION,
        form: COLLECTION_FORM,
        flags: 0,
        body: collection,
    }];
    for occurrence in occurrences {
        objects.push(Object {
            id: occurrence.id,
            form: REFERENCE_FORM,
            flags: 0,
            body: occurrence_body(occurrence),
        });
    }
    let mut streams = Vec::new();
    for site in sites {
        objects.push(Object {
            id: site.id,
            form: SITE_FORM,
            flags: 0,
            body: vec![0; 16],
        });
        if let Some(links) = site.links {
            streams.push((
                format!("JSite{}/\u{1}Ole", site.id),
                link_stream(links, site.long),
            ));
        }
    }
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut files = vec![
        ("PSMcluster0".to_owned(), cluster),
        ("PSMspacemap/0x00000000".to_owned(), map),
        (
            "PSMtypetable".to_owned(),
            type_table(&ASSEMBLY_CLASSES, &[]),
        ),
    ];
    files.extend(streams);
    if let Some(structure) = structure {
        files.push(("Preview/Structure/IOT".to_owned(), structure));
    }
    if let Some(table) = table {
        files.push(("IOT/Default".to_owned(), table));
    }
    files
}

/// The `FamilyInfo` stream naming `active`.
pub(crate) fn family_info(active: &str) -> Vec<u8> {
    unit_string(active)
}

fn unit_string(name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut bytes = u32::try_from(units.len()).unwrap().to_le_bytes().to_vec();
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// One record of the member table.
pub(crate) struct RecordSpec<'a> {
    pub(crate) name: &'a str,
    /// The first list: the occurrences the member excludes.
    pub(crate) excluded: &'a [u32],
    /// The second list: the occurrences of the family.
    pub(crate) listed: &'a [u32],
    /// The last word of the record.
    pub(crate) word: u32,
}

/// The member table of `records`: a header, then per record the name, the
/// first list, 12 bytes, two blocks, the second list and the trailing words.
pub(crate) fn member_table_of(records: &[RecordSpec<'_>]) -> Vec<u8> {
    let mut bytes = b"\x44\xf5\x90\x6c\x03\0\0\0QQP\0\0\xa0\0\0".to_vec();
    bytes.extend_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    for (ordinal, record) in records.iter().enumerate() {
        bytes.extend_from_slice(b"QQQ\0");
        bytes.extend_from_slice(&(0xa001 + u32::try_from(ordinal).unwrap()).to_le_bytes());
        bytes.extend_from_slice(&unit_string(record.name));
        bytes.extend_from_slice(&u32::try_from(record.excluded.len()).unwrap().to_le_bytes());
        for id in record.excluded {
            bytes.extend_from_slice(&id.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 12]);
        for _ in 0..2 {
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&[0x5a; 16]);
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
        bytes.extend_from_slice(&u32::try_from(record.listed.len()).unwrap().to_le_bytes());
        for id in record.listed {
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes.extend_from_slice(&[0; 13 * 8 + 3]);
        }
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&record.word.to_le_bytes());
    }
    bytes
}

/// Insert replacement triples after the exclusion list of each record.
pub(crate) fn member_table_with_replacements(
    records: &[RecordSpec<'_>],
    replacements: &[[u32; 3]],
) -> Vec<u8> {
    let mut bytes = member_table_of(records);
    let starts: Vec<usize> = bytes
        .windows(4)
        .enumerate()
        .filter_map(|(at, tag)| (tag == b"QQQ\0").then_some(at))
        .collect();
    for (&start, record) in starts.iter().zip(records).rev() {
        let at = start + 8 + unit_string(record.name).len() + 4 + record.excluded.len() * 4;
        bytes[at..at + 4]
            .copy_from_slice(&u32::try_from(replacements.len()).unwrap().to_le_bytes());
        let entries: Vec<u8> = replacements
            .iter()
            .flatten()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        bytes.splice(at + 4..at + 4, entries);
    }
    bytes
}

/// The member table with one record per `(name, listed)` member: no
/// exclusion and the last word `3`.
pub(crate) fn member_table(members: &[(&str, &[u32])]) -> Vec<u8> {
    member_table_of(
        &members
            .iter()
            .map(|&(name, listed)| RecordSpec {
                name,
                excluded: &[],
                listed,
                word: 3,
            })
            .collect::<Vec<_>>(),
    )
}

/// One member storage of a family document.
pub(crate) struct MemberSpec<'a> {
    pub(crate) name: &'a str,
    pub(crate) listed: &'a [u32],
    pub(crate) occurrences: Vec<OccurrenceSpec>,
}

/// A family of assemblies: the root streams, the master storage holding the
/// member table and one storage per member with the occurrences of its spec.
/// `info` is the `FamilyInfo` stream; `table` replaces the member table when
/// given.
pub(crate) fn family_document(
    info: Vec<u8>,
    table: Option<Vec<u8>>,
    members: &[MemberSpec<'_>],
    sites: &[SiteSpec<'_>],
) -> Vec<u8> {
    let mut files = vec![(
        "Master\u{1}/Family of Assemblies Members".to_owned(),
        table.unwrap_or_else(|| {
            member_table(
                &members
                    .iter()
                    .map(|member| (member.name, member.listed))
                    .collect::<Vec<_>>(),
            )
        }),
    )];
    for member in members {
        let listed: Vec<u32> = member.occurrences.iter().map(|spec| spec.id).collect();
        for (path, bytes) in assembly_streams(&listed, &member.occurrences, sites, None, None) {
            files.push((format!("{}/{path}", member.name), bytes));
        }
        files.push((format!("{}/PSMroots", member.name), Vec::new()));
        files.push((format!("{}/JSitesList", member.name), Vec::new()));
    }
    let borrowed: Vec<(&str, Vec<u8>)> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    document_with_root(
        FAMILY,
        &[("FamilyInfo", info), ("FOAPublishData", vec![0; 8])],
        &borrowed,
    )
}

/// As [`assembly_document`], with a visibility table that hides the objects
/// `hidden`.
pub(crate) fn assembly_document_with_visibility(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    hidden: &[u32],
) -> Vec<u8> {
    assembly_document_with_table(listed, occurrences, sites, Some(visibility_stream(hidden)))
}
