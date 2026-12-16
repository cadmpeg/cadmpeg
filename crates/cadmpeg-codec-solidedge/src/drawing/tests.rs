// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
use super::*;
use crate::test_support::{
    break_stream, cluster_and_map, document, drawing_group, drawing_sheet, type_table, Object,
};
use crate::SolidEdgeCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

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
    transfer_view_at(length, sheets, scale, 0.2)
}

fn transfer_view_at(length: usize, sheets: &[u32], scale: f64, x: f64) -> (CadIr, Vec<LossNote>) {
    transfer_view_form_at(
        length,
        sheets,
        scale,
        if length == 639 { 14 } else { 16 },
        x,
    )
}

fn transfer_view_form(
    length: usize,
    sheets: &[u32],
    scale: f64,
    shift: usize,
) -> (CadIr, Vec<LossNote>) {
    transfer_view_form_at(length, sheets, scale, shift, 0.2)
}

fn transfer_view_form_at(
    length: usize,
    sheets: &[u32],
    scale: f64,
    shift: usize,
    x: f64,
) -> (CadIr, Vec<LossNote>) {
    let mut body = vec![0; length];
    body[34..38].copy_from_slice(&8_u32.to_le_bytes());
    if ![593, 595, 619, 639, 675].contains(&length) {
        for at in [50, 82, 114] {
            body[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
        for (at, value) in [(122, x), (130, 0.15), (146, scale)] {
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    if [639, 675].contains(&length) {
        let (kind, related) = if shift == 14 { (5, 7_u32) } else { (4, 6_u32) };
        body[1] = kind;
        body[9..13].copy_from_slice(&related.to_le_bytes());
        body[30..34].copy_from_slice(&u32::try_from(shift).expect("label size").to_le_bytes());
        for at in (34..34 + shift - 2).step_by(2) {
            body[at..at + 2].copy_from_slice(&u16::from(b'Q').to_le_bytes());
        }
        body[34 + shift..38 + shift].copy_from_slice(&8_u32.to_le_bytes());
        for (at, value) in [
            (50, 1.0_f64),
            (82, 1.0),
            (114, 1.0),
            (122, x),
            (130, 0.15),
            (146, scale),
        ] {
            body[at + shift..at + shift + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    let mut objects: Vec<_> = sheets
        .iter()
        .map(|&id| {
            let mut sheet = drawing_sheet(id, 1, 0, "Sheet");
            if sheets.len() == 1 {
                sheet.body[..4].copy_from_slice(&4_u32.to_le_bytes());
            }
            sheet
        })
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
        assert_eq!(loss_count(&losses, "drawing.view-rotation-unread"), 1);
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
    for (length, shift) in [
        (639, 14),
        (639, 16),
        (675, 14),
        (675, 16),
        (639, 6),
        (675, 22),
    ] {
        for scale in [0.2, 0.5, 1.0, 2.0] {
            let (ir, losses) = transfer_view_form(length, &[1], scale, shift);
            let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
                panic!("view")
            };
            assert_eq!(view.scale, PositiveReal::new(scale));
            assert!(matches!(
                (&view.derivation, shift),
                (Some(ViewDerivation::Detail { .. }), 14)
                    | (Some(ViewDerivation::Section { .. }), 6 | 16 | 22)
            ));
            let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
                panic!("sheet")
            };
            assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
            assert_eq!(loss_count(&losses, "drawing.view-form-unread"), 0);
        }
    }
}

#[test]
fn counted_prefix_rejects_invalid_counts_and_truncation() {
    for label_count in [0_u32, 6, 14, 16, 22] {
        for scale_count in [0_u32, 8, 12] {
            let base = 42 + usize::try_from(label_count + scale_count).expect("counts");
            let mut body = vec![0; base + 104];
            body[30..34].copy_from_slice(&label_count.to_le_bytes());
            let scale_at = 34 + usize::try_from(label_count).expect("label count");
            body[scale_at..scale_at + 4].copy_from_slice(&scale_count.to_le_bytes());
            for at in [0, 32, 64] {
                body[base + at..base + at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
            }
            assert_eq!(
                view_prefix(&body).expect("prefix")[3..],
                [base + 72, base + 80, base + 96]
            );
            assert!(view_prefix(&body[..body.len() - 1]).is_none());
            body[scale_at..scale_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(view_prefix(&body).is_none());
            body[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(view_prefix(&body).is_none());
        }
    }
}

fn transfer_owned_views(lists: &[&[u32]]) -> (CadIr, Vec<LossNote>) {
    let mut objects = Vec::new();
    let mut sheets = Vec::new();
    for (index, references) in lists.iter().enumerate() {
        let sheet_id = u32::try_from(index + 1).expect("sheet identifier");
        sheets.push(sheet_id);
        let mut sheet = drawing_sheet(sheet_id, 1, 0, "Sheet");
        let mut prefix = Vec::new();
        for reference in *references {
            prefix.extend_from_slice(&reference.to_le_bytes());
        }
        sheet.body.splice(..4, prefix);
        objects.push(sheet);
    }
    objects.push(drawing_group(&sheets));
    for view_id in [4, 5, 6] {
        let mut body = vec![0; 623];
        body[34..38].copy_from_slice(&8_u32.to_le_bytes());
        for at in [50, 82, 114] {
            body[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
        for (at, value) in [(122, 0.2_f64), (130, 0.15), (146, 0.5)] {
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        body[orientation::ROTATION..orientation::LEN].copy_from_slice(&1.23_f64.to_le_bytes());
        objects.push(Object {
            id: view_id,
            form: 3,
            flags: 0,
            body,
        });
    }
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

#[test]
fn sheet_lists_place_one_and_two_views() {
    let (ir, losses) = transfer_owned_views(&[&[4], &[5, 6, 6]]);
    for (index, expected) in [(0, vec![id(4)]), (1, vec![id(5), id(6)])] {
        let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[index].definition else {
            panic!("sheet");
        };
        assert_eq!(
            sheet
                .items
                .iter()
                .map(|item| item.drawing.clone())
                .collect::<Vec<_>>(),
            expected
        );
        for item in &sheet.items {
            assert_eq!(item.position, FiniteVector::new([200.0, 150.0]));
            assert_eq!(item.rotation, Angle::new(1.23));
        }
    }
    assert_eq!(loss_count(&losses, "drawing.view-owner-unread"), 0);
}

#[test]
fn absent_and_multiple_sheet_owners_keep_views() {
    for (lists, reason) in [
        (
            vec![vec![5], vec![6]],
            "no sheet reference list names the view",
        ),
        (
            vec![vec![4, 5], vec![4, 6]],
            "more than one sheet reference list names the view",
        ),
    ] {
        let lists: Vec<_> = lists.iter().map(Vec::as_slice).collect();
        let (ir, losses) = transfer_owned_views(&lists);
        assert_eq!(loss_count(&losses, "drawing.view-owner-unread"), 1);
        assert_eq!(loss_count(&losses, reason), 1);
        assert!(ir
            .model
            .drawings
            .iter()
            .any(|record| record.id == id(4)
                && matches!(record.definition, DrawingDefinition::View(_))));
        for record in &ir.model.drawings[..2] {
            let DrawingDefinition::Sheet(sheet) = &record.definition else {
                panic!("sheet");
            };
            assert_eq!(sheet.items.len(), 1);
            assert_ne!(sheet.items[0].drawing, id(4));
        }
    }
}

#[test]
fn invalid_scale_is_reported_and_position_is_kept() {
    for scale in [0.0, -1.0, f64::NAN] {
        let (ir, losses) = transfer_view(623, &[1], scale);
        let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
            panic!("view");
        };
        assert!(view.scale.is_none());
        let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
            panic!("sheet");
        };
        assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
        assert_eq!(loss_count(&losses, "drawing.view-scale-unread"), 1);
        assert_eq!(loss_count(&losses, "drawing.view-position-unread"), 0);
    }
}

#[test]
fn non_finite_position_is_reported_and_scale_is_kept() {
    let (ir, losses) = transfer_view_at(623, &[1], 0.5, f64::INFINITY);
    let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
        panic!("view");
    };
    assert_eq!(view.scale, PositiveReal::new(0.5));
    let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
        panic!("sheet");
    };
    assert!(sheet.items[0].position.is_none());
    assert_eq!(loss_count(&losses, "drawing.view-position-unread"), 1);
    assert_eq!(loss_count(&losses, "drawing.view-scale-unread"), 0);
}

#[test]
fn view_rotation_requires_the_unshifted_numeric_base() {
    let base = orientation::NUMERIC_BASE;
    for radians in [-0.37_f64, 0.0, 1.23] {
        let offset = orientation::ROTATION;
        let mut body = vec![0; offset + 8];
        body[offset..].copy_from_slice(&radians.to_le_bytes());
        assert_eq!(view_rotation(&body, base + numeric::X), Angle::new(radians));
        assert!(view_rotation(&body[..offset + 7], base + numeric::X).is_none());
        body[offset..].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(view_rotation(&body, base + numeric::X).is_none());
    }
    assert!(view_rotation(&[], 0).is_none());
    assert!(view_rotation(&vec![0; orientation::LEN], numeric::X + 68).is_none());
}

#[test]
fn unreadable_drawing_stream_keeps_the_decode() {
    let (cluster, map) = cluster_and_map(&[drawing_sheet(1, 1, 0, "First"), drawing_group(&[1])]);
    let file = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        (
            "PSMtypetable",
            type_table(
                &["JSheets Object", "JSheet Object", "CLSID_JSheetGroup"],
                &[],
            ),
        ),
    ]);
    for name in ["0x00000000", "PSMcluster0"] {
        let result = SolidEdgeCodec
            .decode(
                &mut std::io::Cursor::new(break_stream(file.clone(), name)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(result.ir().model.drawings.is_empty());
        assert!(result.report().losses.iter().any(|loss| {
            loss.code.local_code() == "drawing.sheet-prefix-unread"
                && loss.message.contains("could not be read")
        }));
    }
}
