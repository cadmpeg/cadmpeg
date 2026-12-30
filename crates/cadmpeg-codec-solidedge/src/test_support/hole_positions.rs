// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::layout::{hole_prop_data, hole_slots, jdim_kind_header, object_frame};

pub(crate) fn named_depth_document(
    props: HoleProps,
    frame: &ProfileFrame,
    members: &[Member2d],
    depth: Slot,
) -> Vec<u8> {
    let mut classes = DRESSUP_CLASSES.to_vec();
    classes.push("Name Manager object");
    let mut extra = profile_group(EXTENT_SET, frame, 1, 200, members);
    let mut value = slot_object(700, depth).unwrap();
    match depth {
        Slot::Double(_) => {
            value.body.extend_from_slice(&1_u16.to_le_bytes());
            value.body.extend_from_slice(&0_u16.to_le_bytes());
        }
        Slot::Dim(_) => value.body[jdim_kind_header::KIND - object_frame::LEN] = 1,
        _ => panic!("expected a length value object"),
    }
    extra.push(value);
    let mut manager = 1_u32.to_le_bytes().to_vec();
    manager.extend_from_slice(&700_u32.to_le_bytes());
    let name = "StartDepth";
    manager.extend_from_slice(
        &u32::try_from(name.encode_utf16().count())
            .unwrap()
            .to_le_bytes(),
    );
    manager.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    for word in [2_u32, 1, 10, 0, 0] {
        manager.extend_from_slice(&word.to_le_bytes());
    }
    manager.push(1);
    extra.push(Object {
        id: 701,
        form: 20,
        flags: 0,
        body: manager,
    });
    slotted_document(
        "JMHoleFunction",
        &[(68, EXTENT_SET + 1), (hole_slots::DEPTH, 700)],
        extra,
        &[
            (96, Dress::Props(props)),
            (208, Dress::Value(Slot::Double(13.0))),
            (236, Dress::Value(Slot::Double(3.0))),
        ],
        &classes,
    )
}

pub(crate) fn reproject_positions(
    ir: &mut CadIr,
    frame: &ProfileFrame,
    members: &[Member2d],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut body = part_body("JMHoleFunction");
    let end = body.len();
    body.resize(end + hole_slots::DEPTH + 4, 0);
    for (after, id) in [(68, 101_u32), (96, 400), (208, 401), (236, 402)] {
        body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
    }
    let mut props = vec![0_u8; 80 - 8];
    put_reals(&mut props, hole_prop_data::DIAMETER, &[0.004]);
    put_reals(&mut props, hole_prop_data::DEPTH, &[0.005]);
    let mut objects = profile_group(EXTENT_SET, frame, 1, 200, members);
    objects.extend([
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body,
        },
        Object {
            id: 400,
            form: 18,
            flags: 0,
            body: props,
        },
        slot_object(401, Slot::Double(13.0)).unwrap(),
        slot_object(402, Slot::Double(3.0)).unwrap(),
    ]);
    objects.sort_by_key(|object| object.id);
    let (bytes, map) = cluster_and_map(&objects);
    let maps = [(0, crate::psm::SpaceMap::parse(&map).unwrap())];
    let cluster = crate::psm::Cluster::parse_many(&bytes, &maps).unwrap();
    let types = crate::psm::TypeTable::parse(&type_table(&DRESSUP_CLASSES, &[])).unwrap();
    let listed = [crate::feature_list::Listed {
        object: 10,
        kind: crate::feature_list::Kind::Function(Some("JMHoleFunction".to_owned())),
        suppressed: None,
    }];
    let mut losses = Vec::new();
    crate::dressup::project(&cluster, &types, &listed, ir, &mut losses);
    losses
}
