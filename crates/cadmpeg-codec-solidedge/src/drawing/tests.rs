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
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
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
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut Vec::new());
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
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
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
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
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
fn dimension_types_units_and_reference_stride() {
    for (selector, kind, shift, factor) in [
        (257u16, PmiDimensionKind::Linear, 0, 1000.0),
        (258, PmiDimensionKind::Radius, 4, 1000.0),
        (259, PmiDimensionKind::Angular, 0, 1.0),
        (261, PmiDimensionKind::Diameter, 0, 1000.0),
    ] {
        for count in [1u32, 2] {
            let at = dh::LEN - shift + usize::try_from(count).expect("count") * dr::LEN;
            let mut body = vec![0; at + dv::LEN];
            body[dh::KIND..dh::KIND + 2].copy_from_slice(&selector.to_le_bytes());
            let n = dh::REFERENCE_COUNT - shift;
            body[n..n + 4].copy_from_slice(&count.to_le_bytes());
            body[at..at + 8].copy_from_slice(&0.125f64.to_le_bytes());
            let (actual, value, base) = dimension(&body).expect("dimension fields");
            assert_eq!(actual, kind);
            assert_eq!(base, at);
            assert!((value.value.get() - 0.125 * factor).abs() < 1e-12);
            assert!(dimension(&body[..at + 7]).is_none());
            body[at..at + 8].copy_from_slice(&f64::NAN.to_le_bytes());
            assert!(dimension(&body).is_none());
        }
    }
}

fn assert_non_linear_dimension(selector: u16, kind: &PmiDimensionKind, stored: f64, expected: f64) {
    let shift = usize::from(selector == 258) * 4;
    let base = dh::LEN - shift;
    let mut body = vec![0; base + dv::LEN];
    body[dh::KIND..dh::KIND + 2].copy_from_slice(&selector.to_le_bytes());
    body[base..base + 8].copy_from_slice(&stored.to_le_bytes());
    let (actual, value, at) = dimension(&body).expect("dimension");
    assert_eq!(&actual, kind);
    assert_eq!(
        value.quantity,
        if selector == 259 {
            PmiQuantity::Angle
        } else {
            PmiQuantity::Length
        }
    );
    assert_eq!(at, base);
    assert!((value.value.get() - expected).abs() <= expected.abs() * 1e-9);
    assert_eq!(dimension_members(&body), Some(vec![0]));
    for length in [dh::KIND + 1, dh::REFERENCE_COUNT - shift + 3, base + 7] {
        assert!(dimension(&body[..length]).is_none());
    }
}

#[test]
fn diameter_dimension_converts_metres_to_millimetres() {
    assert_non_linear_dimension(261, &PmiDimensionKind::Diameter, 0.012, 12.0);
}

#[test]
fn radius_dimension_uses_short_prefix() {
    assert_non_linear_dimension(258, &PmiDimensionKind::Radius, 0.006, 6.0);
}

#[test]
fn angular_dimension_retains_radians() {
    assert_non_linear_dimension(
        259,
        &PmiDimensionKind::Angular,
        std::f64::consts::FRAC_PI_3,
        std::f64::consts::FRAC_PI_3,
    );
}

#[test]
fn linear_anchor_retains_sheet_coordinates() {
    let at = dh::LEN + dr::LEN;
    let mut body = vec![0; at + dv::LEN];
    for (offset, value) in [(dv::ANCHOR_X, 0.375f64), (dv::ANCHOR_Y, -0.25)] {
        body[at + offset..at + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let anchor = dimension_anchor(&body, at).expect("finite sheet anchor");
    assert_eq!(
        anchor.map(cadmpeg_ir::scalar::FiniteReal::get),
        [0.375, -0.25]
    );
    assert!(dimension_anchor(&body[..at + dv::ANCHOR_Y + 7], at).is_none());
    body[at + dv::ANCHOR_X..at + dv::ANCHOR_X + 8].copy_from_slice(&f64::INFINITY.to_le_bytes());
    assert!(dimension_anchor(&body, at).is_none());
    assert!(dimension_anchor(&body, usize::MAX).is_none());
}

fn charged(losses: &[LossNote], code: Loss) -> usize {
    let expected = code.note("").code;
    losses.iter().filter(|loss| loss.code == expected).count()
}

fn member_list(form: u8, entries: &[(u32, u32)]) -> Vec<u8> {
    let mut list = vec![form];
    list.extend_from_slice(&u32::try_from(entries.len()).expect("count").to_le_bytes());
    list.push(0);
    for (member, target) in entries {
        list.extend_from_slice(&member.to_le_bytes());
        list.push(member_entry::TAG_VALUE);
        list.extend_from_slice(&target.to_le_bytes());
    }
    list
}

fn edge_broker(identifiers: &[u32]) -> Vec<u8> {
    let mut body = vec![0; broker::LEN];
    body[broker::COUNT..broker::COUNT + 4].copy_from_slice(
        &u32::try_from(identifiers.len())
            .expect("count")
            .to_le_bytes(),
    );
    for identifier in identifiers {
        body.extend_from_slice(&identifier.to_le_bytes());
    }
    body.push(0);
    body
}

/// An angular dimension 20 whose header member 11 and entry member 13 are
/// listed by view member association 10, which each view in `views` lists.
fn transfer_attached_dimension(views: &[u32]) -> (CadIr, Vec<LossNote>) {
    transfer_attached_dimension_kind(views, 259)
}

fn transfer_attached_dimension_kind(views: &[u32], selector: u16) -> (CadIr, Vec<LossNote>) {
    transfer_attached_dimension_table(views, selector, None)
}

fn transfer_attached_dimension_table(
    views: &[u32],
    selector: u16,
    table: Option<Vec<u8>>,
) -> (CadIr, Vec<LossNote>) {
    let mut sheet = drawing_sheet(1, 1, 0, "Sheet");
    let mut references = Vec::new();
    for reference in views.iter().chain(&[20]) {
        references.extend_from_slice(&reference.to_le_bytes());
    }
    sheet.body.splice(..4, references);
    let mut objects = vec![sheet, drawing_group(&[1])];
    for &view in views {
        let mut body = vec![0; 623];
        body[34..38].copy_from_slice(&28_u32.to_le_bytes());
        if table.is_some() {
            body[link::TABLE..link::TABLE + 4].copy_from_slice(&5_u32.to_le_bytes());
        }
        for at in [70, 102, 134] {
            body[at..at + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        }
        let list = member_list(view_members::FORM_VALUE, &[(10, 5)]);
        let start = 70 + view_members::FORM;
        body[start..start + list.len()].copy_from_slice(&list);
        objects.push(Object {
            id: view,
            form: 3,
            flags: 0,
            body,
        });
    }
    let mut association = vec![0; association::FORM];
    association.extend(member_list(association::FORM_VALUE, &[(11, 12), (13, 14)]));
    for (object_id, form, body) in [
        (5, 4, table.unwrap_or_else(|| vec![0; 8])),
        (10, 5, association),
        (11, 5, vec![0; 51]),
        (13, 5, vec![0; 51]),
        (12, 6, edge_broker(&[52])),
        (14, 6, edge_broker(&[24])),
    ] {
        objects.push(Object {
            id: object_id,
            form,
            flags: 0,
            body,
        });
    }
    let shift = usize::from(selector == 258) * 4;
    let base = dh::LEN - shift + 2 * dr::LEN;
    let mut body = vec![0; base + dv::LEN];
    body[dh::KIND..dh::KIND + 2].copy_from_slice(&selector.to_le_bytes());
    body[dh::REFERENCE_COUNT - shift..dh::REFERENCE_COUNT - shift + 4]
        .copy_from_slice(&2_u32.to_le_bytes());
    body[dh::MEMBER - shift..dh::MEMBER - shift + 4].copy_from_slice(&11_u32.to_le_bytes());
    let entry = dh::LEN - shift + dr::MEMBER;
    body[entry..entry + 4].copy_from_slice(&13_u32.to_le_bytes());
    body[dh::TEXT_OFFSET_X..dh::TEXT_OFFSET_X + 4].copy_from_slice(&0.25_f32.to_le_bytes());
    body[dh::TEXT_OFFSET_Y..dh::TEXT_OFFSET_Y + 4].copy_from_slice(&(-0.125_f32).to_le_bytes());
    body[base..base + 8].copy_from_slice(&0.75_f64.to_le_bytes());
    body[base + dv::ANCHOR_X..base + dv::ANCHOR_X + 8].copy_from_slice(&0.125_f64.to_le_bytes());
    body[base + dv::ANCHOR_Y..base + dv::ANCHOR_Y + 8].copy_from_slice(&0.0625_f64.to_le_bytes());
    objects.push(Object {
        id: 20,
        form: 7,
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
            "CLSID_ViewTable",
            "CLSID_JMembassy",
            "CLSID_EdgeBroker",
            "CLSID_JDim",
        ],
        &[],
    );
    let types = TypeTable::parse(&table).expect("type table");
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
    (ir, losses)
}

fn attached_dimension(ir: &CadIr) -> &PmiAnnotation {
    ir.model
        .pmi
        .iter()
        .find(|annotation| matches!(annotation.definition, PmiDefinition::Dimension(_)))
        .expect("dimension annotation")
}

fn edge_target(view: u32, identifier: i64) -> InstanceTarget<PmiTarget> {
    InstanceTarget::new(PmiTarget::ViewElement {
        view: id(view),
        element: Some(ViewElementRef::Native(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Integers(vec![identifier]),
        })),
    })
}

#[test]
fn member_associations_attach_dimension_to_view_and_edges() {
    let (ir, losses) = transfer_attached_dimension(&[4]);
    let annotation = attached_dimension(&ir);
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("dimension");
    };
    assert_eq!(dimension.dimension, PmiDimensionKind::Angular);
    assert_eq!(dimension.measured, Some(MeasuredIn::View(id(4))));
    assert_eq!(annotation.targets, [edge_target(4, 52), edge_target(4, 24)]);
    for (name, expected) in [
        ("dimension-text-offset-x", 0.25),
        ("dimension-text-offset-y", -0.125),
    ] {
        let key =
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name).expect("native option key");
        let Some(NativeOption::Real(Dimension::Literal(value))) =
            annotation.native_options.get(&key)
        else {
            panic!("text offset option");
        };
        assert!((value.get() - expected).abs() < 1e-12);
    }
    assert_eq!(charged(&losses, Loss::DrawingDimensionTargetAssumed), 1);
    assert_eq!(charged(&losses, Loss::DrawingDimensionTextOffsetAssumed), 1);
    assert_eq!(charged(&losses, Loss::DrawingDimensionViewUnread), 0);
    assert_eq!(charged(&losses, Loss::DrawingDimensionTargetUnread), 0);
}

#[test]
fn ambiguous_view_member_association_keeps_dimension_unattached() {
    let (ir, losses) = transfer_attached_dimension(&[4, 6]);
    let annotation = attached_dimension(&ir);
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("dimension");
    };
    assert!(dimension.measured.is_none());
    assert!(annotation.targets.is_empty());
    assert!(dimension.nominal.is_some());
    assert_eq!(charged(&losses, Loss::DrawingDimensionViewUnread), 1);
    assert_eq!(charged(&losses, Loss::DrawingDimensionTargetUnread), 2);
    assert_eq!(loss_count(&losses, "no unique drawing view lists it"), 2);
}

#[test]
fn member_lists_reject_form_tag_and_truncation() {
    let list = member_list(1, &[(7, 9), (8, 10)]);
    assert_eq!(
        member_entries(&list, 0, 1, 1, 6),
        Some(vec![(7, 9), (8, 10)])
    );
    assert!(member_entries(&list, 0, 3, 1, 6).is_none());
    assert!(member_entries(&list[..list.len() - 1], 0, 1, 1, 6).is_none());
    let mut retagged = list.clone();
    retagged[6 + member_entry::TAG] = 0;
    assert!(member_entries(&retagged, 0, 1, 1, 6).is_none());
    let mut association = vec![0; association::FORM];
    association.extend(list);
    assert_eq!(
        association_entries(&association),
        Some(vec![(7, 9), (8, 10)])
    );
}

#[test]
fn edge_broker_reads_counted_model_identifiers() {
    assert_eq!(broker_identifiers(&edge_broker(&[52])), Some(vec![52]));
    assert_eq!(
        broker_identifiers(&edge_broker(&[18, 24])),
        Some(vec![18, 24])
    );
    let mut truncated = edge_broker(&[18, 24]);
    truncated.truncate(broker::LEN + 6);
    assert!(broker_identifiers(&truncated).is_none());
}

#[test]
fn radius_members_and_text_offset_follow_the_shorter_prefix() {
    let shift = 4;
    let mut body = vec![0; dh::LEN - shift + 2 * dr::LEN + dv::LEN];
    body[dh::KIND..dh::KIND + 2].copy_from_slice(&258_u16.to_le_bytes());
    let count = dh::REFERENCE_COUNT - shift;
    body[count..count + 4].copy_from_slice(&2_u32.to_le_bytes());
    let member = dh::MEMBER - shift;
    body[member..member + 4].copy_from_slice(&31_u32.to_le_bytes());
    let entry = dh::LEN - shift + dr::LEN + dr::MEMBER;
    body[entry..entry + 4].copy_from_slice(&32_u32.to_le_bytes());
    assert_eq!(dimension_members(&body), Some(vec![31, 32]));
    assert!(text_offset(&body).is_none());
    body[dh::KIND..dh::KIND + 2].copy_from_slice(&261_u16.to_le_bytes());
    body[dh::TEXT_OFFSET_X..dh::TEXT_OFFSET_X + 4].copy_from_slice(&0.5_f32.to_le_bytes());
    let offset = text_offset(&body).expect("text offset");
    assert_eq!(offset.map(FiniteReal::get), [0.5, 0.0]);
}

#[test]
fn view_table_lines_circle_and_unknown() {
    use crate::layout::{
        drawing_curve_circle as cc, drawing_curve_line as cl, drawing_curve_table as ct,
    };
    use cadmpeg_ir::drawings::DrawingCurveGeometry;
    let mut body = vec![0u8; ct::LEN + 2 * cl::LEN + cc::LEN + 1];
    body[ct::COUNT..ct::COUNT + 4].copy_from_slice(&4u32.to_le_bytes());
    for at in [ct::LEN, ct::LEN + cl::LEN] {
        body[at] = 0x67;
        for (offset, value) in [
            (cl::X, 0.1f64),
            (cl::Y, 0.2),
            (cl::DX, 1.0),
            (cl::PARAMETER_END, 0.3),
        ] {
            body[at + offset..at + offset + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    let at = ct::LEN + 2 * cl::LEN;
    body[at] = 0x73;
    body[at + cc::RADIUS..at + cc::RADIUS + 8].copy_from_slice(&0.025f64.to_le_bytes());
    body[at + cp::RATIO..at + cp::RATIO + 8].copy_from_slice(&1.0f64.to_le_bytes());
    body[at + cc::LEN] = 0xff;
    let mut losses = Vec::new();
    let curves = super::table_curves(&body, &mut losses);
    assert_eq!(curves.len(), 3);
    let DrawingCurveGeometry::Line { start, end } = &curves.first().expect("first line").geometry
    else {
        panic!("line kind")
    };
    assert_eq!(
        *start,
        cadmpeg_ir::units::FiniteVector::new([100.0, 200.0]).expect("finite start")
    );
    assert_eq!(
        *end,
        cadmpeg_ir::units::FiniteVector::new([400.0, 200.0]).expect("finite end")
    );
    let DrawingCurveGeometry::Circle { radius, .. } = &curves[2].geometry else {
        panic!("circle kind")
    };
    assert_eq!(
        *radius,
        cadmpeg_ir::scalar::PositiveLength::new(25.0).expect("positive radius")
    );
    assert!(!losses.is_empty());
    body.truncate(ct::LEN + cl::LEN - 1);
    assert!(super::table_curves(&body, &mut Vec::new()).is_empty());
}

#[test]
fn curve_owners_pair_counts_and_keep_direct_route() {
    use crate::layout::{drawing_curve_line as cl, drawing_curve_table as ct};
    for (view_count, direct, expected) in [(1, false, 1), (2, false, 0), (2, true, 1)] {
        let mut table = vec![0; ct::LEN + cl::LEN];
        table[ct::COUNT..ct::COUNT + 4].copy_from_slice(&1u32.to_le_bytes());
        table[ct::LEN] = 0x67;
        table[ct::LEN + cl::DX..ct::LEN + cl::DX + 8].copy_from_slice(&1f64.to_le_bytes());
        table[ct::LEN + cl::PARAMETER_END..ct::LEN + cl::PARAMETER_END + 8]
            .copy_from_slice(&1f64.to_le_bytes());
        let mut objects = vec![Object {
            id: 9,
            form: 1,
            flags: 0,
            body: table,
        }];
        for index in 0..view_count {
            let mut body = vec![0; link::LEN];
            if direct && index == 0 {
                body[link::TABLE..link::TABLE + 4].copy_from_slice(&9u32.to_le_bytes());
            }
            objects.push(Object {
                id: index + 1,
                form: 0,
                flags: 0,
                body,
            });
        }
        let (bytes, map) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map).expect("map");
        let cluster = Cluster::parse(&bytes, &map).expect("cluster");
        let types = TypeTable::parse(&type_table(
            &["CLSID_JDrawingView3d", "CLSID_ViewTable"],
            &[],
        ))
        .expect("types");
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        views(
            &cluster,
            &types,
            &std::collections::BTreeMap::default(),
            &BTreeMap::new(),
            None,
            &mut ir,
            &mut losses,
        );
        let count: usize = ir
            .model
            .drawings
            .iter()
            .map(|d| match &d.definition {
                DrawingDefinition::View(v) => v.curves.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(count, expected);
        assert_eq!(
            loss_count(&losses, "drawing.curve-owner-assumed"),
            usize::from(!direct && view_count == 1)
        );
    }
}

#[test]
fn curve_owner_orientation_must_match_when_decoded() {
    use crate::layout::drawing_curve_table as ct;
    let body = vec![0; ct::LEN];
    let mut view = DrawingView::default();
    assert!(table_orientation_matches(&body, &view));
    view.direction = cadmpeg_ir::units::NonzeroVector::new([0., 0., 1.]);
    assert!(!table_orientation_matches(&body, &view));
    let mut body = body;
    body[ct::DIRECTION_Z..ct::DIRECTION_Z + 8].copy_from_slice(&1f64.to_le_bytes());
    assert!(table_orientation_matches(&body, &view));
}

#[test]
fn view_table_orientation_transfers_model_axes() {
    let iso = 1.0 / 3.0_f64.sqrt();
    let diagonal = 1.0 / 2.0_f64.sqrt();
    for (direction, x) in [
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
        ([iso, -iso, iso], [diagonal, diagonal, 0.0]),
    ] {
        let mut table = vec![0; ct::LEN];
        for offset in [ct::HALF_X, ct::HALF_Y, ct::HALF_Z] {
            table[offset..offset + 8].copy_from_slice(&2.0_f64.to_le_bytes());
        }
        for (offset, value) in [
            ct::DIRECTION_X,
            ct::DIRECTION_Y,
            ct::DIRECTION_Z,
            ct::X_DIRECTION_X,
            ct::X_DIRECTION_Y,
            ct::X_DIRECTION_Z,
        ]
        .into_iter()
        .zip(direction.into_iter().chain(x))
        {
            table[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        let objects = [
            Object {
                id: 1,
                form: 0,
                flags: 0,
                body: vec![0; link::LEN],
            },
            Object {
                id: 2,
                form: 1,
                flags: 0,
                body: table,
            },
        ];
        let (bytes, map) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map).expect("map");
        let cluster = Cluster::parse(&bytes, &map).expect("cluster");
        let types = TypeTable::parse(&type_table(
            &["CLSID_JDrawingView3d", "CLSID_ViewTable"],
            &[],
        ))
        .expect("types");
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        views(
            &cluster,
            &types,
            &std::collections::BTreeMap::default(),
            &BTreeMap::new(),
            None,
            &mut ir,
            &mut losses,
        );
        let DrawingDefinition::View(view) = &ir.model.drawings[0].definition else {
            panic!("view");
        };
        assert_eq!(
            view.direction.as_ref().expect("direction").as_raw(),
            &direction
        );
        assert_eq!(view.x_direction.as_ref().expect("X direction").as_raw(), &x);
        assert_eq!(loss_count(&losses, "drawing.view-direction-unread"), 0);
        assert_eq!(loss_count(&losses, "drawing.view-x-direction-unread"), 0);
    }
}

#[test]
fn view_table_orientation_refuses_invalid_frame() {
    let mut body = vec![0; ct::LEN];
    for (offset, value) in [
        (ct::DIRECTION_X, 1.0_f64),
        (ct::X_DIRECTION_X, 0.6),
        (ct::X_DIRECTION_Y, 0.8),
    ] {
        body[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert!(table_orientation(&body).is_none());
    body[ct::X_DIRECTION_X..ct::X_DIRECTION_X + 8].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(table_orientation(&body).is_none());
    body[ct::X_DIRECTION_Y..ct::X_DIRECTION_Y + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(table_orientation(&body).is_some());
    assert!(table_orientation(&body[..ct::X_DIRECTION_Z + 7]).is_none());
    body[ct::DIRECTION_X..ct::DIRECTION_X + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(table_orientation(&body).is_none());
}

fn synthetic_conic(kind: u8, ratio: f64, size: usize) -> Vec<u8> {
    let mut raw = vec![0; size];
    raw[0] = kind;
    raw[cc::RADIUS..cc::RADIUS + 8].copy_from_slice(&0.032f64.to_le_bytes());
    raw[cp::RATIO..cp::RATIO + 8].copy_from_slice(&ratio.to_le_bytes());
    raw
}

#[test]
fn conics_preserve_radius_ratio_and_signed_sweep() {
    let raw = synthetic_conic(0x73, 0.25, cc::LEN);
    let (_, entries) = curve_record(&raw).expect("ellipse");
    let DrawingCurveGeometry::Ellipse { radii, range, .. } = entries[0].geometry else {
        panic!("ellipse")
    };
    assert_eq!(radii.map(PositiveLength::get), [32.0, 8.0]);
    assert!(range.is_none());
    for end in [1.2f64, -1.2] {
        let mut raw = synthetic_conic(0x74, 1.0, ca::LEN);
        raw[cp::FLAG] = u8::from(end > 0.0);
        raw[ca::END..ca::END + 8].copy_from_slice(&end.to_le_bytes());
        let (size, entries) = curve_record(&raw).expect("arc");
        assert_eq!(size, ca::LEN);
        let DrawingCurveGeometry::Arc {
            start,
            middle,
            end: finish,
            ..
        } = entries[0].geometry
        else {
            panic!("arc")
        };
        assert_eq!(start.get(), [32.0, 0.0]);
        assert!((middle.get()[1] - 32.0 * (end / 2.0).sin()).abs() < 1e-10);
        assert!((finish.get()[0] - 32.0 * end.cos()).abs() < 1e-10);
    }
}

#[test]
fn segmented_ellipse_keeps_displayed_and_hidden_halves() {
    let mut raw = synthetic_conic(0x73, 0.25, cs::LEN + 2 + 8 + 4);
    raw[cp::FORM] = 6;
    raw[cs::COUNT..cs::COUNT + 4].copy_from_slice(&2u32.to_le_bytes());
    raw[cs::LEN + 1] = 1;
    raw[cs::LEN + 2..cs::LEN + 10].copy_from_slice(&std::f64::consts::PI.to_le_bytes());
    let (_, entries) = curve_record(&raw).expect("segmented ellipse");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].displayed, Some(true));
    assert_eq!(entries[1].displayed, Some(false));
    for entry in entries {
        assert!(entry.is_valid());
    }
    raw.pop();
    assert!(curve_record(&raw).is_none());
}

#[test]
fn spline_reads_expanded_knots_and_millimetre_poles() {
    let count = 4usize;
    let knot_count = 7usize;
    let knot_count_at = sp::LEN + count * 16 + 4;
    let knots_at = knot_count_at + 4;
    let tail = knots_at + knot_count * 8;
    let mut raw = vec![0; tail + st::LEN];
    raw[0] = 0x7f;
    raw[sp::COUNT..][..4].copy_from_slice(&4u32.to_le_bytes());
    for (i, [x, y]) in [[0.0f64, 0.0], [0.01, 0.02], [0.03, 0.02], [0.04, 0.0]]
        .into_iter()
        .enumerate()
    {
        raw[sp::LEN + i * 16..sp::LEN + i * 16 + 8].copy_from_slice(&x.to_le_bytes());
        raw[sp::LEN + i * 16 + 8..sp::LEN + i * 16 + 16].copy_from_slice(&y.to_le_bytes());
    }
    raw[knot_count_at..knot_count_at + 4].copy_from_slice(&7u32.to_le_bytes());
    for (i, knot) in [0.0f64, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]
        .into_iter()
        .enumerate()
    {
        raw[knots_at + i * 8..knots_at + i * 8 + 8].copy_from_slice(&knot.to_le_bytes());
    }
    raw[tail + st::ORDER] = 3;
    raw[tail + st::POLYNOMIAL] = 1;
    let (size, entries) = curve_record(&raw).expect("polynomial spline");
    assert_eq!(size, raw.len());
    assert!(matches!(
        entries[0].geometry,
        DrawingCurveGeometry::Nurbs { .. }
    ));
    raw[tail + st::ORDER] = 0;
    assert!(curve_record(&raw).is_none());
}

#[test]
fn secondary_list_keeps_hidden_silhouette() {
    let mut body = vec![0; ct::LEN + 4 + cl::LEN + 2];
    body[ct::LEN..ct::LEN + 4].copy_from_slice(&1u32.to_le_bytes());
    let at = ct::LEN + 4;
    body[at] = 0x67;
    body[at + cl::DX..at + cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    body[at + cl::PARAMETER_END..at + cl::PARAMETER_END + 8]
        .copy_from_slice(&0.012f64.to_le_bytes());
    body[at + cl::FLAG] = 2;
    let entries = table_curves(&body, &mut Vec::new());
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].visibility,
        Some(cadmpeg_ir::drawings::CurveVisibility::Hidden)
    );
}

#[test]
fn secondary_circle_is_read_at_its_own_length() {
    let mut body = vec![0; ct::LEN + 4 + cc::LEN + 2];
    body[ct::LEN..ct::LEN + 4].copy_from_slice(&1u32.to_le_bytes());
    let at = ct::LEN + 4;
    body[at] = 0x73;
    body[at + cc::RADIUS..at + cc::RADIUS + 8].copy_from_slice(&0.025f64.to_le_bytes());
    body[at + cp::RATIO..at + cp::RATIO + 8].copy_from_slice(&1.0f64.to_le_bytes());
    let mut losses = Vec::new();
    let entries = table_curves(&body, &mut losses);
    assert_eq!(entries.len(), 1);
    assert!(matches!(
        entries[0].geometry,
        DrawingCurveGeometry::Circle { .. }
    ));
    assert_eq!(loss_count(&losses, "drawing.curve-unread"), 0);
}

#[test]
fn truncated_secondary_list_keeps_its_readable_prefix() {
    let mut body = vec![0; ct::LEN + 4 + cl::LEN + 2];
    body[ct::LEN..ct::LEN + 4].copy_from_slice(&2u32.to_le_bytes());
    let at = ct::LEN + 4;
    body[at] = 0x67;
    body[at + cl::DX..at + cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    body[at + cl::PARAMETER_END..at + cl::PARAMETER_END + 8]
        .copy_from_slice(&0.012f64.to_le_bytes());
    let mut losses = Vec::new();
    assert_eq!(table_curves(&body, &mut losses).len(), 1);
    assert_eq!(loss_count(&losses, "drawing.curve-unread"), 1);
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
fn non_linear_dimensions_keep_view_and_model_edge_targets() {
    for (selector, kind) in [
        (258, PmiDimensionKind::Radius),
        (261, PmiDimensionKind::Diameter),
        (259, PmiDimensionKind::Angular),
    ] {
        let (ir, losses) = transfer_attached_dimension_kind(&[4], selector);
        let annotation = attached_dimension(&ir);
        let PmiDefinition::Dimension(dimension) = &annotation.definition else {
            panic!("dimension")
        };
        assert_eq!(dimension.dimension, kind);
        assert_eq!(dimension.measured, Some(MeasuredIn::View(id(4))));
        assert_eq!(annotation.targets.len(), 2);
        for (name, expected) in [
            ("dimension-anchor-x", 0.125),
            ("dimension-anchor-y", 0.0625),
        ] {
            let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name).expect("key");
            let Some(NativeOption::Real(Dimension::Literal(value))) =
                annotation.native_options.get(&key)
            else {
                panic!("anchor")
            };
            assert_eq!(value.get(), expected);
        }
        assert_eq!(charged(&losses, Loss::DrawingDimensionTargetAssumed), 1);
        assert_eq!(charged(&losses, Loss::DrawingDimensionTargetUnread), 0);
    }
}

#[test]
fn secondary_list_accepts_short_conic_records() {
    for kind in [0x73, 0x74] {
        let size = if kind == 0x73 { cc::LEN } else { ca::LEN };
        let mut raw = synthetic_conic(kind, 1.0, size);
        if kind == 0x74 {
            raw[ca::END..ca::END + 8].copy_from_slice(&1.2f64.to_le_bytes());
        }
        let mut body = vec![0; ct::LEN];
        body.extend_from_slice(&1u32.to_le_bytes());
        body.extend_from_slice(&raw);
        body.extend_from_slice(&[0, 0]);
        let entries = table_curves(&body, &mut Vec::new());
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].geometry,
            DrawingCurveGeometry::Circle { .. } | DrawingCurveGeometry::Arc { .. }
        ));
    }
}

#[test]
fn extended_prefix_uses_sentinel_before_curve_count() {
    let mut body = vec![0; ct::LEN];
    body[ct::COUNT..ct::COUNT + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    body.extend_from_slice(&[7; 19]);
    body.extend_from_slice(&u32::MAX.to_le_bytes());
    body.extend_from_slice(&1u32.to_le_bytes());
    body.extend_from_slice(&synthetic_conic(0x73, 1.0, cc::LEN));
    let mut losses = Vec::new();
    let entries = table_curves(&body, &mut losses);
    assert_eq!(entries.len(), 1);
    assert!(matches!(
        entries[0].geometry,
        DrawingCurveGeometry::Circle { .. }
    ));
    assert_eq!(charged(&losses, Loss::DrawingCurveAssumed), 2);
}

#[test]
fn segmented_line_keeps_both_display_states_and_following_record() {
    let mut raw = vec![0; cl::LEN - 4];
    raw[0] = 0x67;
    raw[cl::DX..cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    raw[cl::PARAMETER_END..cl::PARAMETER_END + 8].copy_from_slice(&0.04f64.to_le_bytes());
    raw[cl::FLAG] = 6;
    raw.extend_from_slice(&2u32.to_le_bytes());
    raw.extend_from_slice(&[0, 1]);
    raw.extend_from_slice(&0.01f64.to_le_bytes());
    raw.extend_from_slice(&17u32.to_le_bytes());
    let size = raw.len();
    raw.extend_from_slice(&synthetic_conic(0x73, 1.0, cc::LEN));
    let (read, curves) = curve_record(&raw).expect("segmented line");
    assert_eq!(read, size);
    assert_eq!(curves.len(), 2);
    assert_eq!(curves[0].displayed, Some(true));
    assert_eq!(curves[1].displayed, Some(false));
    let DrawingCurveGeometry::Line { start, end } = curves[1].geometry else {
        panic!("line")
    };
    assert_eq!(start.get(), [10.0, 0.0]);
    assert_eq!(end.get(), [40.0, 0.0]);
    assert_eq!(
        curve_record(&raw[size..]).expect("following circle").0,
        cc::LEN
    );
    assert!(curve_record(&raw[..size - 1]).is_none());
}

#[test]
fn segmented_polynomial_keeps_exact_quadratic_halves() {
    let mut raw = vec![0; sp::LEN];
    raw[0] = 0x7f;
    raw[sp::COUNT..][..4].copy_from_slice(&3u32.to_le_bytes());
    for [x, y] in [[0.0f64, 0.0], [0.02, 0.02], [0.04, 0.0]] {
        raw.extend_from_slice(&x.to_le_bytes());
        raw.extend_from_slice(&y.to_le_bytes());
    }
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&6u32.to_le_bytes());
    for knot in [0.0f64, 0.0, 0.0, 1.0, 1.0, 1.0] {
        raw.extend_from_slice(&knot.to_le_bytes());
    }
    let tail = raw.len();
    raw.resize(tail + st::LEN - 4, 0);
    raw[tail + st::ORDER] = 3;
    raw[tail + st::POLYNOMIAL] = 1;
    raw[tail + st::LEN - 5] = 6;
    raw.extend_from_slice(&2u32.to_le_bytes());
    raw.extend_from_slice(&[0, 1]);
    raw.extend_from_slice(&0.5f64.to_le_bytes());
    raw.extend_from_slice(&7u32.to_le_bytes());
    let (size, curves) = curve_record(&raw).expect("segmented quadratic");
    assert_eq!(size, raw.len());
    assert_eq!(curves.len(), 2);
    for (index, expected) in [
        [[0.0, 0.0], [10.0, 10.0], [20.0, 10.0]],
        [[20.0, 10.0], [30.0, 10.0], [40.0, 0.0]],
    ]
    .into_iter()
    .enumerate()
    {
        let DrawingCurveGeometry::Nurbs { nurbs } = &curves[index].geometry else {
            panic!("NURBS")
        };
        assert_eq!(nurbs.degree(), 2);
        let points = nurbs.control_points();
        assert_eq!(points.len(), expected.len());
        for (point, [u, v]) in points.iter().map(|p| p.get()).zip(expected) {
            assert!((point.u - u).abs() < 1e-9 && (point.v - v).abs() < 1e-9);
        }
        assert_eq!(curves[index].displayed, Some(index == 0));
    }
}

#[test]
fn line_parameters_select_both_endpoints() {
    let mut raw = vec![0; cl::LEN];
    raw[0] = 0x67;
    raw[cl::DX..cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    raw[cl::PARAMETER_START..cl::PARAMETER_START + 8].copy_from_slice(&(-0.01f64).to_le_bytes());
    raw[cl::PARAMETER_END..cl::PARAMETER_END + 8].copy_from_slice(&0.02f64.to_le_bytes());
    let (_, curves) = curve_record(&raw).expect("line interval");
    let DrawingCurveGeometry::Line { start, end } = curves[0].geometry else {
        panic!("line")
    };
    assert_eq!(start.get(), [-10.0, 0.0]);
    assert_eq!(end.get(), [20.0, 0.0]);
}

#[test]
fn segmented_arc_retains_clockwise_parameter_order() {
    let mut raw = synthetic_conic(0x74, 1.0, ca::LEN - 4);
    raw[ca::START..ca::START + 8].copy_from_slice(&1.2f64.to_le_bytes());
    raw[ca::LEN - 5] = 6;
    raw.extend_from_slice(&2u32.to_le_bytes());
    raw.extend_from_slice(&[0, 1]);
    raw.extend_from_slice(&0.7f64.to_le_bytes());
    raw.extend_from_slice(&9u32.to_le_bytes());
    let (size, curves) = curve_record(&raw).expect("clockwise segments");
    assert_eq!(size, raw.len());
    assert_eq!(curves.len(), 2);
    let DrawingCurveGeometry::Arc {
        start, middle, end, ..
    } = curves[0].geometry
    else {
        panic!("arc")
    };
    assert!((start.get()[0] - 32.0 * 1.2f64.cos()).abs() < 1e-10);
    assert!((middle.get()[0] - 32.0 * 0.95f64.cos()).abs() < 1e-10);
    assert!((end.get()[0] - 32.0 * 0.7f64.cos()).abs() < 1e-10);
}

#[test]
fn arc_header_direction_unwraps_the_zero_angle_boundary() {
    for (flag, first, last, unwrapped) in [
        (1, 5.5f64, 0.5f64, 0.5 + std::f64::consts::TAU),
        (0, 0.5f64, 5.5f64, 5.5 - std::f64::consts::TAU),
    ] {
        let mut raw = synthetic_conic(0x74, 1.0, ca::LEN);
        raw[cp::FLAG] = flag;
        raw[ca::START..ca::START + 8].copy_from_slice(&first.to_le_bytes());
        raw[ca::END..ca::END + 8].copy_from_slice(&last.to_le_bytes());
        let (_, curves) = curve_record(&raw).expect("wrapped arc");
        let DrawingCurveGeometry::Arc { middle, .. } = curves[0].geometry else {
            panic!("arc")
        };
        let angle = f64::midpoint(first, unwrapped);
        assert!((middle.get()[0] - 32.0 * angle.cos()).abs() < 1e-10);
        assert!((middle.get()[1] - 32.0 * angle.sin()).abs() < 1e-10);
    }
}

#[test]
fn undrawn_selector_keeps_the_complete_line() {
    let mut raw = vec![0; cl::LEN];
    raw[0] = 0x67;
    raw[cl::DX..cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    raw[cl::PARAMETER_END..cl::PARAMETER_END + 8].copy_from_slice(&0.02f64.to_le_bytes());
    raw[cl::FLAG] = 4;
    let (size, curves) = curve_record(&raw).expect("undrawn line");
    assert_eq!(size, cl::LEN);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].displayed, Some(false));
    let DrawingCurveGeometry::Line { start, end } = curves[0].geometry else {
        panic!("line")
    };
    assert_eq!(start.get(), [0.0, 0.0]);
    assert_eq!(end.get(), [20.0, 0.0]);
}

#[test]
fn unread_segments_keep_the_carrier_and_following_curve() {
    let mut line = vec![0; cl::LEN - 4];
    line[0] = 0x67;
    line[cl::DX..cl::DX + 8].copy_from_slice(&1.0f64.to_le_bytes());
    line[cl::PARAMETER_END..cl::PARAMETER_END + 8].copy_from_slice(&0.02f64.to_le_bytes());
    line[cl::FLAG] = 6;
    line.extend_from_slice(&u32::MAX.to_le_bytes());
    let mut body = vec![0; ct::LEN];
    body[ct::COUNT..ct::COUNT + 4].copy_from_slice(&2u32.to_le_bytes());
    body.extend_from_slice(&line);
    body.extend_from_slice(&synthetic_conic(0x73, 1.0, cc::LEN));
    let mut losses = Vec::new();
    let curves = table_curves(&body, &mut losses);
    assert_eq!(curves.len(), 2);
    let DrawingCurveGeometry::Line { start, end } = curves[0].geometry else {
        panic!("line")
    };
    assert_eq!(start.get(), [0.0, 0.0]);
    assert_eq!(end.get(), [20.0, 0.0]);
    assert!(matches!(
        curves[1].geometry,
        DrawingCurveGeometry::Circle { .. }
    ));
    assert_eq!(charged(&losses, Loss::DrawingCurveSegmentsUnread), 1);
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 0);
}

fn projection_record(value: u32) -> Vec<u8> {
    let mut name: Vec<u8> = "JDV_ThirdAngleProjectionOnOff\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    name.extend([0; 12]);
    let mut body = u32::try_from(name.len()).unwrap().to_le_bytes().to_vec();
    body.extend(name);
    for word in [0u32, 0, 6, value] {
        body.extend(word.to_le_bytes());
    }
    body
}

#[test]
fn projection_preference_reads_both_angles_and_zero_padding() {
    assert_eq!(
        projection_preference(&projection_record(0)),
        Some(ProjectionAngle::First)
    );
    assert_eq!(
        projection_preference(&projection_record(1)),
        Some(ProjectionAngle::Third)
    );
}

#[test]
fn projection_preference_rejects_bad_bounds_types_values_and_conflicts() {
    let valid = projection_record(1);
    for end in 0..valid.len() {
        assert_eq!(projection_preference(&valid[..end]), None);
    }
    let mut invalid = valid.clone();
    invalid[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(projection_preference(&invalid), None);
    let mut invalid = valid.clone();
    let suffix = invalid.len() - preference::LEN;
    invalid[suffix - 1] = 1;
    assert_eq!(projection_preference(&invalid), None);
    let mut invalid = valid.clone();
    invalid[suffix + preference::KIND..suffix + preference::KIND + 4]
        .copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(projection_preference(&invalid), None);
    assert_eq!(projection_preference(&projection_record(2)), None);
    let mut repeated = valid.clone();
    repeated.extend(&valid);
    assert_eq!(
        projection_preference(&repeated),
        Some(ProjectionAngle::Third)
    );
    repeated.extend(projection_record(0));
    assert_eq!(projection_preference(&repeated), None);
}

#[test]
fn typed_relations_keep_unique_models_and_class_qualify_endpoints() {
    let relation = |id, source: u32, target: u32| {
        let mut body = vec![0; typed_relation::LEN];
        body[typed_relation::SOURCE..typed_relation::SOURCE + 4]
            .copy_from_slice(&source.to_le_bytes());
        body[typed_relation::TARGET..typed_relation::TARGET + 4]
            .copy_from_slice(&target.to_le_bytes());
        Object {
            id,
            form: 2,
            flags: 0,
            body,
        }
    };
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; model_occurrence::LEN],
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: vec![0; model_occurrence::LEN],
        },
        Object {
            id: 3,
            form: 1,
            flags: 0,
            body: vec![0; header::LEN],
        },
        Object {
            id: 4,
            form: 1,
            flags: 0,
            body: vec![0; header::LEN],
        },
        relation(5, 1, 3),
        relation(6, 1, 3),
        relation(7, 1, 4),
        relation(8, 2, 4),
        relation(9, 3, 1),
        relation(10, 1, 99),
        relation(11, 99, 3),
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "CLSID_JModelOccurrence",
            "CLSID_JDrawingView3d",
            "CLSID_JDraftTypedRelation",
        ],
        &[],
    ))
    .unwrap();
    let models = view_model_occurrences(&cluster, &types);
    assert_eq!(models.len(), 2);
    assert_eq!(models[&3], BTreeSet::from([1]));
    assert_eq!(models[&4], BTreeSet::from([1, 2]));
}

#[test]
fn document_projection_is_transferred_to_working_sheets() {
    let objects = [
        Object {
            id: 4,
            form: 0,
            flags: 0,
            body: vec![0; 28],
        },
        drawing_sheet(1, 1, 0, "Sheet"),
        drawing_group(&[1]),
        Object {
            id: 5,
            form: 3,
            flags: 0,
            body: projection_record(1),
        },
        Object {
            id: 6,
            form: 3,
            flags: 0,
            body: Vec::new(),
        },
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "JPrefPersist",
        ],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
    assert_eq!(charged(&losses, Loss::DrawingViewProjectionAssumed), 1);
    let projection = ir
        .model
        .drawings
        .iter()
        .find_map(|drawing| match &drawing.definition {
            DrawingDefinition::Sheet(sheet) => sheet.projection,
            _ => None,
        });
    assert_eq!(projection, Some(ProjectionAngle::Third));
}

#[test]
fn view_keeps_model_target_when_document_path_is_unread() {
    let objects = [Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; header::LEN],
    }];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JDrawingView3d"], &[])).unwrap();
    let product = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "external-document"),
        2u32,
    );
    for path_read in [false, true] {
        let models = BTreeMap::from([(1, (product.clone(), path_read))]);
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        views(
            &cluster,
            &types,
            &BTreeMap::new(),
            &models,
            Some(ProjectionAngle::Third),
            &mut ir,
            &mut losses,
        );
        let DrawingDefinition::View(view) = &ir.model.drawings[0].definition else {
            panic!("view");
        };
        assert_eq!(
            view.shows,
            vec![InstanceTarget::new(PmiTarget::Product {
                product: product.clone()
            })]
        );
        assert_eq!(
            charged(&losses, Loss::DrawingViewModelUnread),
            usize::from(!path_read)
        );
    }
}

#[test]
fn shortened_linear_prefix_preserves_value_members_and_definition_points() {
    let mut body = vec![0; 400];
    body[..2].copy_from_slice(&257u16.to_le_bytes());
    body[legacy_dim::COUNT..legacy_dim::COUNT + 4].copy_from_slice(&2u32.to_le_bytes());
    body[legacy_dim::MEMBER..legacy_dim::MEMBER + 4].copy_from_slice(&17u32.to_le_bytes());
    body[dh::REFERENCE_COUNT..dh::REFERENCE_COUNT + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let at = legacy_dim::LEN + 2 * dr::LEN;
    for (offset, value) in [
        (0, 0.125f64),
        (dv::ANCHOR_X, 0.01),
        (dv::ANCHOR_Y, 0.02),
        (legacy_end::X, 0.135),
        (legacy_end::Y, 0.02),
    ] {
        body[at + offset..at + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let (kind, value, base) = dimension(&body).unwrap();
    assert_eq!(kind, PmiDimensionKind::Linear);
    assert_eq!(value, PmiValue::new(125.0, PmiQuantity::Length).unwrap());
    assert_eq!(base, at);
    assert_eq!(dimension_members(&body).unwrap()[0], 17);
    assert_eq!(text_offset(&body), None);
    assert_eq!(View::f64_le_at(&body, base + legacy_end::X), Some(0.135));
    body[legacy_dim::COUNT..legacy_dim::COUNT + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(dimension(&body).is_none());
}

#[test]
fn dimension_targets_use_unique_primary_curve_indices() {
    use crate::layout::{drawing_curve_line as cl, drawing_curve_table as ct};
    for edges in [vec![52_u32, 24], vec![52, 24, 52]] {
        let mut table = vec![0; ct::LEN];
        table[ct::COUNT..ct::COUNT + 4]
            .copy_from_slice(&u32::try_from(edges.len()).expect("count").to_le_bytes());
        for edge in &edges {
            let mut line = vec![0; cl::LEN];
            line[0] = 0x67;
            line[cl::DX..cl::DX + 8].copy_from_slice(&1.0_f64.to_le_bytes());
            line[cl::PARAMETER_END..cl::PARAMETER_END + 8]
                .copy_from_slice(&0.125_f64.to_le_bytes());
            line[cl::EDGE..cl::EDGE + 4].copy_from_slice(&edge.to_le_bytes());
            table.extend(line);
        }
        let (ir, losses) = transfer_attached_dimension_table(&[4], 259, Some(table.clone()));
        let annotation = attached_dimension(&ir);
        let first = if edges.len() == 2 {
            InstanceTarget::new(PmiTarget::ViewElement {
                view: id(4),
                element: Some(ViewElementRef::Curve(0)),
            })
        } else {
            edge_target(4, 52)
        };
        assert_eq!(
            annotation.targets,
            [
                first,
                InstanceTarget::new(PmiTarget::ViewElement {
                    view: id(4),
                    element: Some(ViewElementRef::Curve(1)),
                })
            ]
        );
        assert_eq!(
            charged(&losses, Loss::DrawingDimensionTargetAssumed),
            usize::from(edges.len() != 2)
        );
        table.truncate(table.len() - 1);
        assert!(table_curve_indices(&table).is_empty());
    }
}

#[test]
fn dimension_curve_indices_count_conic_segments() {
    let mut segmented = synthetic_conic(0x73, 0.25, cs::LEN + 2 + 8 + 4);
    segmented[cp::FORM] = 6;
    segmented[cs::COUNT..cs::COUNT + 4].copy_from_slice(&2_u32.to_le_bytes());
    segmented[cs::LEN + 2..cs::LEN + 10].copy_from_slice(&std::f64::consts::PI.to_le_bytes());
    let edge = segmented.len() - 4;
    segmented[edge..].copy_from_slice(&91_u32.to_le_bytes());
    let mut circle = synthetic_conic(0x73, 1.0, cc::LEN);
    circle[cc::EDGE..cc::EDGE + 4].copy_from_slice(&92_u32.to_le_bytes());
    let mut table = vec![0; ct::LEN];
    table[ct::COUNT..ct::COUNT + 4].copy_from_slice(&2_u32.to_le_bytes());
    table.extend(segmented);
    table.extend(circle);
    assert_eq!(
        table_curve_indices(&table),
        BTreeMap::from([(91, vec![0, 1]), (92, vec![2])])
    );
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

fn synthetic_annotation(balloon: bool) -> Vec<u8> {
    let object = crate::test_support::drawing_text(1, balloon, "Note α\r\nSecond line");
    let (bytes, map) = cluster_and_map(&[object]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    cluster.object(1).unwrap().bytes.to_vec()
}

#[test]
fn note_counted_utf16_preserves_unicode_and_lines() {
    assert_eq!(
        annotation_text("CLSID_JTextBox", &synthetic_annotation(false)).as_deref(),
        Some("Note α\nSecond line")
    );
}

#[test]
fn balloon_count_includes_terminal_nul() {
    assert_eq!(
        annotation_text("CLSID_JBalloon", &synthetic_annotation(true)).as_deref(),
        Some("Note α\nSecond line")
    );
}

#[test]
fn truncated_annotation_count_cannot_read_past_object() {
    for (class, balloon) in [("CLSID_JTextBox", false), ("CLSID_JBalloon", true)] {
        let mut bytes = synthetic_annotation(balloon);
        bytes.pop();
        assert!(annotation_text(class, &bytes).is_none());
    }
}

#[test]
fn wrong_annotation_class_is_not_text() {
    assert!(annotation_text("CLSID_JDim", &synthetic_annotation(false)).is_none());
}

fn transfer_text(lists: &[&[u32]], texts: Vec<Object>) -> (CadIr, Vec<LossNote>) {
    let mut objects = Vec::new();
    let mut sheets = Vec::new();
    for (index, references) in lists.iter().enumerate() {
        let sheet_id = u32::try_from(index + 1).unwrap();
        sheets.push(sheet_id);
        let mut sheet = drawing_sheet(sheet_id, 1, 0, "Sheet");
        let prefix: Vec<u8> = references.iter().flat_map(|id| id.to_le_bytes()).collect();
        sheet.body.splice(..4, prefix);
        objects.push(sheet);
    }
    objects.push(drawing_group(&sheets));
    for mut text in texts {
        text.form = if text.id == 60 { 4 } else { 3 };
        objects.push(text);
    }
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let table = type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JTextBox",
            "CLSID_JBalloon",
        ],
        &[],
    );
    let types = TypeTable::parse(&table).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
    (ir, losses)
}

fn presentation(annotation: &PmiAnnotation) -> &Presentation {
    let PmiDefinition::Presentation(presentation) = &annotation.definition else {
        panic!("expected a presentation");
    };
    presentation
}

#[test]
fn a_note_and_a_balloon_are_placed_on_their_sheet() {
    use crate::test_support::drawing_text;
    let (ir, losses) = transfer_text(
        &[&[50, 60]],
        vec![
            drawing_text(50, false, "Break edges"),
            drawing_text(60, true, "7"),
        ],
    );
    assert_eq!(ir.model.pmi.len(), 2);
    let note = presentation(&ir.model.pmi[0]);
    assert_eq!(note.text.as_deref(), Some("Break edges"));
    let Some(Placement::Drawing { on, at, .. }) = &note.placement else {
        panic!("expected a sheet placement");
    };
    assert_eq!(*on, id(1));
    let at = at.unwrap().get();
    assert!((at[0] - 30.0).abs() < 1.0e-9 && (at[1] - 70.0).abs() < 1.0e-9);
    let balloon = presentation(&ir.model.pmi[1]);
    assert_eq!(balloon.text.as_deref(), Some("7"));
    assert!(matches!(
        &balloon.placement,
        Some(Placement::Drawing { at: None, .. })
    ));
    assert_eq!(charged(&losses, Loss::DrawingAnnotationAssumed), 2);
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
    assert_eq!(charged(&losses, Loss::DrawingBalloonUnread), 0);
}

#[test]
fn text_boxes_outside_one_working_sheet_are_counted_once() {
    use crate::test_support::drawing_text;
    let (ir, losses) = transfer_text(
        &[&[50], &[50]],
        vec![
            drawing_text(50, false, "On two sheets"),
            drawing_text(51, false, "On no sheet"),
            drawing_text(52, false, "On no sheet"),
        ],
    );
    assert!(ir.model.pmi.is_empty());
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 1);
    assert_eq!(charged(&losses, Loss::DrawingAnnotationAssumed), 0);
}

#[test]
fn a_text_box_with_a_position_that_is_not_finite_keeps_its_text() {
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.body[..8].copy_from_slice(&f64::NAN.to_le_bytes());
    let (ir, _) = transfer_text(&[&[50]], vec![text]);
    assert!(matches!(
        presentation(&ir.model.pmi[0]).placement,
        Some(Placement::Drawing { at: None, .. })
    ));
}

fn shown_background_owners(two_sheets: bool) -> BTreeMap<u32, Vec<DrawingId>> {
    let mut background = drawing_sheet(10, 1, 0, "Background");
    background.body.splice(..4, 50_u32.to_le_bytes());
    let wrapper = Object {
        id: 20,
        form: 3,
        flags: 0,
        body: 10_u32.to_le_bytes().to_vec(),
    };
    let (bytes, map) = cluster_and_map(&[background, wrapper]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JBackgroundSheetWrapper",
        ],
        &[],
    ))
    .unwrap();
    let sheets = if two_sheets {
        vec![id(1), id(2)]
    } else {
        vec![id(1)]
    };
    background_owners(&cluster, &types, &BTreeMap::from([(20, sheets)]))
}

#[test]
fn background_wrapper_transfers_annotation_ownership() {
    let owners = shown_background_owners(false);
    assert_eq!(owners.get(&50), Some(&vec![id(1)]));
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 3;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JTextBox",
        ],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&BTreeMap::new(), &owners],
        &mut ir,
        &mut losses,
    );
    assert_eq!(ir.model.pmi.len(), 1);
    assert!(matches!(&presentation(&ir.model.pmi[0]).placement,
        Some(Placement::Drawing { on, .. }) if *on == id(1)));
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
}

#[test]
fn a_shared_background_states_its_text_on_each_sheet() {
    let owners = shown_background_owners(true);
    assert_eq!(owners.get(&50).unwrap().len(), 2);
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 3;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JTextBox",
        ],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&BTreeMap::new(), &owners],
        &mut ir,
        &mut losses,
    );
    let sheets: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &presentation(annotation).placement {
            Some(Placement::Drawing { on, .. }) => Some(on.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(sheets, [id(1), id(2)]);
    assert_ne!(ir.model.pmi[0].id, ir.model.pmi[1].id);
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
}

#[test]
fn two_working_sheets_that_list_one_text_box_keep_it_counted() {
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 0;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JTextBox"], &[])).unwrap();
    let direct = BTreeMap::from([(50, vec![id(1), id(2)])]);
    let background = BTreeMap::from([(50, vec![id(1)])]);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&direct, &background],
        &mut ir,
        &mut losses,
    );
    assert!(ir.model.pmi.is_empty());
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 1);
}
