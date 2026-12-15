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
            (cl::LENGTH, 0.3),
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
        table[ct::LEN + cl::LENGTH..ct::LEN + cl::LENGTH + 8].copy_from_slice(&1f64.to_le_bytes());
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
    body[at + cl::LENGTH..at + cl::LENGTH + 8].copy_from_slice(&0.012f64.to_le_bytes());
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
    body[at + cl::LENGTH..at + cl::LENGTH + 8].copy_from_slice(&0.012f64.to_le_bytes());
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
