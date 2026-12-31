// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
use cadmpeg_ir::CadIr;

use super::{
    dvo_payload, neutral_errors, nm_payload, param_named, push_counted_utf16, run_cluster_project,
    NmOwner,
};
use crate::loss::SolidEdgeLossCode;

const CLASSES: [&str; 2] = ["Name Manager object", "Double Value Object"];

fn unowned_payload(entries: &[(u32, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for (id, name) in entries {
        out.extend_from_slice(&id.to_le_bytes());
        push_counted_utf16(&mut out, name);
    }
    out
}

fn names(ir: &CadIr) -> Vec<&str> {
    ir.design
        .parameters
        .iter()
        .filter_map(|parameter| parameter.name.as_ref())
        .map(NonBlankString::as_str)
        .collect()
}

fn number(ir: &CadIr, name: &str) -> f64 {
    match param_named(ir, name).value {
        Some(ParameterValue::Number(value)) => value.get(),
        _ => f64::NAN,
    }
}

fn unread_tables(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    let code = SolidEdgeLossCode::ParametersUnread.note("").code;
    losses.iter().filter(|loss| loss.code == code).count()
}

#[test]
fn a_table_without_owners_states_its_variables() {
    let nm = unowned_payload(&[
        (20, "MaterialThickness"),
        (21, "MaterialThickness_"),
        (22, "PhysicalProperties_Density"),
        (23, "PhysicalProperties_Density_"),
        (24, "Lone_"),
        (25, "Width"),
        (26, "Width_"),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.003, 1, 0x001D)),
        (1, 21, dvo_payload(0.003, 1, 0x0011)),
        (1, 22, dvo_payload(1234.0, 16, 0x001D)),
        (1, 23, dvo_payload(1234.0, 16, 0x0011)),
        (1, 24, dvo_payload(0.007, 1, 0x001D)),
        (1, 25, dvo_payload(0.008, 1, 0x001D)),
        (1, 26, dvo_payload(0.009, 1, 0x001D)),
    ];
    let (ir, losses) = run_cluster_project(&CLASSES, &objects);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    assert_eq!(
        names(&ir),
        ["MaterialThickness", "Lone_", "Width", "Width_"]
    );
    assert!((number(&ir, "MaterialThickness") - 3.0).abs() < 1e-9);
    assert!((number(&ir, "Lone_") - 7.0).abs() < 1e-9);
    assert!(ir.design.parameters.iter().all(|p| p.owner.is_none()));
    assert_eq!(unread_tables(&losses), 0);
}

#[test]
fn a_profile_plane_owner_does_not_end_the_table() {
    let nm = nm_payload(&[
        (20, "before", NmOwner::None),
        (
            21,
            "plane",
            NmOwner::ProfilePlane(700, [2, 2, 2, 41, 6, 1, 2, 123]),
        ),
        (22, "after", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.011, 1, 0x000F)),
        (1, 21, dvo_payload(0.012, 1, 0x000F)),
        (1, 22, dvo_payload(0.013, 1, 0x000F)),
    ];
    let (ir, losses) = run_cluster_project(&CLASSES, &objects);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    for (name, value) in [("before", 11.0), ("plane", 12.0), ("after", 13.0)] {
        assert!((number(&ir, name) - value).abs() < 1e-9, "{name}");
    }
    assert_eq!(unread_tables(&losses), 0);
}

#[test]
fn a_profile_plane_owner_names_its_feature() {
    let feature = crate::feature_list::feature_id(700);
    let mut bytes = vec![0_u8; 8];
    bytes.extend(nm_payload(&[(
        21,
        "plane",
        NmOwner::ProfilePlane(700, [0; 8]),
    )]));
    let table = super::super::parse_name_manager(&bytes);
    assert!(table.unread.is_none());
    assert_eq!(
        super::super::feature_owner(&table.entries[0].owner, &[feature.clone()].into()),
        Some(ParameterOwner::Feature(feature))
    );
}

#[test]
fn an_unknown_owner_keeps_the_entries_before_it() {
    let mut nm = nm_payload(&[
        (20, "read", NmOwner::Feature(700, 1, 2)),
        (21, "unknown", NmOwner::None),
    ]);
    let tag = nm.len() - 5;
    nm[tag..tag + 4].copy_from_slice(&9_u32.to_le_bytes());
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.011, 1, 0x000F)),
        (1, 21, dvo_payload(0.012, 1, 0x000F)),
    ];
    let (ir, losses) = run_cluster_project(&CLASSES, &objects);
    assert_eq!(names(&ir), ["read"]);
    assert_eq!(unread_tables(&losses), 1);
}
