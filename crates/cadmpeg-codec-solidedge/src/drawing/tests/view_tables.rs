// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;

/// The length of a view-table prefix with three entries and one group header.
pub(super) const TABLE_PREFIX: usize = ct::LEN + 3 * cte::LEN + cgl::LEN + cg::LEN;
/// The offset of the primary record count of the first group in that prefix.
pub(super) const TABLE_COUNT: usize = TABLE_PREFIX - cg::LEN + cg::COUNT;

/// A zeroed view table of `size` bytes with three prefix entries and one group.
pub(super) fn table_body(size: usize) -> Vec<u8> {
    let mut body = prefix(3, 1);
    body.extend(group_header(0));
    body.resize(size, 0);
    body
}

pub(super) fn table_curves(body: &[u8], losses: &mut Vec<LossNote>) -> Vec<DrawingCurve> {
    curve_table(body, losses).curves
}

pub(super) fn table_curve_indices(body: &[u8]) -> BTreeMap<u32, Vec<u32>> {
    curve_table(body, &mut Vec::new()).edges
}

fn prefix(entries: u32, groups: u32) -> Vec<u8> {
    let mut body = vec![0; ct::LEN];
    body[ct::ENTRY_COUNT..ct::ENTRY_COUNT + 4].copy_from_slice(&entries.to_le_bytes());
    for _ in 0..entries {
        body.extend([7; cte::LEN]);
    }
    let mut list = [0; cgl::LEN];
    list[cgl::GROUP_COUNT..].copy_from_slice(&groups.to_le_bytes());
    body.extend(list);
    body
}

fn group_header(count: u32) -> [u8; cg::LEN] {
    let mut header = [0; cg::LEN];
    header[cg::MARKER..cg::MARKER + 4].copy_from_slice(&cg::MARKER_VALUE.to_le_bytes());
    header[cg::COUNT..].copy_from_slice(&count.to_le_bytes());
    header
}

/// A line along x from the origin with `length` metres.
fn line(length: f64, selector: u8, edge: u32) -> Vec<u8> {
    let mut raw = vec![0; cl::LEN];
    raw[0] = 0x67;
    raw[cl::DX..cl::DX + 8].copy_from_slice(&1.0_f64.to_le_bytes());
    raw[cl::PARAMETER_END..cl::PARAMETER_END + 8].copy_from_slice(&length.to_le_bytes());
    raw[cl::FLAG] = selector;
    raw[cl::EDGE..].copy_from_slice(&edge.to_le_bytes());
    raw
}

/// A complete circle or ellipse about the origin.
fn complete_conic(ratio: f64, selector: u8, edge: u32) -> Vec<u8> {
    let mut raw = synthetic_conic(0x73, ratio, cc::LEN);
    raw[cp::FORM] = selector;
    raw[cc::LEN - 4..].copy_from_slice(&edge.to_le_bytes());
    raw
}

/// A group with its secondary records and `pairs` pairs after them.
fn group(primary: &[Vec<u8>], secondary: &[Vec<u8>], pairs: u32) -> Vec<u8> {
    let count = |records: &[Vec<u8>]| u32::try_from(records.len()).expect("record count");
    let mut bytes = group_header(count(primary)).to_vec();
    bytes.extend(primary.concat());
    bytes.extend(count(secondary).to_le_bytes());
    for record in secondary {
        bytes.extend(record);
        bytes.extend([1, 0]);
    }
    bytes.extend([0; 8]);
    bytes.extend(pairs.to_le_bytes());
    for pair in 0..pairs {
        bytes.extend((pair + 1).to_le_bytes());
        bytes.extend((pair + 2).to_le_bytes());
    }
    bytes.extend([0; 4]);
    bytes
}

fn table(entries: u32, groups: &[Vec<u8>]) -> Vec<u8> {
    let mut body = prefix(entries, u32::try_from(groups.len()).expect("group count"));
    body.extend(groups.concat());
    body
}

fn line_ends(curves: &[DrawingCurve]) -> Vec<f64> {
    curves
        .iter()
        .map(|curve| {
            let DrawingCurveGeometry::Line { end, .. } = &curve.geometry else {
                panic!("line")
            };
            end.get()[0].round()
        })
        .collect()
}

#[test]
fn every_group_of_a_view_table_is_read() {
    for entries in [0, 3, 4, 8] {
        let body = table(
            entries,
            &[
                group(&[line(0.01, 1, 11)], &[line(0.02, 1, 3)], 2),
                group(&[], &[], 0),
                group(&[line(0.03, 1, 12), line(0.04, 1, 11)], &[], 0),
            ],
        );
        let mut losses = Vec::new();
        let read = curve_table(&body, &mut losses);
        assert_eq!(line_ends(&read.curves), [10.0, 20.0, 30.0, 40.0]);
        assert_eq!(
            read.edges,
            BTreeMap::from([(11, vec![0, 3]), (12, vec![2])])
        );
        assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 0);
    }
}

#[test]
fn an_unknown_record_between_two_lines_is_skipped_and_counted() {
    let body = table(
        3,
        &[
            group(
                &[line(0.01, 1, 1), vec![0xee; 29], line(0.02, 1, 2)],
                &[],
                0,
            ),
            group(&[line(0.03, 1, 3)], &[], 0),
        ],
    );
    let mut losses = Vec::new();
    let read = curve_table(&body, &mut losses);
    assert_eq!(line_ends(&read.curves), [10.0, 20.0, 30.0]);
    assert!(read.edges.is_empty());
    let unread = losses
        .iter()
        .filter(|loss| loss.code == Loss::DrawingCurveUnread.note("").code)
        .map(|loss| loss.count)
        .collect::<Vec<_>>();
    assert_eq!(unread, [Some(1)]);
}

#[test]
fn a_view_table_cut_short_keeps_the_records_before_the_cut() {
    let body = table(
        3,
        &[
            group(&[line(0.01, 1, 1)], &[], 0),
            group(&[line(0.02, 1, 2), line(0.03, 1, 3)], &[], 0),
        ],
    );
    let cut = body.len() - 20 - 1;
    let mut losses = Vec::new();
    let read = curve_table(&body[..cut], &mut losses);
    assert_eq!(line_ends(&read.curves), [10.0, 20.0]);
    assert!(read.edges.is_empty());
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 1);

    let mut losses = Vec::new();
    assert!(table_curves(&body[..=ct::LEN], &mut losses).is_empty());
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 1);
}

/// A quarter circle of radius 10 mm as a rational quadratic spline.
fn quarter_circle(selector: u8) -> Vec<u8> {
    let mut raw = vec![0x7f];
    raw.extend(3_u32.to_le_bytes());
    for value in [0.01_f64, 0.0, 0.01, 0.01, 0.0, 0.01] {
        raw.extend(value.to_le_bytes());
    }
    raw.extend(1_u32.to_le_bytes());
    for weight in [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0] {
        raw.extend(weight.to_le_bytes());
    }
    raw.extend(6_u32.to_le_bytes());
    for knot in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 1.0] {
        raw.extend(knot.to_le_bytes());
    }
    let mut tail = [0; st::LEN];
    tail[st::ORDER] = 3;
    tail[st::POLYNOMIAL] = 1;
    tail[st::LEN - 5] = selector;
    raw.extend(tail);
    raw
}

#[test]
fn a_rational_spline_keeps_its_weights_and_the_next_record() {
    let body = table(3, &[group(&[quarter_circle(1), line(0.02, 1, 2)], &[], 0)]);
    let mut losses = Vec::new();
    let curves = table_curves(&body, &mut losses);
    assert_eq!(curves.len(), 2);
    assert_eq!(line_ends(&curves[1..]), [20.0]);
    let DrawingCurveGeometry::Nurbs { nurbs } = &curves[0].geometry else {
        panic!("spline")
    };
    let PcurveNurbsPoles::Rational { points } = nurbs.pole_rows().to_raw() else {
        panic!("rational poles")
    };
    assert!((points[1].weight.get() - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 0);
}

#[test]
fn a_rational_spline_interval_stays_on_the_circle() {
    let mut raw = quarter_circle(6);
    let edge = raw.split_off(raw.len() - 4);
    raw.extend(2_u32.to_le_bytes());
    raw.extend([1, 4]);
    raw.extend(0.5_f64.to_le_bytes());
    raw.extend(edge);
    let (size, curves) = curve_record(&raw).expect("segmented rational spline");
    assert_eq!(size, raw.len());
    assert_eq!(curves.len(), 2);
    let DrawingCurveGeometry::Nurbs { nurbs } = &curves[0].geometry else {
        panic!("spline")
    };
    let PcurveNurbsPoles::Rational { points } = nurbs.pole_rows().to_raw() else {
        panic!("rational poles")
    };
    let end = points.last().expect("last pole").point;
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((end.u - half).abs() < 1e-9 && (end.v - half).abs() < 1e-9);
}

#[test]
fn a_typed_relation_selects_the_table_of_each_view() {
    let view = |id| Object {
        id,
        form: 0,
        flags: 0,
        body: vec![0; link::LEN],
    };
    let view_table = |id, length| Object {
        id,
        form: 1,
        flags: 0,
        body: table(3, &[group(&[line(length, 1, 1)], &[], 0)]),
    };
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
    let (bytes, map) = cluster_and_map(&[
        view(1),
        view(2),
        view_table(3, 0.03),
        view_table(4, 0.04),
        view_table(5, 0.05),
        relation(6, 4, 1),
        relation(7, 3, 2),
    ]);
    let maps = [(0, SpaceMap::parse(&map).expect("map"))];
    let cluster = Cluster::parse_many(&bytes, &maps).expect("cluster");
    let types = TypeTable::parse(&type_table(
        &[
            "CLSID_JDrawingView3d",
            "CLSID_ViewTable",
            "CLSID_JDraftTypedRelation",
        ],
        &[],
    ))
    .expect("types");
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let edges = views(
        &cluster,
        &types,
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
        &mut ir,
        &mut losses,
    );
    let ends = ir
        .model
        .drawings
        .iter()
        .map(|drawing| {
            let DrawingDefinition::View(view) = &drawing.definition else {
                panic!("view")
            };
            line_ends(&view.curves)
        })
        .collect::<Vec<_>>();
    assert_eq!(ends, [[40.0], [30.0]]);
    assert_eq!(edges[&(1, 1)], [0]);
    assert_eq!(charged(&losses, Loss::DrawingCurveOwnerAssumed), 0);
    assert_eq!(charged(&losses, Loss::DrawingCurveOwnerUnread), 0);
}

#[test]
fn curve_selectors_state_the_hidden_line_class() {
    use CurveVisibility::{Hidden, Visible};
    let expected = [
        (1, Some(true), Some(Visible)),
        (2, Some(true), Some(Hidden)),
        (3, Some(true), Some(Hidden)),
        (4, Some(false), None),
        (10, Some(false), None),
        (11, Some(false), None),
    ];
    for (selector, displayed, visibility) in expected {
        let body = table(
            3,
            &[group(
                &[line(0.01, selector, 1)],
                &[line(0.02, selector, 2)],
                0,
            )],
        );
        for curve in table_curves(&body, &mut Vec::new()) {
            assert_eq!((curve.displayed, curve.visibility), (displayed, visibility));
        }
        for ratio in [1.0, 0.25] {
            let (size, curves) = curve_record(&complete_conic(ratio, selector, 1)).expect("conic");
            assert_eq!((size, curves.len()), (cc::LEN, 1));
            assert_eq!(
                (curves[0].displayed, curves[0].visibility),
                (displayed, visibility)
            );
        }
        let mut raw = line(0.02, 6, 1);
        let edge = raw.split_off(cl::EDGE);
        raw.extend(2_u32.to_le_bytes());
        raw.extend([0, selector]);
        raw.extend(0.01_f64.to_le_bytes());
        raw.extend(edge);
        let (_, curves) = curve_record(&raw).expect("line intervals");
        assert_eq!(
            (curves[0].displayed, curves[0].visibility),
            (Some(false), None)
        );
        assert_eq!(
            (curves[1].displayed, curves[1].visibility),
            (displayed, visibility)
        );
    }
}

#[test]
fn hidden_complete_conics_keep_the_curves_after_them() {
    for ratio in [1.0, 0.25] {
        let hidden = |edge| complete_conic(ratio, 2, edge);
        let body = table(
            3,
            &[
                group(&[hidden(1), hidden(2)], &[hidden(3)], 0),
                group(&[line(0.02, 1, 4)], &[], 0),
            ],
        );
        let mut losses = Vec::new();
        let read = curve_table(&body, &mut losses);
        assert_eq!(read.curves.len(), 4);
        assert!(read.curves[..3]
            .iter()
            .all(|curve| curve.visibility == Some(CurveVisibility::Hidden)));
        assert_eq!(line_ends(&read.curves[3..]), [20.0]);
        assert_eq!(read.edges.keys().copied().collect::<Vec<_>>(), [1, 2, 4]);
        assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 0);
    }
}

#[test]
fn an_unread_later_group_leaves_no_model_identifier_positions() {
    let mut second = group(&[line(0.02, 1, 1)], &[], 0);
    second[cg::MARKER] = 0;
    let body = table(3, &[group(&[line(0.01, 1, 1)], &[], 0), second]);
    let mut losses = Vec::new();
    let read = curve_table(&body, &mut losses);
    assert_eq!(line_ends(&read.curves), [10.0]);
    assert!(read.edges.is_empty());
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 1);
}

#[test]
fn zero_words_alone_do_not_end_an_unread_record() {
    let body = table(3, &[group(&[line(0.01, 1, 1), vec![0; 64]], &[], 0)]);
    let mut losses = Vec::new();
    let read = curve_table(&body, &mut losses);
    assert_eq!(line_ends(&read.curves), [10.0]);
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 1);

    let body = table(
        3,
        &[group(
            &[line(0.01, 1, 1), vec![0; 64]],
            &[line(0.02, 1, 2)],
            0,
        )],
    );
    let mut losses = Vec::new();
    let read = curve_table(&body, &mut losses);
    assert_eq!(line_ends(&read.curves), [10.0, 20.0]);
    assert_eq!(charged(&losses, Loss::DrawingCurveUnread), 1);
}

#[test]
fn a_view_without_a_position_or_scale_keeps_its_curves() {
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; link::LEN],
        },
        Object {
            id: 9,
            form: 1,
            flags: 0,
            body: table(3, &[group(&[line(0.01, 1, 1)], &[], 0)]),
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
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
        &mut ir,
        &mut losses,
    );
    let DrawingDefinition::View(view) = &ir.model.drawings[0].definition else {
        panic!("view");
    };
    assert_eq!(line_ends(&view.curves), [10.0]);
    assert!(view.scale.is_none());
    assert_eq!(charged(&losses, Loss::DrawingViewFormUnread), 1);
}
