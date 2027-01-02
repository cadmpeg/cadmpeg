// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
mod complete_arcs;
mod sheet_backgrounds;
mod view_tables;

use super::*;
use crate::psm::SpaceMap;
use crate::test_support::{
    break_stream, cluster_and_map, document, drawing_group, drawing_sheet, type_table, Object,
};
use crate::SolidEdgeCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use view_tables::{table_body, table_curve_indices, table_curves, TABLE_COUNT, TABLE_PREFIX};

#[track_caller]
fn first_sheet(ir: &CadIr) -> &cadmpeg_ir::drawings::Sheet {
    let DrawingDefinition::Sheet(sheet) = &ir.model.drawings[0].definition else {
        panic!("sheet");
    };
    sheet
}

#[track_caller]
fn listed_view(ir: &CadIr) -> &cadmpeg_ir::drawings::View {
    let DrawingDefinition::View(view) = &ir.model.drawings[1].definition else {
        panic!("view");
    };
    view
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
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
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
    let maps = [(0, SpaceMap::parse(&map).expect("space map"))];
    let cluster = Cluster::parse_many(&bytes, &maps).expect("cluster");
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
        let sheet = first_sheet(&ir);
        assert_eq!(sheet.items.len(), 1);
        assert_eq!(sheet.items[0].drawing, id(4));
        assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
        let view = listed_view(&ir);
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
            let view = listed_view(&ir);
            assert_eq!(view.scale, PositiveReal::new(scale));
            assert!(matches!(
                (&view.derivation, shift),
                (Some(ViewDerivation::Detail { .. }), 14)
                    | (Some(ViewDerivation::Section { .. }), 6 | 16 | 22)
            ));
            let sheet = first_sheet(&ir);
            assert_eq!(sheet.items[0].position, FiniteVector::new([200.0, 150.0]));
            assert_eq!(loss_count(&losses, "drawing.view-form-unread"), 0);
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

fn transfer_attached_dimension(views: &[u32]) -> (CadIr, Vec<LossNote>) {
    transfer_attached_dimension_kind(views, 259)
}

fn transfer_attached_dimension_kind(views: &[u32], selector: u16) -> (CadIr, Vec<LossNote>) {
    transfer_attached_dimension_table(views, selector, None, "CLSID_JDim")
}

fn transfer_attached_dimension_table(
    views: &[u32],
    selector: u16,
    table: Option<Vec<u8>>,
    dimension_class: &str,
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
    let maps = [(0, SpaceMap::parse(&map).expect("space map"))];
    let cluster = Cluster::parse_many(&bytes, &maps).expect("cluster");
    let table = type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JDrawingView3d",
            "CLSID_ViewTable",
            "CLSID_JMembassy",
            "CLSID_EdgeBroker",
            dimension_class,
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
fn view_table_lines_circle_and_unknown() {
    let mut body = table_body(TABLE_PREFIX + 2 * cl::LEN + cc::LEN + 1);
    body[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&4u32.to_le_bytes());
    for at in [TABLE_PREFIX, TABLE_PREFIX + cl::LEN] {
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
    let at = TABLE_PREFIX + 2 * cl::LEN;
    body[at] = 0x73;
    body[at + cc::RADIUS..at + cc::RADIUS + 8].copy_from_slice(&0.025f64.to_le_bytes());
    body[at + cp::RATIO..at + cp::RATIO + 8].copy_from_slice(&1.0f64.to_le_bytes());
    body[at + cc::LEN] = 0xff;
    let mut losses = Vec::new();
    let curves = table_curves(&body, &mut losses);
    assert_eq!(curves.len(), 3);
    let DrawingCurveGeometry::Line { start, end } = &curves.first().expect("first line").geometry
    else {
        panic!("line kind")
    };
    assert_eq!(
        *start,
        cadmpeg_ir::scalar::FiniteVector::new([100.0, 200.0]).expect("finite start")
    );
    assert_eq!(
        *end,
        cadmpeg_ir::scalar::FiniteVector::new([400.0, 200.0]).expect("finite end")
    );
    let DrawingCurveGeometry::Circle { radius, .. } = &curves[2].geometry else {
        panic!("circle kind")
    };
    assert_eq!(
        *radius,
        cadmpeg_ir::scalar::PositiveLength::new(25.0).expect("positive radius")
    );
    assert!(!losses.is_empty());
    body.truncate(TABLE_PREFIX + cl::LEN - 1);
    assert!(table_curves(&body, &mut Vec::new()).is_empty());
}

#[test]
fn curve_owners_pair_counts_and_keep_direct_route() {
    for (view_count, direct, expected) in [(1, false, 1), (2, false, 0), (2, true, 1)] {
        let mut table = table_body(TABLE_PREFIX + cl::LEN);
        table[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&1u32.to_le_bytes());
        table[TABLE_PREFIX] = 0x67;
        table[TABLE_PREFIX + cl::DX..TABLE_PREFIX + cl::DX + 8]
            .copy_from_slice(&1f64.to_le_bytes());
        table[TABLE_PREFIX + cl::PARAMETER_END..TABLE_PREFIX + cl::PARAMETER_END + 8]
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
        let maps = [(0, SpaceMap::parse(&map).expect("map"))];
        let cluster = Cluster::parse_many(&bytes, &maps).expect("cluster");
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
        let maps = [(0, SpaceMap::parse(&map).expect("map"))];
        let cluster = Cluster::parse_many(&bytes, &maps).expect("cluster");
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
    let raw = synthetic_conic(0x73, 2.0, cc::LEN);
    let (_, entries) = curve_record(&raw).expect("ellipse with the longer second axis");
    let DrawingCurveGeometry::Ellipse { radii, major, .. } = entries[0].geometry else {
        panic!("ellipse")
    };
    assert_eq!(radii.map(PositiveLength::get), [64.0, 32.0]);
    assert_eq!(major.get(), [0.0, 1.0]);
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
    raw.extend_from_slice(&[1, 0]);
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
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "CLSID_JModelOccurrence",
            "CLSID_JDrawingView3d",
            "CLSID_JDraftTypedRelation",
        ],
        &[],
    ))
    .unwrap();
    let models = view_sources(&cluster, &types, "CLSID_JModelOccurrence");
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
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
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
fn dimension_targets_use_unique_primary_curve_indices() {
    for edges in [vec![52_u32, 24], vec![52, 24, 52]] {
        let mut table = table_body(TABLE_PREFIX);
        table[TABLE_COUNT..TABLE_COUNT + 4]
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
        let (ir, losses) =
            transfer_attached_dimension_table(&[4], 259, Some(table.clone()), "CLSID_JDim");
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
fn unreadable_drawing_stream_keeps_the_decode() {
    let (cluster, map) = cluster_and_map(&[drawing_sheet(1, 1, 0, "First"), drawing_group(&[1])]);
    let file = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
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
                && (loss.message.contains("could not be read")
                    || loss.message.contains("damaged sector chain"))
        }));
    }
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
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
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
fn multiple_sheet_groups_and_duplicate_targets_do_not_collide_silently() {
    let mut group_two = drawing_group(&[2, 1]);
    group_two.id = 11;
    let objects = [
        drawing_sheet(1, 1, 0, "Sheet1"),
        drawing_sheet(2, 1, 0, "Sheet2"),
        drawing_group(&[1]),
        group_two,
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let table = type_table(
        &["JSheets Object", "JSheet Object", "CLSID_JSheetGroup"],
        &[],
    );
    let types = TypeTable::parse(&table).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    transfer(&cluster, &types, &BTreeMap::new(), &mut ir, &mut losses);
    let set = ir
        .model
        .drawings
        .iter()
        .find_map(|d| match &d.definition {
            DrawingDefinition::Set(set) => Some(set),
            _ => None,
        })
        .expect("set");
    let numbers: Vec<_> = set
        .sheets
        .iter()
        .map(|s| {
            s.number
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
        })
        .collect();
    let unique: std::collections::BTreeSet<_> = numbers.iter().copied().collect();
    assert_eq!(
        unique.len(),
        numbers.len(),
        "sheet numbers collided across sheet groups: {numbers:?}"
    );
    assert!(
        charged(&losses, Loss::DrawingSheetReferenceUnresolved) > 0,
        "expected loss for duplicate sheet reference or multiple sheet groups: {losses:?}"
    );
}

#[test]
fn unordered_segmented_circle_angles_are_rejected_without_fallback() {
    let count: usize = 3;
    let count_at = cc::LEN - 4;
    let display_at = cc::LEN;
    let angles_at = display_at + count;
    let edge_at = angles_at + (count - 1) * 8;
    let size = edge_at + 4;
    let mut raw = synthetic_conic(0x73, 1.0, size);
    raw[cp::FORM] = 6;
    raw[count_at..count_at + 4].copy_from_slice(&u32::try_from(count).unwrap().to_le_bytes());
    raw[display_at..display_at + count].copy_from_slice(&[1, 2, 1]);
    // Out-of-order split angles: 2.0 then 1.0.
    raw[angles_at..angles_at + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    raw[angles_at + 8..angles_at + 16].copy_from_slice(&1.0_f64.to_le_bytes());
    let mut body = table_body(TABLE_PREFIX + raw.len());
    body[TABLE_COUNT..TABLE_COUNT + 4].copy_from_slice(&1_u32.to_le_bytes());
    body[TABLE_PREFIX..TABLE_PREFIX + raw.len()].copy_from_slice(&raw);
    let mut losses = Vec::new();
    let curves = table_curves(&body, &mut losses);
    assert!(
        curves.is_empty(),
        "malformed segmented circle must not be accepted via fallback: {curves:?}"
    );
    assert_eq!(charged(&losses, Loss::DrawingCurveSegmentsUnread), 0);
}
