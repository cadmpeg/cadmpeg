// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
use super::*;
use crate::test_support::{cluster_and_map, drawing_group, drawing_sheet, type_table, Object};

#[test]
fn selectors_preserve_name_and_millimetres() {
    for d in [0, 1] {
        for n in [0, 1] {
            let object = drawing_sheet(1, d, n, "Sheet α");
            let (cluster, map) = cluster_and_map(&[object]);
            let map = SpaceMap::parse(&map).unwrap();
            let cluster = Cluster::parse(&cluster, &map).unwrap();
            let mut losses = Vec::new();
            let (name, size) = sheet(cluster.object(1).unwrap().bytes, &mut losses);
            assert_eq!(name.as_deref(), Some("Sheet α"));
            let size = size.unwrap();
            assert!((size.width.get() - 420.0).abs() < 1e-9);
            assert!((size.height.get() - 297.0).abs() < 1e-9);
            assert_eq!(losses.len(), 1);
        }
    }
}

#[test]
fn group_order_and_missing_target_keep_resolved_sheets() {
    let objects = [
        Object {
            id: 4,
            form: 0,
            flags: 0,
            body: vec![0; 28],
        },
        drawing_sheet(1, 1, 0, "First"),
        drawing_sheet(2, 1, 1, "Second"),
        drawing_group(&[2, 99, 1]),
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &["JSheets Object", "JSheet Object", "CLSID_JSheetGroup"],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &mut ir, &mut losses);
    assert_eq!(ir.model.drawings.len(), 3);
    let DrawingDefinition::Set(set) = &ir.model.drawings[2].definition else {
        panic!("set")
    };
    assert_eq!(
        set.sheets
            .iter()
            .map(|s| s.sheet.clone())
            .collect::<Vec<_>>(),
        [id(2), id(1)]
    );
    assert_eq!(
        set.sheets[0]
            .number
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("1")
    );
    assert_eq!(
        set.sheets[1]
            .number
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("3")
    );
    assert_eq!(ir.model.drawings[0].name.as_deref(), Some("Second"));
    assert_eq!(losses.len(), 4);
}

#[test]
fn truncated_name_keeps_dimensions() {
    let mut object = drawing_sheet(1, 1, 1, "Name");
    object.body.pop();
    let (bytes, map) = cluster_and_map(&[object]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let mut losses = Vec::new();
    let (name, size) = sheet(cluster.object(1).unwrap().bytes, &mut losses);
    assert!(name.is_none());
    assert!(size.is_some());
    assert_eq!(losses.len(), 2);
}

#[test]
fn reordered_group_sets_tab_numbers() {
    let objects = [
        drawing_sheet(1, 1, 0, "Sheet1"),
        drawing_sheet(2, 1, 0, "Sheet2"),
        drawing_sheet(3, 1, 0, "Sheet3"),
        drawing_group(&[3, 1, 2]),
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let table = type_table(
        &["JSheets Object", "JSheet Object", "CLSID_JSheetGroup"],
        &[],
    );
    let types = TypeTable::parse(&table).unwrap();
    let mut ir = CadIr::empty();
    transfer(&cluster, &types, &mut ir, &mut Vec::new());
    let DrawingDefinition::Set(set) = &ir.model.drawings[3].definition else {
        panic!("set")
    };
    assert_eq!(
        set.sheets
            .iter()
            .map(|s| s.sheet.clone())
            .collect::<Vec<_>>(),
        [id(3), id(1), id(2)]
    );
    assert_eq!(
        set.sheets
            .iter()
            .map(|s| s
                .number
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str))
            .collect::<Vec<_>>(),
        [Some("1"), Some("2"), Some("3")]
    );
}

fn transfer_view(length: usize, sheets: &[u32], scale: f64) -> (CadIr, Vec<LossNote>) {
    transfer_view_form(length, sheets, scale, if length == 639 { 14 } else { 16 })
}

fn transfer_view_form(
    length: usize,
    sheets: &[u32],
    scale: f64,
    shift: usize,
) -> (CadIr, Vec<LossNote>) {
    let mut body = vec![0; length];
    if ![593, 595, 619, 639, 675].contains(&length) {
        for at in [50, 82, 114] {
            body[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
        for (at, value) in [(122, 0.2_f64), (130, 0.15), (146, scale)] {
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    if [639, 675].contains(&length) {
        let (kind, related, label) = if shift == 14 {
            (5, 7_u32, "DETAIL")
        } else {
            (4, 6_u32, "SECTION")
        };
        body[1] = kind;
        body[9..13].copy_from_slice(&related.to_le_bytes());
        body[30..34].copy_from_slice(&(shift as u32).to_le_bytes());
        let label: Vec<_> = (label.to_owned() + "\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        body[34..34 + shift].copy_from_slice(&label);
        body[34 + shift..38 + shift].copy_from_slice(&8_u32.to_le_bytes());
        for (at, value) in [
            (50, 1.0_f64),
            (82, 1.0),
            (114, 1.0),
            (122, 0.2),
            (130, 0.15),
            (146, scale),
        ] {
            body[at + shift..at + shift + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    let mut objects: Vec<_> = sheets
        .iter()
        .map(|&id| drawing_sheet(id, 1, 0, "Sheet"))
        .collect();
    objects.push(drawing_group(sheets));
    objects.push(Object {
        id: 4,
        form: 3,
        flags: 0,
        body,
    });
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).expect("space map");
    let cluster = Cluster::parse(&bytes, &map).expect("cluster");
    let table = type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JDrawingView3d",
        ],
        &[],
    );
    let types = TypeTable::parse(&table).expect("type table");
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &mut ir, &mut losses);
    (ir, losses)
}

fn loss_count(losses: &[LossNote], code: &str) -> usize {
    losses
        .iter()
        .filter(|loss| {
            cadmpeg_core::serde_erase::json::to_value(loss)
                .expect("loss JSON")
                .to_string()
                .contains(code)
        })
        .count()
}

#[test]
fn fixed_view_preserves_scale_and_sheet_position() {
    for (length, scale) in [623, 655, 659, 673, 691, 695, 709, 711]
        .into_iter()
        .flat_map(|length| [1.0, 0.5, 0.2].map(|scale| (length, scale)))
    {
        let (ir, losses) = transfer_view(length, &[1], scale);
        assert_eq!(loss_count(&losses, "drawing.view-prefix-assumed"), 1);
        assert_eq!(loss_count(&losses, "drawing.view-form-unread"), 0);
        let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
            panic!("sheet");
        };
        assert_eq!(sheet.items.len(), 1);
        assert_eq!(sheet.items[0].drawing, id(4));
        assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
        let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
            panic!("view");
        };
        assert_eq!(view.scale, PositiveReal::new(scale));
        assert!(view.direction.is_none());
        assert!(view.x_direction.is_none());
        assert!(view.derivation.is_none());
        assert!(view.shows.is_empty());
        for field in [
            "direction",
            "x-direction",
            "derivation",
            "projection",
            "model",
        ] {
            assert_eq!(
                loss_count(&losses, &format!("drawing.view-{field}-unread")),
                1
            );
        }
    }
}

#[test]
fn short_view_keeps_identity_without_shifted_fields() {
    for length in [593, 595, 619] {
        let (ir, losses) = transfer_view(length, &[1], 1.0);
        let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
            panic!("view");
        };
        assert!(view.scale.is_none());
        let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
            panic!("sheet");
        };
        assert!(sheet.items[0].position.is_none());
        assert_eq!(loss_count(&losses, "drawing.view-form-unread"), 1);
    }
}

#[test]
fn two_sheets_keep_view_without_an_assumed_owner() {
    let (ir, losses) = transfer_view(623, &[1, 2], 0.5);
    for record in &ir.model.drawings[..2] {
        let DrawingDefinition::Sheet(sheet) = &record.definition else {
            panic!("sheet");
        };
        assert!(sheet.items.is_empty());
    }
    assert!(matches!(
        ir.model.drawings[2].definition,
        DrawingDefinition::View(_)
    ));
    assert_eq!(loss_count(&losses, "drawing.view-owner-unread"), 1);
}

#[test]
fn shifted_views_preserve_scale_and_position() {
    for (length, shift) in [(639, 14), (639, 16), (675, 14), (675, 16)] {
        for scale in [0.2, 0.5, 1.0, 2.0] {
            let (ir, losses) = transfer_view_form(length, &[1], scale, shift);
            let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
                panic!("view")
            };
            assert_eq!(view.scale, PositiveReal::new(scale));
            let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
                panic!("sheet")
            };
            assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
            assert_eq!(loss_count(&losses, "drawing.view-form-unread"), 0);
        }
    }
}

#[test]
fn shifted_selector_rejects_unknown_and_truncated_labels() {
    for (kind, related, label, shift) in [(5, 7_u32, "DETAIL", 14), (4, 6, "SECTION", 16)] {
        let mut body = vec![0; 180];
        body[1] = kind;
        body[9..13].copy_from_slice(&related.to_le_bytes());
        body[30..34].copy_from_slice(&(shift as u32).to_le_bytes());
        let label: Vec<_> = (label.to_owned() + "\0")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        body[34..34 + shift].copy_from_slice(&label);
        body[34 + shift..38 + shift].copy_from_slice(&8_u32.to_le_bytes());
        for at in [50, 82, 114] {
            body[at + shift..at + shift + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
        assert!(shifted_view(&body).is_some());
        assert!(shifted_view(&body[..34 + shift]).is_none());
        body[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(shifted_view(&body).is_none());
    }
}
