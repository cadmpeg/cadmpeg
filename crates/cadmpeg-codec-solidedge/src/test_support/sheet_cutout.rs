// SPDX-License-Identifier: Apache-2.0
//! Synthetic sheet-metal cutouts after a base tab.

use super::{
    cluster_and_map, cluster_table, document, navigator_body, part_body_with_profile,
    profile_group, put_words, slot_object, type_table, Member2d, Object, ProfileFrame, Slot,
    EXTENT_CLASSES,
};

/// The object identifier of the base tab, which the navigator lists first.
const BASE_TAB: u32 = 9;
/// The object identifier of the cutout.
const CUTOUT: u32 = 10;

/// The first of the slot objects of the base tab and of the cutout.
const BASE_SLOT: u32 = 400;
const CUTOUT_SLOT: u32 = 410;

const FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

/// Store each slot object and its identifier at its distance from `end`.
fn store(body: &mut [u8], end: usize, first: u32, slots: &[(usize, Slot)], out: &mut Vec<Object>) {
    for (index, &(after, slot)) in slots.iter().enumerate() {
        let id = first + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, slot) {
            let at = end + after;
            body[at..at + 4].copy_from_slice(&id.to_le_bytes());
            out.push(object);
        }
    }
}

/// A part with a base tab of state word `base` and a through-all cutout of
/// function `function` and `count` circular profiles, whose slot 352 bytes
/// after the function name names `option`. The slot moves by 20 bytes for each
/// further profile. `None` leaves out the base tab.
pub(crate) fn sheet_cutout_document(
    function: &str,
    count: usize,
    option: Slot,
    base: Option<u32>,
) -> Vec<u8> {
    let mut objects: Vec<Object> = [(1, 0), (2, 0), (3, 0), (7, 3), (300, 13)]
        .into_iter()
        .map(|(id, form)| Object {
            id,
            form,
            flags: 0,
            body: vec![0; 8],
        })
        .collect();
    let mut listed = Vec::new();
    if let Some(state) = base {
        listed.push(BASE_TAB);
        let mut body = part_body_with_profile("JMBaseTabFunction", 72, 4101);
        let end = body.len() - 76;
        body.resize(end + 132, 0);
        put_words(&mut body, 8, &[state]);
        store(
            &mut body,
            end,
            BASE_SLOT,
            &[(100, Slot::Double(0.002)), (128, Slot::Double(2.0))],
            &mut objects,
        );
        objects.push(Object {
            id: BASE_TAB,
            form: 1,
            flags: 0,
            body,
        });
        let outline = [Member2d::Circle([0.0, 0.0, 0.1])];
        objects.extend(profile_group(4100, &FRAME, 1, 4200, &outline));
    }
    listed.push(CUTOUT);
    let mut body = part_body_with_profile(function, 72, 1001);
    let end = body.len() - 76;
    let shift = 20 * (count - 1);
    body.resize(end + shift + 356, 0);
    for index in 0..count {
        let set = 1000 + 100 * u32::try_from(index).unwrap();
        let at = end + 72 + 20 * index;
        body[at..at + 4].copy_from_slice(&(set + 1).to_le_bytes());
        let x = f64::from(u32::try_from(index).unwrap()) * 0.01;
        let hole = [Member2d::Circle([x, 0.0, 0.001])];
        objects.extend(profile_group(set, &FRAME, 1, set + 50, &hole));
    }
    store(
        &mut body,
        end + shift,
        CUTOUT_SLOT,
        &[
            (100, Slot::Double(16.0)),
            (128, Slot::Double(2.0)),
            (352, option),
        ],
        &mut objects,
    );
    objects.push(Object {
        id: CUTOUT,
        form: 1,
        flags: 0,
        body,
    });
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
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&EXTENT_CLASSES, &[])),
    ])
}
