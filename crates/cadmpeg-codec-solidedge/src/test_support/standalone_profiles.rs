// SPDX-License-Identifier: Apache-2.0

use super::*;

pub(crate) fn standalone_profile_document(list_class: u16, member_class: u16) -> Vec<u8> {
    standalone_profile_with_consumer(list_class, member_class, false)
}

pub(crate) fn standalone_profile_with_consumer(
    list_class: u16,
    member_class: u16,
    consumer: bool,
) -> Vec<u8> {
    standalone_profile_with_function(
        list_class,
        member_class,
        consumer.then_some(("JMProtrusionFunction", 72)),
    )
}

/// A listed profile (object 101) and, when given, a part (object 10) whose
/// function names it at the given offset after the function name.
pub(crate) fn standalone_profile_with_function(
    list_class: u16,
    member_class: u16,
    consumer: Option<(&str, usize)>,
) -> Vec<u8> {
    standalone_profile_with_slots(list_class, member_class, consumer, &[])
}

/// The class names of [`standalone_base_tab`], by form.
const BASE_TAB_CLASSES: [&str; 16] = [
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
    "Double Value Object",
];

/// [`standalone_profile_with_function`] with a `JMBaseTabFunction` part
/// whose profile slot names the listed profile, and whose thickness slot
/// (name end + 100) and side slot (name end + 128) name `Double Value
/// Object`s with `thickness` and `side`.
pub(crate) fn standalone_base_tab(
    list_class: u16,
    member_class: u16,
    thickness: f64,
    side: f64,
) -> Vec<u8> {
    standalone_profile_with_slots(
        list_class,
        member_class,
        Some(("JMBaseTabFunction", 72)),
        &[(100, thickness), (128, side)],
    )
}

/// The listed profile document; `doubles` are (offset after the function
/// name, value) pairs of `Double Value Object` slots of the part.
fn standalone_profile_with_slots(
    list_class: u16,
    member_class: u16,
    consumer: Option<(&str, usize)>,
    doubles: &[(usize, f64)],
) -> Vec<u8> {
    let frame = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut objects = profile_group(
        100,
        &frame,
        1,
        200,
        &[Member2d::Line([0.0, 0.0, 0.01, 0.0])],
    );
    objects
        .iter_mut()
        .find(|object| object.id == 102)
        .unwrap()
        .form = list_class;
    objects
        .iter_mut()
        .find(|object| object.id == 200)
        .unwrap()
        .form = member_class;
    objects.push(Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    });
    let listed = if consumer.is_some() {
        vec![101, 10]
    } else {
        vec![101]
    };
    if let Some((function, after)) = consumer {
        let mut body = part_body_with_profile(function, after, 101);
        let end = body.len() - after - 4;
        for (index, (offset, value)) in doubles.iter().enumerate() {
            let id = 400 + u32::try_from(index).unwrap();
            let at = end + offset;
            if body.len() < at + 4 {
                body.resize(at + 4, 0);
            }
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            objects.push(Object {
                id,
                form: 15,
                flags: 0,
                body: value.to_le_bytes().to_vec(),
            });
        }
        objects.push(Object {
            id: 10,
            form: 1,
            flags: 0,
            body,
        });
    }
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body([1, 2, 3], &listed),
    });
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        (
            "PSMtypetable",
            if doubles.is_empty() {
                type_table(&SKETCH_CLASSES, &[])
            } else {
                type_table(&BASE_TAB_CLASSES, &[])
            },
        ),
    ])
}

/// The profile groups `groups` and a protrusion (object 10) that names
/// `profiles` in a run (§5.3). The navigator lists the profile `listed`, when
/// given, before the protrusion. The type table names its forms `classes`.
pub(crate) fn protrusion_of_profiles(
    listed: Option<u32>,
    profiles: &[u32],
    groups: Vec<Vec<Object>>,
    classes: &[&str],
) -> Vec<u8> {
    let mut body = part_body_with_profile("JMProtrusionFunction", 72, profiles[0]);
    for profile in &profiles[1..] {
        body.resize(body.len() + 16, 0);
        body.extend_from_slice(&profile.to_le_bytes());
    }
    let mut objects: Vec<Object> = groups.into_iter().flatten().collect();
    objects.push(Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    });
    objects.push(Object {
        id: 10,
        form: 1,
        flags: 0,
        body,
    });
    let entries: Vec<u32> = listed.into_iter().chain([10]).collect();
    objects.push(Object {
        id: 5000,
        form: 4,
        flags: 0,
        body: navigator_body([1, 2, 3], &entries),
    });
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        ("PSMtypetable", type_table(classes, &[])),
    ])
}
