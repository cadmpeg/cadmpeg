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
        objects.push(Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body_with_profile(function, after, 101),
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
        ("PSMtypetable", type_table(&SKETCH_CLASSES, &[])),
    ])
}
