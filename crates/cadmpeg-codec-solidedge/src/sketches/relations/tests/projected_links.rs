// SPDX-License-Identifier: Apache-2.0
//! Links from a projected model edge to its sketch curve (§5.5).
#![allow(clippy::unwrap_used)]

use super::*;
use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::design::ops::sketch::{DerivationMode, EntityDefinition, EntityForm};
use cadmpeg_ir::design::selection::Picks;

mod external_sources;

pub(super) const OFFSET: &str = "CLSID_JOffsetCns2d";
pub(super) const LINK: &str = "LinkCns";
pub(super) const LINK_2D: &str = "CLSID_JLinkCns2d";
const PROXY_HEADER: [u8; 5] = [0xC8, 0x02, 0x93, 0x46, 0x02];
pub(super) const LINE_MARKER: [u8; 19] = [
    0x02, 0xC0, 0x13, 0x4E, 0x2D, 0xD1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
const ARC_MARKER: [u8; 19] = [
    0x02, 0x00, 0x0A, 0x65, 0x9D, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
const CIRCLE_MARKER: [u8; 19] = [
    0x02, 0x80, 0xD2, 0x2A, 0x90, 0xE1, 0xD3, 0xCD, 0x11, 0x8A, 0xEA, 0x08, 0x00, 0x36, 0x01, 0xB4,
    0x4A, 0x00, 0x00,
];
/// The length without pairs and the offset of the first pair of each form.
pub(super) const OFFSET_FORMS: [(usize, usize); 3] = [(42, 40), (40, 40), (36, 36)];

pub(super) type Member = (u32, &'static str, Vec<u8>);

/// What a sketch curve states about its source.
#[derive(Debug, PartialEq)]
pub(super) enum Stated {
    Project,
    Offset(f64),
    Free,
}

pub(super) fn count(result: &DecodeResult, code: SolidEdgeLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.note("").code)
        .count()
}

/// The counts of unread, disagreeing and other-ends losses.
pub(super) fn losses(result: &DecodeResult) -> [usize; 3] {
    [
        SolidEdgeLossCode::SketchRelationsUnread,
        SolidEdgeLossCode::SketchRelationDisagrees,
        SolidEdgeLossCode::SketchProjectionEndsDiffer,
    ]
    .map(|code| count(result, code))
}

pub(super) fn stated(result: &DecodeResult, member: u32) -> Stated {
    let suffix = format!("#{member}");
    let entity = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(&suffix))
        .unwrap();
    let EntityDefinition::Defined { form, solved } = &entity.definition else {
        return Stated::Free;
    };
    assert!(solved.is_some());
    let EntityForm::Derived(derivation) = form.as_ref() else {
        panic!("expected a derived form, got {form:?}");
    };
    match &derivation.mode {
        DerivationMode::Project => Stated::Project,
        DerivationMode::Offset {
            distance: cadmpeg_ir::design::dimension::Dimension::Literal(length),
        } => Stated::Offset(length.get()),
        other => panic!("unexpected mode {other:?}"),
    }
}

fn relations(result: &DecodeResult) -> Vec<&SketchRelation<Planar>> {
    result
        .ir()
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect()
}

/// The ends of the witness of a model operand, in model x and y.
fn witness_ends(operand: &Operand<Planar>) -> [[f64; 2]; 2] {
    let Operand::Model(selection) = operand else {
        panic!("expected a model operand, got {operand:?}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    let witness = pick.witness.as_ref().unwrap();
    witness.endpoints.unwrap().map(|end| {
        let end = end.get();
        [end.x, end.y]
    })
}

fn assert_ends(actual: [[f64; 2]; 2], expected: [[f64; 2]; 2]) {
    for (actual, expected) in actual
        .into_iter()
        .flatten()
        .zip(expected.into_iter().flatten())
    {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }
}

fn line_proxy(id: u32, ends: [f64; 4]) -> Member {
    (
        id,
        "CLSID_JMTopologyProxy",
        make_g2d_proxy(PROXY_HEADER, &LINE_MARKER, &ends, None),
    )
}

/// A proxy of the counterclockwise arc about (0, 0) with radius 10 mm.
fn arc_proxy(id: u32, start: f64, end: f64) -> Member {
    (
        id,
        "CLSID_JMTopologyProxy",
        make_g2d_proxy(
            PROXY_HEADER,
            &ARC_MARKER,
            &[0.0, 0.0, 0.01],
            Some((1, start, end)),
        ),
    )
}

/// A proxy of the circle about (0, 0) with radius 10 mm.
fn circle_proxy(id: u32) -> Member {
    (
        id,
        "CLSID_JMTopologyProxy",
        make_g2d_proxy(PROXY_HEADER, &CIRCLE_MARKER, &[0.0, 0.0, 0.01], None),
    )
}

pub(super) fn line(id: u32, [x0, y0, x1, y1]: [f64; 4]) -> Member {
    (id, "CLSID_JLine2d", line_body(x0, y0, x1, y1))
}

fn arc(id: u32, radius: f64, start: f64, end: f64) -> Member {
    (
        id,
        "CLSID_JArc2d",
        arc_body(0.0, 0.0, radius, 1, start, end),
    )
}

pub(super) fn offset_record(
    (bare_len, first_pair): (usize, usize),
    pairs: &[(u32, u32)],
    distance: f64,
    source_kind: u32,
) -> Vec<u8> {
    let mut body = vec![0_u8; bare_len + 12 * pairs.len() - 8];
    put_u32(&mut body, 8, u32::try_from(pairs.len()).unwrap());
    put_f64(&mut body, 12, distance);
    put_u32(&mut body, 32, source_kind);
    for (index, &(source, result)) in pairs.iter().enumerate() {
        put_u32(&mut body, first_pair + 12 * index, source);
        put_u32(&mut body, first_pair + 12 * index + 4, result);
    }
    body
}

pub(super) fn link_record(len: usize, source: u32, result: u32, kind: u32) -> Vec<u8> {
    let mut body = vec![0_u8; len - 8];
    put_u32(&mut body, 8, source);
    put_u32(&mut body, 12, result);
    put_u32(&mut body, 16, kind);
    body
}

/// The sketch of `curves` with one relation record as member 300.
pub(super) fn sketch(
    curves: Vec<Member>,
    proxies: Vec<Member>,
    class: &'static str,
    record: Vec<u8>,
) -> DecodeResult {
    let mut members: Vec<u32> = curves.iter().map(|(id, _, _)| *id).collect();
    members.push(300);
    let mut objects = curves;
    objects.extend(proxies);
    objects.push((300, class, record));
    let result = decode(build_doc(&members, objects));
    assert_checks(&result);
    result
}

/// Three lines, 20 mm long, at y = 0, 10 and 20 mm.
pub(super) fn row(index: u32) -> [f64; 4] {
    let y = 0.01 * f64::from(index);
    [0.0, y, 0.02, y]
}

#[test]
fn each_offset_form_states_one_and_three_projected_lines() {
    for form in OFFSET_FORMS {
        for pair_count in [1_u32, 3] {
            let curves = (0..pair_count).map(|i| line(200 + i, row(i))).collect();
            let proxies = (0..pair_count)
                .map(|i| line_proxy(400 + i, row(i)))
                .collect();
            let pairs: Vec<_> = (0..pair_count).map(|i| (400 + i, 200 + i)).collect();
            let result = sketch(curves, proxies, OFFSET, offset_record(form, &pairs, 0.0, 1));
            for i in 0..pair_count {
                assert_eq!(stated(&result, 200 + i), Stated::Project, "{form:?}");
            }
            assert_eq!(losses(&result), [0, 0, 0], "{form:?}");
        }
    }
}

#[test]
fn each_offset_form_reads_an_offset_of_two_sketch_curves() {
    for form in OFFSET_FORMS {
        let curves = vec![line(200, row(0)), line(201, row(1))];
        let record = offset_record(form, &[(200, 201)], 0.01, 0);
        let result = sketch(curves, Vec::new(), OFFSET, record);
        assert!(
            matches!(relations(&result)[..], [SketchRelation::Offset(_)]),
            "{form:?}"
        );
        assert_eq!(losses(&result), [0, 0, 0], "{form:?}");
    }
}

#[test]
fn projected_offsets_on_opposite_sides_keep_the_sign_of_each_pair() {
    let curves = vec![line(200, row(0)), line(201, row(2))];
    let proxies = vec![line_proxy(400, row(1)), line_proxy(401, row(1))];
    let record = offset_record(OFFSET_FORMS[0], &[(400, 200), (401, 201)], 0.01, 1);
    let result = sketch(curves, proxies, OFFSET, record);
    for (member, expected) in [(200, -10.0), (201, 10.0)] {
        let Stated::Offset(distance) = stated(&result, member) else {
            panic!("expected an offset derivation");
        };
        assert!((distance - expected).abs() < 1e-6, "{member}: {distance}");
    }
    assert_eq!(losses(&result), [0, 0, 0]);
}

#[test]
fn an_offset_record_one_byte_longer_than_its_form_is_unread() {
    for form in OFFSET_FORMS {
        for pair_count in [1_u32, 3] {
            let curves = (0..pair_count).map(|i| line(200 + i, row(i))).collect();
            let proxies = (0..pair_count)
                .map(|i| line_proxy(400 + i, row(i)))
                .collect();
            let pairs: Vec<_> = (0..pair_count).map(|i| (400 + i, 200 + i)).collect();
            let mut record = offset_record(form, &pairs, 0.0, 1);
            record.push(0);
            let result = sketch(curves, proxies, OFFSET, record);
            assert_eq!(stated(&result, 200), Stated::Free, "{form:?}");
            assert_eq!(losses(&result), [1, 0, 0], "{form:?}");
        }
    }
}

#[test]
fn a_record_states_each_pair_by_its_own_ends() {
    // The second line is trimmed at both ends and the third is extended.
    let curves = vec![
        line(200, row(0)),
        line(201, [0.005, 0.01, 0.015, 0.01]),
        line(202, [-0.01, 0.02, 0.03, 0.02]),
    ];
    let proxies = (0..3).map(|i| line_proxy(400 + i, row(i))).collect();
    let pairs = [(400, 200), (401, 201), (402, 202)];
    let record = offset_record((36, 36), &pairs, 0.0, 1);
    let result = sketch(curves, proxies, OFFSET, record);
    assert_eq!(stated(&result, 200), Stated::Project);
    assert_eq!(stated(&result, 201), Stated::Free);
    assert_eq!(stated(&result, 202), Stated::Free);
    let relations = relations(&result);
    let [SketchRelation::Collinear { b: second, .. }, SketchRelation::Collinear { b: third, .. }] =
        relations[..]
    else {
        panic!("expected two collinear relations, got {relations:?}");
    };
    // The witness is the projected edge, not the sketch line.
    assert_ends(witness_ends(second), [[0.0, 10.0], [20.0, 10.0]]);
    assert_ends(witness_ends(third), [[0.0, 20.0], [20.0, 20.0]]);
    assert_eq!(losses(&result), [0, 0, 1]);
}

#[test]
fn a_stored_distance_other_than_zero_is_no_projection() {
    // At the stored distance, on the projected line with other ends, and at a
    // distance where the record states zero.
    for (curve, distance, expected, expected_losses) in [
        (
            [0.0, 0.003, 0.02, 0.003],
            0.003,
            Stated::Offset(3.0),
            [0, 0, 0],
        ),
        ([0.005, 0.0, 0.015, 0.0], 0.003, Stated::Free, [0, 1, 0]),
        ([0.0, 0.003, 0.02, 0.003], 0.0, Stated::Free, [0, 1, 0]),
    ] {
        for form in OFFSET_FORMS {
            let result = sketch(
                vec![line(200, curve)],
                vec![line_proxy(400, row(0))],
                OFFSET,
                offset_record(form, &[(400, 200)], distance, 1),
            );
            match (stated(&result, 200), &expected) {
                (Stated::Offset(actual), Stated::Offset(expected)) => {
                    assert!((actual - expected).abs() < 1e-6);
                }
                (actual, expected) => assert_eq!(&actual, expected, "{curve:?}, {distance}"),
            }
            assert_eq!(losses(&result), expected_losses, "{curve:?}, {distance}");
        }
    }
}

#[test]
fn a_link_states_a_line_by_its_ends() {
    for class in [LINK, LINK_2D] {
        for len in [26, 30] {
            for (curve, expected, relation_count, expected_losses) in [
                ([0.0, 0.0, 0.02, 0.0], Stated::Project, 0, [0, 0, 0]),
                // The stored directions are opposite.
                ([0.02, 0.0, 0.0, 0.0], Stated::Project, 0, [0, 0, 0]),
                ([0.005, 0.0, 0.015, 0.0], Stated::Free, 1, [0, 0, 1]),
                ([-0.01, 0.0, 0.03, 0.0], Stated::Free, 1, [0, 0, 1]),
                ([0.0, 0.001, 0.02, 0.001], Stated::Free, 0, [0, 1, 0]),
                ([0.0, 0.0, 0.02, 0.01], Stated::Free, 0, [0, 1, 0]),
            ] {
                let result = sketch(
                    vec![line(200, curve)],
                    vec![line_proxy(400, row(0))],
                    class,
                    link_record(len, 400, 200, 1),
                );
                assert_eq!(stated(&result, 200), expected, "{class}, {len}, {curve:?}");
                let relations = relations(&result);
                assert_eq!(relations.len(), relation_count, "{class}, {len}, {curve:?}");
                for relation in relations {
                    let SketchRelation::Collinear { b, .. } = relation else {
                        panic!("expected a collinear relation, got {relation:?}");
                    };
                    assert_ends(witness_ends(b), [[0.0, 0.0], [20.0, 0.0]]);
                }
                assert_eq!(
                    losses(&result),
                    expected_losses,
                    "{class}, {len}, {curve:?}"
                );
            }
        }
    }
}

#[test]
fn a_link_states_an_arc_by_its_ends() {
    let quarter = FRAC_PI_2;
    for (radius, start, end, expected, relation_count, expected_losses) in [
        (0.01, 0.0, quarter, Stated::Project, 0, [0, 0, 0]),
        (0.01, 0.2, 1.0, Stated::Free, 2, [0, 0, 1]),
        (0.01, 0.0, 2.0 * quarter, Stated::Free, 2, [0, 0, 1]),
        // On the same circle without a common angle.
        (
            0.01,
            2.0 * quarter,
            3.0 * quarter,
            Stated::Free,
            2,
            [0, 0, 1],
        ),
        (0.012, 0.0, quarter, Stated::Free, 0, [0, 1, 0]),
    ] {
        let result = sketch(
            vec![arc(200, radius, start, end)],
            vec![arc_proxy(400, 0.0, quarter)],
            LINK_2D,
            link_record(26, 400, 200, 4),
        );
        let case = (radius, start, end);
        assert_eq!(stated(&result, 200), expected, "{case:?}");
        let relations = relations(&result);
        assert_eq!(relations.len(), relation_count, "{case:?}");
        if relation_count == 2 {
            let [SketchRelation::Concentric { b, .. }, SketchRelation::Equal { members }] =
                relations[..]
            else {
                panic!("expected a concentric and an equal relation, got {relations:?}");
            };
            assert_ends(witness_ends(b), [[10.0, 0.0], [0.0, 10.0]]);
            assert_ends(witness_ends(&members[1]), [[10.0, 0.0], [0.0, 10.0]]);
        }
        assert_eq!(losses(&result), expected_losses, "{case:?}");
    }
}

#[test]
fn a_link_outside_its_layout_is_unread() {
    let mut last_word_four = link_record(30, 400, 200, 1);
    put_u32(&mut last_word_four, 26, 4);
    let mut last_word_five = link_record(30, 400, 200, 1);
    put_u32(&mut last_word_five, 26, 5);
    let mut nonzero_tail = link_record(26, 400, 200, 1);
    put_u32(&mut nonzero_tail, 20, 1);
    for (name, record, reads) in [
        ("last word 4", last_word_four, true),
        ("last word 5", last_word_five, false),
        ("bytes after the kind", nonzero_tail, false),
        ("unknown kind", link_record(26, 400, 200, 2), false),
        ("kind of another curve", link_record(26, 400, 200, 4), false),
        (
            "one byte longer than 26",
            link_record(27, 400, 200, 1),
            false,
        ),
        (
            "one byte longer than 30",
            link_record(31, 400, 200, 1),
            false,
        ),
        ("source is no proxy", link_record(26, 201, 200, 1), false),
    ] {
        let result = sketch(
            vec![line(200, row(0)), line(201, row(1))],
            vec![line_proxy(400, row(0))],
            LINK,
            record,
        );
        let (expected, unread) = if reads {
            (Stated::Project, 0)
        } else {
            (Stated::Free, 1)
        };
        assert_eq!(stated(&result, 200), expected, "{name}");
        assert_eq!(losses(&result), [unread, 0, 0], "{name}");
    }
}

#[test]
fn a_trimmed_pair_without_the_projected_source_kind_is_unread() {
    for form in OFFSET_FORMS {
        let result = sketch(
            vec![line(200, [0.005, 0.0, 0.015, 0.0])],
            vec![line_proxy(400, row(0))],
            OFFSET,
            offset_record(form, &[(400, 200)], 0.0, 0),
        );
        assert_eq!(stated(&result, 200), Stated::Free, "{form:?}");
        assert!(relations(&result).is_empty(), "{form:?}");
        assert_eq!(losses(&result), [1, 0, 0], "{form:?}");
    }
}

#[test]
fn a_record_with_one_pair_off_its_projected_line_disagrees() {
    let curves = vec![
        line(200, row(0)),
        line(201, [0.005, 0.01, 0.015, 0.01]),
        line(202, [0.0, 0.021, 0.02, 0.021]),
    ];
    let proxies = (0..3).map(|i| line_proxy(400 + i, row(i))).collect();
    let pairs = [(400, 200), (401, 201), (402, 202)];
    let record = offset_record((40, 40), &pairs, 0.0, 1);
    let result = sketch(curves, proxies, OFFSET, record);
    for member in 200..203 {
        assert_eq!(stated(&result, member), Stated::Free, "{member}");
    }
    assert!(relations(&result).is_empty());
    assert_eq!(losses(&result), [0, 1, 0]);
}

#[test]
fn a_link_from_a_circle_states_a_circle_and_a_part_of_it() {
    let circle = |radius| (200, "CLSID_JCircle2d", circle_body(0.0, 0.0, radius));
    for (curve, expected, relation_count, expected_losses) in [
        (circle(0.01), Stated::Project, 0, [0, 0, 0]),
        (arc(200, 0.01, 0.0, FRAC_PI_2), Stated::Free, 2, [0, 0, 1]),
        (circle(0.012), Stated::Free, 0, [0, 1, 0]),
    ] {
        let class = curve.1;
        let result = sketch(
            vec![curve],
            vec![circle_proxy(400)],
            LINK,
            link_record(30, 400, 200, 4),
        );
        assert_eq!(stated(&result, 200), expected, "{class}");
        let relations = relations(&result);
        assert_eq!(relations.len(), relation_count, "{class}");
        if relation_count == 2 {
            assert!(
                matches!(
                    relations[..],
                    [
                        SketchRelation::Concentric { .. },
                        SketchRelation::Equal { .. }
                    ]
                ),
                "{relations:?}"
            );
        }
        assert_eq!(losses(&result), expected_losses, "{class}");
    }
}

/// No marker of an embedded ellipse is known, so the proxy has none.
#[test]
fn a_link_to_an_elliptical_arc_is_unread() {
    let mut ellipse = vec![0_u8; 71 - 8];
    for (index, value) in [0.0, 0.0, 0.01, 0.0, 0.5].into_iter().enumerate() {
        put_f64(&mut ellipse, 10 + 8 * index, value);
    }
    ellipse[50 - 8] = 1;
    put_f64(&mut ellipse, 59, FRAC_PI_2);
    let proxy = make_g2d_proxy(PROXY_HEADER, &[], &[], None);
    let result = sketch(
        vec![(200, "CLSID_JEllipArc2d", ellipse)],
        vec![(400, "CLSID_JMTopologyProxy", proxy)],
        LINK_2D,
        link_record(26, 400, 200, 5),
    );
    assert_eq!(stated(&result, 200), Stated::Free);
    assert!(relations(&result).is_empty());
    assert_eq!(losses(&result), [1, 0, 0]);
}

/// Two links to the line of member 200, from the whole edge and from an edge
/// with the ends of the line.
#[test]
fn a_second_link_can_state_the_derivation_of_a_trimmed_line() {
    let trimmed = [0.005, 0.0, 0.015, 0.0];
    let result = decode(build_doc(
        &[200, 300, 301],
        vec![
            line(200, trimmed),
            line_proxy(400, row(0)),
            line_proxy(401, trimmed),
            (300, LINK, link_record(26, 400, 200, 1)),
            (301, LINK, link_record(26, 401, 200, 1)),
        ],
    ));
    assert_checks(&result);
    assert_eq!(stated(&result, 200), Stated::Project);
    assert!(matches!(
        relations(&result)[..],
        [SketchRelation::Collinear { .. }]
    ));
    assert_eq!(losses(&result), [0, 0, 0]);
}

#[test]
fn a_second_projection_of_one_curve_is_unread() {
    let result = decode(build_doc(
        &[200, 300, 301],
        vec![
            line(200, row(0)),
            line_proxy(400, row(0)),
            (300, OFFSET, offset_record((36, 36), &[(400, 200)], 0.0, 1)),
            (301, LINK, link_record(26, 400, 200, 1)),
        ],
    ));
    assert_checks(&result);
    assert_eq!(stated(&result, 200), Stated::Project);
    assert_eq!(losses(&result), [1, 0, 0]);
}

/// The proxy 400 with the tag `header` that holds the line `row(0)`.
pub(super) fn tagged_line(header: [u8; 5]) -> Member {
    let body = make_g2d_proxy(header, &LINE_MARKER, &row(0), None);
    (400, "CLSID_JMTopologyProxy", body)
}

/// The proxy 400 with the tag `header` that holds a quarter of the circle about
/// (0, 0) with radius 10 mm.
fn tagged_arc(header: [u8; 5]) -> Member {
    let tail = Some((1, 0.0, FRAC_PI_2));
    let body = make_g2d_proxy(header, &ARC_MARKER, &[0.0, 0.0, 0.01], tail);
    (400, "CLSID_JMTopologyProxy", body)
}

#[test]
fn a_link_reads_the_curve_of_a_proxy_with_an_older_variant() {
    let older = |[kind, tag, last]: [u8; 3], variant| [0xC8, kind, variant, tag, last];
    for (tag, variant) in [([0x04, 0x49, 0x00], 0x00), ([0x02, 0x42, 0xFF], 0x01)] {
        for len in [26, 30] {
            let states = |curve: Member, proxy: Member, kind| {
                let record = link_record(len, 400, 200, kind);
                sketch(vec![curve], vec![proxy], LINK, record)
            };
            let line_of =
                |ends, variant| states(line(200, ends), tagged_line(older(tag, variant)), 1);
            let arc_of =
                |end, variant| states(arc(200, 0.01, 0.0, end), tagged_arc(older(tag, variant)), 4);
            let check = |read: &dyn Fn(u8) -> DecodeResult,
                         expected: Stated,
                         relation_count: usize,
                         ends_differ: usize| {
                let (result, newer) = (read(variant), read(0x80));
                let case = format!("{tag:02x?}, {len}");
                assert_eq!(stated(&result, 200), expected, "{case}");
                assert_eq!(relations(&result).len(), relation_count, "{case}");
                assert_eq!(losses(&result), [0, 0, ends_differ], "{case}");
                let assumed = SolidEdgeLossCode::SketchProxyTagAssumed;
                assert_eq!(count(&result, assumed), 1, "{case}");
                let (result, newer) = (&result.ir().design, &newer.ir().design);
                assert_eq!(result.sketch_constraints, newer.sketch_constraints);
                assert_eq!(result.sketch_entities, newer.sketch_entities);
            };
            let shorter = [0.005, 0.0, 0.015, 0.0];
            check(&|variant| line_of(row(0), variant), Stated::Project, 0, 0);
            check(&|variant| line_of(shorter, variant), Stated::Free, 1, 1);
            check(&|variant| arc_of(FRAC_PI_2, variant), Stated::Project, 0, 0);
            check(&|variant| arc_of(1.0, variant), Stated::Free, 2, 1);
        }
    }
}

#[test]
fn an_older_variant_without_a_matching_curve_states_no_link() {
    let header = [0xC8, 0x04, 0x00, 0x49, 0x00];
    let unmarked = make_g2d_proxy(header, &[], &row(0), None);
    let mut repeated = make_g2d_proxy(header, &LINE_MARKER, &row(0), None);
    repeated.extend_from_slice(&LINE_MARKER);
    let off = make_g2d_proxy(header, &LINE_MARKER, &row(1), None);
    let unknown = make_g2d_proxy([0xC8, 0x02, 0x01, 0x42, 0x01], &LINE_MARKER, &row(0), None);
    for (name, proxy, expected) in [
        ("no marker", unmarked, [1, 0, 0]),
        ("two markers", repeated, [1, 0, 0]),
        ("unknown tag", unknown, [1, 0, 0]),
        ("another line", off, [0, 1, 0]),
    ] {
        let result = sketch(
            vec![line(200, row(0))],
            vec![(400, "CLSID_JMTopologyProxy", proxy)],
            LINK_2D,
            link_record(26, 400, 200, 1),
        );
        assert_eq!(stated(&result, 200), Stated::Free, "{name}");
        assert_eq!(losses(&result), expected, "{name}");
        let assumed = SolidEdgeLossCode::SketchProxyTagAssumed;
        assert_eq!(count(&result, assumed), 0, "{name}");
    }
}

#[test]
fn an_offset_reads_the_curve_of_a_proxy_with_an_older_variant() {
    for form in OFFSET_FORMS {
        let curves = vec![line(200, row(0)), line(201, row(1))];
        let (_, class, body) = tagged_line([0xC8, 0x02, 0x01, 0x46, 0xFF]);
        let proxies = vec![(400, class, body), line_proxy(401, row(1))];
        let record = offset_record(form, &[(400, 200), (401, 201)], 0.0, 1);
        let result = sketch(curves, proxies, OFFSET, record);
        for member in [200, 201] {
            assert_eq!(stated(&result, member), Stated::Project, "{form:?}");
        }
        assert_eq!(losses(&result), [0, 0, 0], "{form:?}");
        let assumed = SolidEdgeLossCode::SketchProxyTagAssumed;
        assert_eq!(count(&result, assumed), 1, "{form:?}");
    }
}
