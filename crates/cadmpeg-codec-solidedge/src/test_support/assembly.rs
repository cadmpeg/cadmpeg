// SPDX-License-Identifier: Apache-2.0
//! Synthetic assembly documents (`docs/formats/solidedge.md` §9).

use super::patterns::{
    pattern_class_names, pattern_profile_objects, push_pattern_layout, PATTERN_2D_OBJECT,
};
use super::{
    cluster_and_map, document, document_with_root, put_reals, put_words, type_table, Object,
    PatternSpec, FAMILY,
};
use cadmpeg_test_support::bytes::push_lp_utf16;

/// The class names of an assembly document, by form.
const ASSEMBLY_CLASSES: [&str; 17] = [
    "References Collection Object",
    "CLSID_JAsmReference",
    "CLSID_JSite",
    "Constraints Collection Object",
    "CLSID_JAsmGroundConstraint",
    "CLSID_JAsmPlanarConstraint",
    "CLSID_JAsmAxialConstraint",
    "CLSID_JAsmTangentConstraint",
    "CLSID_JAsmAngularConstraint",
    "CLSID_JMembassy",
    "CLSID_JAsmPointConstraint",
    "CLSID_JAsmGearConstraint",
    "CLSID_JDoubleValue",
    "CLSID_SEAssemblyRigidSetConstraint",
    "CLSID_JAsmCoordinateSystemConstraint",
    "CLSID_SECenterPlaneConstraint",
    "CLSID_JAsmRefPlane",
];
const COLLECTION_FORM: u16 = 0;
const REFERENCE_FORM: u16 = 1;
const SITE_FORM: u16 = 2;
const RELATIONS_FORM: u16 = 3;
const GROUND_FORM: u16 = 4;
const PLANAR_FORM: u16 = 5;
const AXIAL_FORM: u16 = 6;
const TANGENT_FORM: u16 = 7;
const ANGULAR_FORM: u16 = 8;
const PICK_FORM: u16 = 9;
/// The object identifier of the relation list.
pub(crate) const RELATIONS: u32 = 2;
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
    /// The pattern role byte at object offset 14.
    pub(crate) role: u8,
    pub(crate) early_tail: bool,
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
            role: 0,
            early_tail: false,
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

pub(super) fn occurrence_body(spec: &OccurrenceSpec) -> Vec<u8> {
    let mut body = vec![0_u8; OCCURRENCE_LEN - 8];
    body[14 - 8] = spec.role;
    put_words(&mut body, 16, &[spec.state]);
    let (site, rotation, translation, unit) = if spec.early_tail {
        (101, 113, 185, 209)
    } else {
        (113, 125, 197, 221)
    };
    put_words(&mut body, site, &[spec.site]);
    put_reals(&mut body, rotation, &spec.rotation);
    put_reals(&mut body, translation, &spec.translation);
    put_reals(&mut body, unit, &[spec.unit]);
    if let Some(keep) = spec.keep {
        body.truncate(keep.checked_sub(8).unwrap());
    }
    body
}

/// The `IOT/Default` stream of form 2 that states `hidden` as the hidden
/// occurrences (§9.12). The root node has seven property records.
pub(crate) fn visibility_stream(hidden: &[u32]) -> Vec<u8> {
    let members: Vec<_> = hidden.iter().map(|id| vec![0x4000_0002, 0, *id]).collect();
    let mut words = vec![2, 0x9000_0000, 0, 0, 7];
    words.extend([0x24, 4, 1].repeat(7));
    words.push(u32::try_from(members.len()).unwrap());
    words.extend(members.concat());
    words_bytes(&words)
}

/// The little-endian bytes of `words`.
pub(crate) fn words_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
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
        bytes.extend_from_slice(&0x0040_0000_u32.to_le_bytes());
        bytes.extend_from_slice(&object.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes
}

/// The bytes of a property list of `pairs` pairs.
fn property_list(pairs: u32) -> Vec<u8> {
    let mut bytes = pairs.to_le_bytes().to_vec();
    for key in 0..pairs {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes
}

/// An entry of an occurrence structure list that carries a property list of
/// `pairs` pairs where `pairs` is `Some`.
pub(crate) fn structure_entry(flags: u32, object: u32, pairs: Option<u32>) -> Vec<u8> {
    let detail = if pairs.is_some() {
        0x40_0000 | 0x1_0000_u32
    } else {
        0x40_0000
    };
    let mut bytes = flags.to_le_bytes().to_vec();
    bytes.extend_from_slice(&detail.to_le_bytes());
    bytes.extend_from_slice(&object.to_le_bytes());
    bytes.extend_from_slice(&0x8000_0027_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    if let Some(pairs) = pairs {
        bytes.extend(property_list(pairs));
    }
    bytes
}

/// A node of an occurrence structure list with the members `members`.
pub(crate) fn structure_node(object: u32, pairs: Option<u32>, members: &[Vec<u8>]) -> Vec<u8> {
    let detail = if pairs.is_some() { 0x1_0000_u32 } else { 0 };
    let mut bytes = 0x8000_0000_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&detail.to_le_bytes());
    bytes.extend_from_slice(&object.to_le_bytes());
    if let Some(pairs) = pairs {
        bytes.extend(property_list(pairs));
    }
    bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for member in members {
        bytes.extend_from_slice(member);
    }
    bytes
}

/// A structure list of the items `items`, each an entry or a node.
pub(crate) fn structure_items(items: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 16];
    bytes.extend_from_slice(&u32::try_from(items.len()).unwrap().to_le_bytes());
    for item in items {
        bytes.extend_from_slice(item);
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

pub(crate) fn document_of(files: &[(String, Vec<u8>)]) -> Vec<u8> {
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
    assembly_streams_with_classes(
        listed,
        occurrences,
        sites,
        structure,
        Vec::new(),
        table,
        &ASSEMBLY_CLASSES,
    )
}

/// One relation object of an assembly.
#[derive(Clone)]
pub(crate) enum RelationSpec {
    Raw {
        id: u32,
        form: u16,
        bytes: Vec<u8>,
    },
    OperandSlots {
        id: u32,
        form: u16,
        len: usize,
        words: Vec<(usize, u32)>,
    },
    Point {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        selectors: [u8; 2],
        flags: u32,
    },
    Gear {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        values: [f64; 2],
        flags: u32,
    },
    Ground {
        id: u32,
        reference: u32,
        rotation: [f64; 9],
        /// In metres.
        translation: [f64; 3],
    },
    Planar {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        /// In metres.
        offset: f64,
        flags: u32,
        dimension: u32,
    },
    Axial {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        flags: u32,
        offset: f64,
    },
    Tangent {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        flags: u32,
        dimension: u32,
    },
    Angular {
        id: u32,
        operands: [u32; 2],
        picks: [u32; 2],
        /// In radians.
        angle: f64,
        flags: u32,
        dimension: u32,
    },
    Short {
        spec: Box<RelationSpec>,
        len: usize,
    },
    /// `spec` with `bytes` written at the object offset `at`; the object grows
    /// where they end past it.
    Patched {
        spec: Box<RelationSpec>,
        at: usize,
        bytes: Vec<u8>,
    },
}

impl RelationSpec {
    /// The object identifier.
    pub(crate) fn id(&self) -> u32 {
        match self {
            Self::Raw { id, .. }
            | Self::OperandSlots { id, .. }
            | Self::Point { id, .. }
            | Self::Gear { id, .. }
            | Self::Ground { id, .. }
            | Self::Planar { id, .. }
            | Self::Axial { id, .. }
            | Self::Tangent { id, .. }
            | Self::Angular { id, .. } => *id,
            Self::Patched { spec, .. } | Self::Short { spec, .. } => spec.id(),
        }
    }

    fn pair_body(len: usize, operands: [u32; 2], picks: [u32; 2]) -> Vec<u8> {
        let mut body = vec![0_u8; len - 8];
        put_words(
            &mut body,
            8,
            &[operands[0], operands[1], picks[0], picks[1]],
        );
        body
    }

    fn object(&self) -> Object {
        let (form, body) = match self {
            Self::Raw { form, bytes, .. } => (*form, bytes.clone()),
            Self::OperandSlots {
                form, len, words, ..
            } => {
                let mut body = vec![0; len - 8];
                for &(at, value) in words {
                    put_words(&mut body, at, &[value]);
                }
                (*form, body)
            }
            Self::Point {
                operands,
                picks,
                selectors,
                flags,
                ..
            } => {
                let mut body = vec![0; 62 - 8];
                for i in 0..2 {
                    put_words(&mut body, 8 + i * 9, &[operands[i], picks[i]]);
                    body[8 + i * 9] = selectors[i];
                }
                put_words(&mut body, 30, &[*flags]);
                (10, body)
            }
            Self::Gear {
                id,
                operands,
                picks,
                flags,
                ..
            } => {
                let mut body = Self::pair_body(41, *operands, *picks);
                put_words(&mut body, 24, &[*id + 1000, *id + 1001, 1, *flags]);
                (11, body)
            }
            Self::Ground {
                reference,
                rotation,
                translation,
                ..
            } => {
                let mut body = vec![0_u8; 127 - 8];
                put_words(&mut body, 8, &[*reference]);
                put_reals(&mut body, 12, rotation);
                put_reals(&mut body, 84, translation);
                put_reals(&mut body, 108, &[1.0]);
                (GROUND_FORM, body)
            }
            Self::Planar {
                operands,
                picks,
                offset,
                flags,
                dimension,
                ..
            } => {
                let mut body = Self::pair_body(52, *operands, *picks);
                put_reals(&mut body, 32, &[*offset]);
                put_words(&mut body, 40, &[1, *flags, *dimension]);
                (PLANAR_FORM, body)
            }
            Self::Axial {
                operands,
                picks,
                flags,
                offset,
                ..
            } => {
                let mut body = Self::pair_body(64, *operands, *picks);
                put_words(&mut body, 32, &[1, *flags]);
                put_reals(&mut body, 40, &[*offset]);
                put_words(&mut body, 52, &[1]);
                (AXIAL_FORM, body)
            }
            Self::Tangent {
                operands,
                picks,
                flags,
                dimension,
                ..
            } => {
                let mut body = Self::pair_body(60, *operands, *picks);
                put_words(&mut body, 32, &[1, *flags, *dimension]);
                put_words(&mut body, 52, &[4]);
                (TANGENT_FORM, body)
            }
            Self::Angular {
                operands,
                picks,
                angle,
                flags,
                dimension,
                ..
            } => {
                let mut body = vec![0_u8; 54 - 8];
                for (group, at) in [0_usize, 13].into_iter().enumerate() {
                    body[at..at + 4].copy_from_slice(&operands[group].to_le_bytes());
                    body[at + 4..at + 8].copy_from_slice(&picks[group].to_le_bytes());
                    body[at + 8] = 2;
                    body[at + 9..at + 13].copy_from_slice(&operands[group].to_le_bytes());
                }
                put_reals(&mut body, 34, &[*angle]);
                put_words(&mut body, 42, &[1, *flags, *dimension]);
                (ANGULAR_FORM, body)
            }
            Self::Short { spec, len } => {
                let mut object = spec.object();
                object.body.truncate(*len - 8);
                return object;
            }
            Self::Patched { spec, at, bytes } => {
                let mut object = spec.object();
                let start = at.checked_sub(8).unwrap();
                let end = start + bytes.len();
                if object.body.len() < end {
                    object.body.resize(end, 0);
                }
                object.body[start..end].copy_from_slice(bytes);
                return object;
            }
        };
        Object {
            id: self.id(),
            form,
            flags: 0,
            body,
        }
    }
}

/// A pick object with the identifier `id`.
fn pick_object(id: u32) -> Object {
    Object {
        id,
        form: PICK_FORM,
        flags: 0,
        body: vec![0; 64],
    }
}

/// The bitmap of a references collection of `count` entries that store no name:
/// the bit of each entry is set.
fn unnamed_bits(count: usize) -> Vec<u8> {
    let mut bits = vec![0_u8; count.div_ceil(8)];
    for index in 0..count {
        bits[index / 8] |= 1 << (index % 8);
    }
    bits
}

/// The bytes after the frame of the relation list object: the form byte `3` at
/// offset 15, `n` at offset 16,
/// `ceil(n / 8)` bitmap bytes, then an entry of an identifier and a byte for
/// each listed relation.
pub(crate) fn relation_list_body(listed: &[u32]) -> Vec<u8> {
    let mut body = vec![0_u8; 12];
    put_words(&mut body, 16, &[u32::try_from(listed.len()).unwrap()]);
    body[7] = 3;
    body.resize(12 + listed.len().div_ceil(8), 0);
    for id in listed {
        body.extend_from_slice(&id.to_le_bytes());
        body.push(0);
    }
    body
}

/// As [`assembly_document`], with a relation list of `listed` and the objects
/// of `relations` and of the pick objects `picks`.
pub(crate) fn assembly_document_with_relations(
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    listed: &[u32],
    relations: &[RelationSpec],
    picks: &[u32],
) -> Vec<u8> {
    assembly_document_with_list(
        occurrences,
        sites,
        Some(relation_list_body(listed)),
        relations,
        picks,
    )
}

/// As [`assembly_document_with_relations`], with the relation list object body
/// `list`, or without a relation list object for `None`.
pub(crate) fn assembly_document_with_list(
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    list: Option<Vec<u8>>,
    relations: &[RelationSpec],
    picks: &[u32],
) -> Vec<u8> {
    assembly_document_with_relation_classes(occurrences, sites, list, relations, picks, false)
}

pub(crate) fn assembly_document_with_relation_classes(
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    list: Option<Vec<u8>>,
    relations: &[RelationSpec],
    picks: &[u32],
    unprefixed: bool,
) -> Vec<u8> {
    let mut extra: Vec<Object> = list
        .into_iter()
        .map(|body| Object {
            id: RELATIONS,
            form: RELATIONS_FORM,
            flags: 0,
            body,
        })
        .collect();
    extra.extend(relations.iter().map(RelationSpec::object));
    for relation in relations {
        let mut relation = relation;
        while let RelationSpec::Patched { spec, .. } = relation {
            relation = spec.as_ref();
        }
        if let RelationSpec::Gear { id, values, .. } = relation {
            for (index, value) in values.iter().enumerate() {
                let mut body = vec![0; 8];
                body.copy_from_slice(&value.to_le_bytes());
                extra.push(Object {
                    id: *id + 1000 + u32::try_from(index).unwrap(),
                    form: 12,
                    flags: 0,
                    body,
                });
            }
        }
    }
    extra.extend(picks.iter().map(|id| pick_object(*id)));
    let ids: Vec<u32> = occurrences.iter().map(|spec| spec.id).collect();
    let mut classes = ASSEMBLY_CLASSES;
    if unprefixed {
        for class in &mut classes[4..] {
            *class = class.strip_prefix("CLSID_").unwrap_or(class);
        }
    }
    document_of(&assembly_streams_with_classes(
        &ids,
        occurrences,
        sites,
        None,
        extra,
        None,
        &classes,
    ))
}

pub(crate) fn assembly_document_unprefixed(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
) -> Vec<u8> {
    let mut classes = ASSEMBLY_CLASSES;
    classes[1] = "JAsmReference";
    classes[2] = "JSite";
    document_of(&assembly_streams_with_classes(
        listed,
        occurrences,
        sites,
        None,
        Vec::new(),
        None,
        &classes,
    ))
}

fn assembly_streams_with_classes(
    listed: &[u32],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    structure: Option<Vec<u8>>,
    extra: Vec<Object>,
    table: Option<Vec<u8>>,
    classes: &[&str],
) -> Vec<(String, Vec<u8>)> {
    let mut collection = collection_head(3, listed.len());
    collection.extend(unnamed_bits(listed.len()));
    for id in listed {
        collection.extend_from_slice(&id.to_le_bytes());
    }
    assembly_streams_with_collection(
        collection,
        occurrences,
        sites,
        structure,
        extra,
        table,
        classes,
    )
}

/// The bytes of a references collection from the end of the frame through the
/// count: the form byte at object offset 15 and `count` at object offset 16.
fn collection_head(form: u8, count: usize) -> Vec<u8> {
    let mut body = vec![0_u8; 12];
    body[15 - 8] = form;
    put_words(&mut body, 16, &[u32::try_from(count).unwrap()]);
    body
}

/// As [`assembly_document`], with a references collection of `form` whose
/// entries store the names `listed` gives (§9.1).
pub(crate) fn assembly_document_with_names(
    form: u8,
    listed: &[(u32, Option<&[u8]>)],
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
) -> Vec<u8> {
    let mut collection = collection_head(form, listed.len());
    let mut entries = Vec::new();
    let mut bits = unnamed_bits(listed.len());
    for (index, (id, name)) in listed.iter().enumerate() {
        let text = name.map(|name| [name, &[0]].concat()).unwrap_or_default();
        if form == 1 {
            entries.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
            entries.extend_from_slice(&text);
            entries.extend_from_slice(&id.to_le_bytes());
        } else {
            if name.is_some() {
                bits[index / 8] &= !(1 << (index % 8));
            }
            entries.extend_from_slice(&id.to_le_bytes());
            if name.is_some() {
                entries.push(u8::try_from(text.len() * 4).unwrap());
            }
            entries.extend_from_slice(&text);
        }
    }
    if form != 1 {
        collection.extend(bits);
    }
    collection.extend(entries);
    document_of(&assembly_streams_with_collection(
        collection,
        occurrences,
        sites,
        None,
        Vec::new(),
        None,
        &ASSEMBLY_CLASSES,
    ))
}

fn assembly_streams_with_collection(
    collection: Vec<u8>,
    occurrences: &[OccurrenceSpec],
    sites: &[SiteSpec<'_>],
    structure: Option<Vec<u8>>,
    extra: Vec<Object>,
    table: Option<Vec<u8>>,
    classes: &[&str],
) -> Vec<(String, Vec<u8>)> {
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
    objects.extend(extra);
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
        ("PSMclustertable".to_owned(), super::cluster_table(&[0])),
        ("PSMtypetable".to_owned(), type_table(classes, &[])),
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

/// The object identifier of the reference engine.
const ENGINE: u32 = 4000;

/// One copy of an occurrence body in an embedded document (§9.17).
pub(crate) struct BodyCopySpec {
    /// The part feature, whose identifier is the body identifier.
    pub(crate) part: u32,
    /// The external reference of the embedded document.
    pub(crate) reference: u32,
    /// The node of the assembly.
    pub(crate) node: u32,
    /// The external reference that the node names.
    pub(crate) node_reference: u32,
}

/// An assembly of the one occurrence `occurrence` whose site `embedded`
/// embeds a document with the body copy `copy` of that occurrence and the
/// primary partition `partition`.
pub(crate) fn assembly_with_embedded_document(
    occurrence: &OccurrenceSpec,
    embedded: u32,
    copy: &BodyCopySpec,
    partition: Option<Vec<u8>>,
) -> Vec<u8> {
    document_of(&assembly_with_embedded_files(
        occurrence, embedded, copy, partition,
    ))
}

/// The named streams of [`assembly_with_embedded_document`].
pub(crate) fn assembly_with_embedded_files(
    occurrence: &OccurrenceSpec,
    embedded: u32,
    copy: &BodyCopySpec,
    partition: Option<Vec<u8>>,
) -> Vec<(String, Vec<u8>)> {
    use crate::layout::{external_reference, inter_part_node, weld_part_tail};

    let mut classes = ASSEMBLY_CLASSES.to_vec();
    let engine_form = u16::try_from(classes.len()).unwrap();
    classes.extend(["CLSID_JReferenceEngine", "CLSID_JInterPartNode"]);
    let mut node = vec![0_u8; 72 - 8];
    put_words(
        &mut node,
        inter_part_node::OCCURRENCE,
        &[occurrence.id, copy.node_reference],
    );
    put_words(&mut node, 68, &[occurrence.id]);
    let extra = vec![
        Object {
            id: ENGINE,
            form: engine_form,
            flags: 0,
            body: embedded.to_le_bytes().to_vec(),
        },
        Object {
            id: copy.node,
            form: engine_form + 1,
            flags: 0,
            body: node,
        },
    ];
    let sites = [occurrence.site, embedded].map(|id| SiteSpec {
        id,
        links: (id != embedded).then_some(["C:\\A\\PART.PAR", "PART.PAR"]),
        long: [None, None],
    });
    let mut files = assembly_streams_with_classes(
        &[occurrence.id],
        std::slice::from_ref(occurrence),
        &sites,
        None,
        extra,
        None,
        &classes,
    );

    let mut part = super::part_body("JMWeldMPartAssocFunction");
    part.resize(part.len() + weld_part_tail::REFERENCE, 0);
    part.extend_from_slice(&copy.reference.to_le_bytes());
    let mut reference = vec![0_u8; external_reference::UNIT];
    put_words(&mut reference, external_reference::NODE, &[copy.node]);
    put_reals(
        &mut reference,
        external_reference::ROTATION,
        &occurrence.rotation,
    );
    put_reals(
        &mut reference,
        external_reference::TRANSLATION,
        &occurrence.translation,
    );
    put_reals(&mut reference, external_reference::UNIT, &[1.0]);
    let mut objects = vec![
        Object {
            id: copy.part,
            form: 0,
            flags: 0,
            body: part,
        },
        Object {
            id: copy.reference,
            form: 1,
            flags: 0,
            body: reference,
        },
    ];
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let streams = [
        ("PSMroots", Some(Vec::new())),
        ("JSitesList", Some(Vec::new())),
        ("PSMcluster0", Some(cluster)),
        ("PSMspacemap/0x00000000", Some(map)),
        ("PSMclustertable", Some(super::cluster_table(&[0]))),
        (
            "PSMtypetable",
            Some(type_table(&["CLSID_JMPart", "CLSID_JExtRefObject"], &[])),
        ),
        ("PARASOLID/STREAM0.P_B", partition),
    ];
    files.extend(
        streams
            .into_iter()
            .filter_map(|(path, bytes)| Some((format!("JSite{embedded}/{path}"), bytes?))),
    );
    files
}

/// The `FamilyInfo` stream naming `active`.
pub(crate) fn family_info(active: &str) -> Vec<u8> {
    unit_string(active)
}

fn unit_string(name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_lp_utf16(&mut bytes, &format!("{name}\0"));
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
    family_document_with_streams(info, table, members, sites, Vec::new())
}

/// [`family_document`] with the further streams `extra`, by full path.
pub(crate) fn family_document_with_streams(
    info: Vec<u8>,
    table: Option<Vec<u8>>,
    members: &[MemberSpec<'_>],
    sites: &[SiteSpec<'_>],
    extra: Vec<(String, Vec<u8>)>,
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
    files.extend(extra);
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

/// The copies of an assembly pattern: `(first index, second index, reference
/// object)`.
pub(crate) type CopySpec = (u32, u32, u32);

/// An assembly pattern over the seed occurrence `references[0]`, whose copies
/// are the other `references`.
pub(crate) struct AssemblyPatternSpec<'a> {
    pub(crate) pattern: &'a PatternSpec<'a>,
    pub(crate) references: &'a [OccurrenceSpec],
    pub(crate) copies: &'a [CopySpec],
    /// The layout object the pattern names, or the pattern-2d object.
    pub(crate) layout: Option<u32>,
}

/// The object of the pattern, the first object of its copies and the site.
pub(crate) const PATTERN_OBJECT: u32 = 30;
const FIRST_COPY_OBJECT: u32 = 40;
pub(crate) const PATTERN_SITE: u32 = 6;

fn pattern_object_body(spec: &AssemblyPatternSpec<'_>) -> Vec<u8> {
    let mut body = vec![0_u8; 20 - 8 + 48];
    put_words(&mut body, 16, &[spec.references[0].id]);
    put_words(&mut body, 20, &[spec.layout.unwrap_or(PATTERN_2D_OBJECT)]);
    body.extend_from_slice(&u32::try_from(spec.copies.len()).unwrap().to_le_bytes());
    body.push(0);
    for copy in 0..spec.copies.len() {
        let id = FIRST_COPY_OBJECT + u32::try_from(copy).unwrap();
        body.extend_from_slice(&id.to_le_bytes());
        body.push(0x10);
        body.extend_from_slice(id.to_string().as_bytes());
        body.push(0);
    }
    body.extend_from_slice(&[0; 12]);
    body
}

fn copy_object_body(spec: &AssemblyPatternSpec<'_>, copy: CopySpec) -> Vec<u8> {
    let mut body = vec![0_u8; 40 - 8];
    put_words(&mut body, 12, &[copy.1, copy.0]);
    put_words(&mut body, 24, &[spec.references[0].id]);
    put_words(&mut body, 36, &[copy.2]);
    body
}

/// The bytes after the frame of the `CLSID_JPattern2d` object of an assembly
/// layout: the references to the sketch geometry, the anchor text and the
/// parameters 84 bytes after it.
fn layout_object_body(pattern: &PatternSpec<'_>) -> Vec<u8> {
    let mut object = vec![0_u8; 20];
    for index in 0..pattern.geometry.len() {
        let id = PATTERN_2D_OBJECT + 1 + u32::try_from(index).unwrap();
        for word in [0x10_u32, 0x8000_0000, id] {
            object.extend_from_slice(&word.to_le_bytes());
        }
    }
    object.extend_from_slice(b"JPattern2dGeomsFunction\0");
    object.resize(object.len() + 84, 0);
    push_pattern_layout(&mut object, pattern);
    object
}

/// An assembly document with a pattern: the pattern part's profile objects,
/// the references collection listing every reference, the references, one
/// site, the pattern object and its copy objects.
pub(crate) fn assembly_pattern_document(spec: &AssemblyPatternSpec<'_>) -> Vec<u8> {
    assembly_pattern_document_named(spec, |name| name)
}

/// [`assembly_pattern_document`] whose type table renames each class.
pub(crate) fn assembly_pattern_document_named(
    spec: &AssemblyPatternSpec<'_>,
    rename: fn(&'static str) -> &'static str,
) -> Vec<u8> {
    let first = u32::try_from(pattern_class_names().len()).unwrap();
    let form = |offset: u32| u16::try_from(first + offset).unwrap();
    let mut names: Vec<&'static str> = pattern_class_names().to_vec();
    names.extend([
        "References Collection Object",
        "CLSID_JAsmReference",
        "CLSID_JSite",
        "CLSID_JAsmPattern",
        "CLSID_JAsmPatternOcc",
    ]);
    let names: Vec<&str> = names.into_iter().map(rename).collect();
    let listed: Vec<u32> = spec
        .references
        .iter()
        .map(|occurrence| occurrence.id)
        .collect();
    let mut collection = collection_head(3, listed.len());
    collection.extend(unnamed_bits(listed.len()));
    for id in &listed {
        collection.extend_from_slice(&id.to_le_bytes());
    }
    let mut objects = pattern_profile_objects(spec.pattern);
    for object in &mut objects {
        if object.id == PATTERN_2D_OBJECT {
            object.body = layout_object_body(spec.pattern);
        }
    }
    objects.push(Object {
        id: COLLECTION,
        form: form(0),
        flags: 0,
        body: collection,
    });
    for occurrence in spec.references {
        objects.push(Object {
            id: occurrence.id,
            form: form(1),
            flags: 0,
            body: occurrence_body(occurrence),
        });
    }
    objects.push(Object {
        id: PATTERN_SITE,
        form: form(2),
        flags: 0,
        body: vec![0; 16],
    });
    objects.push(Object {
        id: PATTERN_OBJECT,
        form: form(3),
        flags: 0,
        body: pattern_object_body(spec),
    });
    for (index, copy) in spec.copies.iter().enumerate() {
        objects.push(Object {
            id: FIRST_COPY_OBJECT + u32::try_from(index).unwrap(),
            form: form(4),
            flags: 0,
            body: copy_object_body(spec, *copy),
        });
    }
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        ("PSMtypetable", type_table(&names, &[])),
    ])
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

pub(crate) fn plane_pick_bytes(point: [f64; 3], normal: [f64; 3]) -> Vec<u8> {
    use crate::layout::assembly_plane_pick as plane;
    let mut bytes = vec![0; plane::LEN];
    bytes[plane::MARKER..plane::MARKER + 2].copy_from_slice(&plane::MARKER_VALUE.to_le_bytes());
    bytes[plane::TAG] = plane::TAG_VALUE;
    for (at, values) in [(plane::POINT, point), (plane::NORMAL, normal)] {
        for (index, value) in values.into_iter().enumerate() {
            bytes[at + index * 8..at + (index + 1) * 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}
