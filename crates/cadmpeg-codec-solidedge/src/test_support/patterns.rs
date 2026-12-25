// SPDX-License-Identifier: Apache-2.0
//! Synthetic pattern and mirror documents (`docs/formats/solidedge.md` §8).

use super::{
    cluster_and_map, document, navigator_body, part_body, part_body_with_profile, profile_group,
    put_reals, put_words, type_table, Member2d, Object, ProfileFrame, DRESSUP_CLASSES,
};

/// The class names of a pattern document, by form.
const PATTERN_CLASSES: [&str; 21] = [
    DRESSUP_CLASSES[0],
    DRESSUP_CLASSES[1],
    DRESSUP_CLASSES[2],
    DRESSUP_CLASSES[3],
    DRESSUP_CLASSES[4],
    DRESSUP_CLASSES[5],
    DRESSUP_CLASSES[6],
    DRESSUP_CLASSES[7],
    DRESSUP_CLASSES[8],
    DRESSUP_CLASSES[9],
    DRESSUP_CLASSES[10],
    DRESSUP_CLASSES[11],
    DRESSUP_CLASSES[12],
    DRESSUP_CLASSES[13],
    DRESSUP_CLASSES[14],
    DRESSUP_CLASSES[15],
    DRESSUP_CLASSES[16],
    DRESSUP_CLASSES[17],
    DRESSUP_CLASSES[18],
    DRESSUP_CLASSES[19],
    "CLSID_JPattern2d",
];

/// The GUID that precedes the pattern parameters, in stored byte order.
const PATTERN_GUID: [u8; 16] = [
    0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5, 0x3b,
];

/// The seed feature, the pattern group and the fast-pattern part.
const SEED: u32 = 10;
/// The second seed feature of a mirror of two seeds.
const SECOND_SEED: u32 = 13;
const GROUP: u32 = 11;
const FAST_PART: u32 = 12;
/// The profile group of the fast-pattern part, and its first member.
const PATTERN_SET: u32 = 100;
const FIRST_MEMBER: u32 = 200;
/// The mirror plane object.
const PLANE: u32 = 20;
/// The form of `CLSID_JPattern2d` in [`PATTERN_CLASSES`].
const PATTERN_2D_FORM: u16 = 20;
/// Bytes of a group object, the frame included.
const GROUP_LEN: usize = 341;

/// A pattern group. The seed feature is object 10 and the group is object 11.
pub(crate) struct PatternSpec<'a> {
    pub(crate) frame: &'a ProfileFrame,
    /// The seed identifier the group stores.
    pub(crate) seed: u32,
    /// The pattern kind word.
    pub(crate) kind: u32,
    pub(crate) counts: [u32; 2],
    pub(crate) steps: [f64; 2],
    /// The curves the pattern references, in order, after the pattern member.
    pub(crate) geometry: &'a [Member2d],
    /// Whether the parameter GUID is present.
    pub(crate) guid: bool,
}

/// Appends the 50-byte record that states the kind, counts and steps.
pub(super) fn push_pattern_layout(object: &mut Vec<u8>, spec: &PatternSpec<'_>) {
    let base = object.len();
    object.resize(base + 50, 0);
    object[base + 14..base + 18].copy_from_slice(&spec.kind.to_le_bytes());
    object[base + 26..base + 30].copy_from_slice(&spec.counts[0].to_le_bytes());
    object[base + 30..base + 34].copy_from_slice(&spec.counts[1].to_le_bytes());
    object[base + 34..base + 42].copy_from_slice(&spec.steps[0].to_le_bytes());
    object[base + 42..base + 50].copy_from_slice(&spec.steps[1].to_le_bytes());
}

/// The bytes after the frame of a `CLSID_JPattern2d` object that references
/// `references` objects by triples.
fn pattern_2d_body(spec: &PatternSpec<'_>) -> Vec<u8> {
    let mut object = vec![0_u8; 8 + 20];
    for index in 0..spec.geometry.len() {
        let id = FIRST_MEMBER + 1 + u32::try_from(index).unwrap();
        for word in [0x10_u32, 0x8000_0000, id] {
            object.extend_from_slice(&word.to_le_bytes());
        }
    }
    if spec.guid {
        object.extend_from_slice(&PATTERN_GUID);
    }
    push_pattern_layout(&mut object, spec);
    object.split_off(8)
}

fn group_body() -> Vec<u8> {
    vec![0_u8; GROUP_LEN - 8]
}

/// The document of `objects` plus the seed feature, the group `group` and the
/// base planes, whose navigator lists the seed and the group.
fn assemble(group: Vec<u8>, extra: Vec<Object>) -> Vec<u8> {
    assemble_listed(group, extra, &[SEED, GROUP])
}

/// As [`assemble`], with a navigator that lists `listed`.
fn assemble_listed(group: Vec<u8>, extra: Vec<Object>, listed: &[u32]) -> Vec<u8> {
    assemble_with_classes(group, extra, listed, &PATTERN_CLASSES)
}

/// As [`assemble_listed`], with the class names `classes`.
fn assemble_with_classes(
    group: Vec<u8>,
    mut extra: Vec<Object>,
    listed: &[u32],
    classes: &[&str],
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
        id: SEED,
        form: 1,
        flags: 0,
        body: part_body("JMProtrusionFunction"),
    });
    objects.push(Object {
        id: GROUP,
        form: 2,
        flags: 0,
        body: group,
    });
    objects.push(Object {
        id: 7,
        form: 3,
        flags: 0,
        body: vec![0; 8],
    });
    if listed.contains(&SECOND_SEED) {
        objects.push(Object {
            id: SECOND_SEED,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        });
    }
    let mut listed = listed.to_vec();
    if !listed.contains(&PLANE) && extra.iter().any(|object| object.id == PLANE) {
        listed.push(PLANE);
    }
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body([1, 2, 3], &listed),
    });
    objects.append(&mut extra);
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        ("PSMtypetable", type_table(classes, &[])),
    ])
}

/// The profile objects of a pattern: the profile group of the pattern part,
/// whose first member is the `CLSID_JPattern2d` object [`FIRST_MEMBER`].
pub(super) fn pattern_profile_objects(spec: &PatternSpec<'_>) -> Vec<Object> {
    let mut members = vec![Member2d::Constraint];
    members.extend(spec.geometry.iter().map(|member| match member {
        Member2d::Line(values) => Member2d::Line(*values),
        Member2d::Arc(values) => Member2d::Arc(*values),
        Member2d::DirectedArc(values, direction) => Member2d::DirectedArc(*values, *direction),
        _ => panic!("a pattern references lines and arcs"),
    }));
    let mut extra = profile_group(PATTERN_SET, spec.frame, 1, FIRST_MEMBER, &members);
    // The first member stands for the pattern object.
    for object in &mut extra {
        if object.id == FIRST_MEMBER {
            object.form = PATTERN_2D_FORM;
            object.body = pattern_2d_body(spec);
        }
    }
    extra
}

/// The class names of a pattern document, by form, and the identifier of the
/// pattern object.
pub(super) const fn pattern_class_names() -> [&'static str; 21] {
    PATTERN_CLASSES
}

/// The identifier of the `CLSID_JPattern2d` object of [`pattern_profile_objects`].
pub(super) const PATTERN_2D_OBJECT: u32 = FIRST_MEMBER;

/// A document with a pattern group over the seed feature.
pub(crate) fn pattern_document(spec: &PatternSpec<'_>) -> Vec<u8> {
    let mut group = group_body();
    put_words(&mut group, 106, &[FAST_PART]);
    put_words(&mut group, 337, &[spec.seed]);
    let mut extra = pattern_profile_objects(spec);
    extra.push(Object {
        id: FAST_PART,
        form: 1,
        flags: 0,
        body: part_body_with_profile("JMFastPatternFunction", 68, PATTERN_SET + 1),
    });
    assemble(group, extra)
}

/// As [`pattern_document`], in the older group form with its later slots. The
/// pattern object has the class `class` and stores its parameters 8 bytes
/// earlier (§8.1).
pub(crate) fn older_pattern_document(spec: &PatternSpec<'_>, class: &str) -> Vec<u8> {
    let mut group = vec![0_u8; 343 - 8];
    put_words(&mut group, 107, &[FAST_PART]);
    put_words(&mut group, 339, &[spec.seed]);
    let mut extra = pattern_profile_objects(spec);
    for object in &mut extra {
        if object.id == PATTERN_2D_OBJECT {
            // The parameters are the last 50 bytes; their first 8 are unstated.
            let start = object.body.len() - 50;
            object.body.drain(start..start + 8);
            object.body.extend_from_slice(&[0; 8]);
        }
    }
    extra.push(Object {
        id: FAST_PART,
        form: 1,
        flags: 0,
        body: part_body_with_profile("JMFastPatternFunction", 68, PATTERN_SET + 1),
    });
    let mut classes = PATTERN_CLASSES;
    classes[usize::from(PATTERN_2D_FORM)] = class;
    assemble_with_classes(group, extra, &[SEED, GROUP], &classes)
}

/// A mirror group.
pub(crate) struct MirrorSpec<'a> {
    /// The seed count the group stores.
    pub(crate) count: u32,
    /// The seed identifiers stored from offset 96. Object 13 is a listed
    /// feature as well as object 10.
    pub(crate) seeds: &'a [u32],
    /// The point and normal of the plane object, in metres, or `None` for a
    /// group that names no plane.
    pub(crate) plane: Option<([f64; 3], [f64; 3])>,
}

/// A document with a mirror group over the seed feature.
pub(crate) fn mirror_document(spec: &MirrorSpec<'_>) -> Vec<u8> {
    let listed: &[u32] = if spec.seeds.contains(&SECOND_SEED) {
        &[SEED, SECOND_SEED, GROUP]
    } else {
        &[SEED, GROUP]
    };
    mirror_document_listing(spec, listed)
}

/// As [`mirror_document`], with a navigator that lists `listed`.
pub(crate) fn mirror_document_listing(spec: &MirrorSpec<'_>, listed: &[u32]) -> Vec<u8> {
    let mut group = group_body();
    put_words(&mut group, 92, &[spec.count]);
    put_words(&mut group, 96, spec.seeds);
    let mut extra = Vec::new();
    if let Some((point, normal)) = spec.plane {
        let at = 325 + 4 * usize::try_from(spec.count).unwrap();
        put_words(&mut group, at, &[PLANE]);
        let mut body = vec![0_u8; 61 - 8];
        put_reals(&mut body, 13, &point);
        put_reals(&mut body, 37, &normal);
        extra.push(Object {
            id: PLANE,
            form: 0,
            flags: 0,
            body,
        });
    }
    assemble_listed(group, extra, listed)
}

pub(crate) fn fast_mirror_document(seed: u32, part_form: u16, plane_form: u16) -> Vec<u8> {
    let mut group = group_body();
    put_words(&mut group, 106, &[FAST_PART]);
    put_words(&mut group, 337, &[seed]);
    let mut plane = vec![0; 61 - 8];
    put_reals(&mut plane, 13, &[0.02, 0.0, 0.0]);
    put_reals(&mut plane, 37, &[1.0, 0.0, 0.0]);
    assemble(
        group,
        vec![
            Object {
                id: FAST_PART,
                form: part_form,
                flags: 0,
                body: part_body_with_profile("JMFastMirrorFunction", 68, PLANE),
            },
            Object {
                id: PLANE,
                form: plane_form,
                flags: 0,
                body: plane,
            },
        ],
    )
}

/// The mirror of [`mirror_of_mirror_document`] that names feature copies.
pub(crate) const SECOND_MIRROR: u32 = 14;
/// The first of the feature copies of [`mirror_of_mirror_document`]. The
/// copy of seed `k` is this identifier plus `k`.
pub(crate) const FIRST_COPY: u32 = 30;
/// The copy list of the first mirror of [`mirror_of_mirror_document`].
const COPY_LIST: u32 = 15;

/// Build a mirror copy-list group following the §8.3 result-group grammar:
/// `[count, 1, 1, 1]`, counted `OccFor<seed_id>\0` names, and a form-3 part list.
pub(crate) fn mirror_copy_list_body(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut list = vec![0_u8; 48];
    list[32..36].copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for word in [36, 40, 44] {
        list[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    for (index, &(seed_id, _)) in entries.iter().enumerate() {
        let name = format!("OccFor{seed_id}\0");
        list.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
        list.extend_from_slice(name.as_bytes());
        list.extend_from_slice(&1_u32.to_le_bytes());
        if index + 1 < entries.len() {
            list.extend_from_slice(&1_u32.to_le_bytes());
        }
    }
    list.push(3);
    list.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    list.resize(list.len() + entries.len().div_ceil(8), 0);
    for &(_, copy_id) in entries {
        list.extend_from_slice(&copy_id.to_le_bytes());
        list.push(4);
        list.push(0);
    }
    list
}

/// The body of a mirror group with `seeds` about [`PLANE`], which names the
/// copy list `copies`.
fn mirror_body(seeds: &[u32], copies: u32) -> Vec<u8> {
    let mut group = group_body();
    let shift = 4 * seeds.len();
    put_words(&mut group, 92, &[u32::try_from(seeds.len()).unwrap()]);
    put_words(&mut group, 96, seeds);
    put_words(&mut group, 106 + shift, &[copies]);
    let name = b"JMMirrorCopyFunction\0";
    put_words(
        &mut group,
        232 + shift,
        &[u32::try_from(name.len()).unwrap()],
    );
    let name_at = 236 + shift - 8;
    group[name_at..name_at + name.len()].copy_from_slice(name);
    put_words(&mut group, 325 + shift, &[PLANE]);
    group
}

/// A document with two mirror groups. Object 11 mirrors `first_seeds` and
/// names a copy list of class form `list_form` that names one unlisted part
/// for each seed. Object 14 mirrors `second_seeds`. The navigator lists
/// `listed`.
pub(crate) fn mirror_of_mirror_document(
    first_seeds: &[u32],
    second_seeds: &[u32],
    list_form: u16,
    listed: &[u32],
) -> Vec<u8> {
    let copies = (FIRST_COPY..).take(first_seeds.len()).collect::<Vec<_>>();
    let entries: Vec<(u32, u32)> = first_seeds
        .iter()
        .copied()
        .zip(copies.iter().copied())
        .collect();
    let list = mirror_copy_list_body(&entries);
    let mut plane = vec![0; 61 - 8];
    put_reals(&mut plane, 13, &[0.02, 0.0, 0.0]);
    put_reals(&mut plane, 37, &[1.0, 0.0, 0.0]);
    let mut extra = vec![
        Object {
            id: SECOND_MIRROR,
            form: 2,
            flags: 0,
            body: mirror_body(second_seeds, 0),
        },
        Object {
            id: COPY_LIST,
            form: list_form,
            flags: 0,
            body: list,
        },
        Object {
            id: PLANE,
            form: 0,
            flags: 0,
            body: plane,
        },
    ];
    extra.extend(copies.into_iter().map(|id| Object {
        id,
        form: 1,
        flags: 0,
        body: part_body("JMCutoutFunction"),
    }));
    assemble_listed(mirror_body(first_seeds, COPY_LIST), extra, listed)
}
