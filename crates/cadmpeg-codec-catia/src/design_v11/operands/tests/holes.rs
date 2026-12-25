// SPDX-License-Identifier: Apache-2.0
//! Hole direction, internal section sketch ownership, bottom kind, and recess
//! confirmation (`catia.md` §7.3.3).

use super::{angle, body, input, kind, length, operation, picks, user, PLANE, SKETCH, USER};
use crate::design_v11::tests::{entity, has_loss};
use crate::loss::CatiaLossCode;
use crate::test_support::test_feature_tree::{NamedEntity, Property};

/// Kinds 2 and 6 end at the next face, kind 3 at the last material, and kinds
/// 4 and 5 at the selected element. Another kind keeps the stored depth and
/// charges `design.limit-kind-assumed`.
#[test]
fn a_limit_kind_selects_the_end_of_a_hole() {
    for (stored, end, assumed) in [
        (3, "last", false),
        (6, "next", false),
        (4, "to_plane", false),
        (5, "to_plane", false),
        (2, "next", false),
        (7, "amount", true),
    ] {
        let result = user(
            NamedEntity::new(USER, "Hole").one("StartLimit", 11),
            vec![
                NamedEntity::new(11, "HoleLimit")
                    .one("Length", 12)
                    .one("Init", PLANE)
                    .one("Type", 14),
                length(12, "Depth", 10.0),
                kind(14, "HoleLimitType", stored),
            ],
        );
        let extent = operation(result.ir(), USER)["extent"].clone();
        assert_eq!(extent["kind"], end, "kind {stored}");
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignLimitKindAssumed, ""),
            assumed,
            "kind {stored}"
        );
    }
}

/// A hole's bottom is flat on a length limit, unstated for leftover zero on a
/// bounded-face limit, and trimmed for two on a bounded-face limit.
#[test]
fn a_hole_bottom_depends_on_its_limit() {
    for (limit_kind, bottom_type, expected) in [
        (0, 0, Some("flat")),
        (0, 2, None),
        (3, 0, None),
        (3, 2, Some("trimmed")),
        (6, 2, Some("trimmed")),
    ] {
        let result = user(
            NamedEntity::new(USER, "Hole")
                .one("StartLimit", 11)
                .property("BottomType", Property::Integer(bottom_type)),
            vec![
                NamedEntity::new(11, "HoleLimit")
                    .one("Length", 12)
                    .one("Type", 14),
                length(12, "Depth", 10.0),
                kind(14, "HoleLimitType", limit_kind),
            ],
        );
        let bottom = &operation(result.ir(), USER)["shape"]["bottom"];
        assert_eq!(
            bottom["kind"].as_str(),
            expected,
            "limit {limit_kind}, bottom {bottom_type}: {bottom}"
        );
    }
}

type Point2D = (f64, f64);
type Segment = (Point2D, Point2D);

/// Build a `PRTSketch` with a `SketchSupport` frame (`H`, `V`, `O`) and
/// `2DLine` segments given as `((u0, v0), (u1, v1))`.
fn section_sketch(
    id: u8,
    support_id: u8,
    owner: u8,
    frame: [f64; 9],
    lines: &[Segment],
) -> Vec<NamedEntity> {
    let mut roster = vec![support_id];
    let mut records = Vec::new();
    for (i, ((u0, v0), (u1, v1))) in lines.iter().enumerate() {
        let line_id = support_id + 1 + u8::try_from(i).unwrap();
        let du = u1 - u0;
        let dv = v1 - v0;
        let len = du.hypot(dv);
        roster.push(line_id);
        records.push(
            NamedEntity::new(line_id, "2DLine")
                .property(
                    "DataBloc",
                    Property::Reals(vec![*u0, *v0, du / len, dv / len, 0.0, len, 1.0]),
                )
                .owned_by(id),
        );
    }
    let mut out = vec![
        NamedEntity::new(id, "PRTSketch")
            .named("Sketch")
            .roster("_FtrList", &roster)
            .one("AbsoluteAxis", support_id)
            .owned_by(owner),
        NamedEntity::new(support_id, "SketchSupport")
            .property("DataBloc", Property::Reals(frame.to_vec()))
            .owned_by(id),
    ];
    out.extend(records);
    out
}

/// The section sketch gives the drilling direction, stays owned by the hole
/// instead of appearing as a body feature, and falls back to `Rev` on the
/// positioning sketch when absent.
#[test]
fn a_hole_takes_its_direction_from_its_section_or_rev_and_owns_its_section() {
    let mut ops = vec![
        NamedEntity::new(SKETCH, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 20)
            .owned_by(USER),
        NamedEntity::new(20, "SketchSupport")
            .property(
                "DataBloc",
                Property::Reals(vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
            )
            .owned_by(SKETCH),
    ];
    ops.extend(section_sketch(
        30,
        31,
        USER,
        [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[((0.0, 2.5), (10.0, 2.5))],
    ));
    let result = user(
        NamedEntity::new(USER, "Hole")
            .one("Sketch", SKETCH)
            .one("Profile", 30)
            .property("Rev", Property::Integer(1)),
        ops,
    );
    let ir = result.ir();
    let hole = operation(ir, USER);
    let resolved = &hole["direction"]["resolved"];
    assert!((resolved["y"].as_f64().unwrap() - 1.0).abs() < 1.0e-12);
    assert!(
        !ir.design
            .features
            .iter()
            .any(|feature| entity(feature.id.as_str()) == 30),
        "section sketch must not appear as a standalone feature"
    );
    assert_eq!(
        body(ir).0,
        [("feature", u32::from(SKETCH)), ("feature", u32::from(USER))]
    );
    let section = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.id.as_str()) == 30)
        .expect("section sketch must be kept in design.sketches");
    assert_eq!(entity(section.owner.as_str()), u32::from(USER));
    assert_eq!(
        picks(&hole["native_options"]["catia:Profile"]["value"]),
        input(&["sketch 30"])
    );
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignFeaturesUngrouped,
        ""
    ));

    for (rev, reversed, z) in [
        (Property::Integer(1), true, -1.0),
        (Property::MinusOne, false, 1.0),
    ] {
        let result = user(
            NamedEntity::new(USER, "Hole")
                .one("Sketch", SKETCH)
                .property("Rev", rev),
            vec![
                NamedEntity::new(SKETCH, "PRTSketch")
                    .named("Sketch")
                    .one("AbsoluteAxis", 20)
                    .owned_by(USER),
                NamedEntity::new(20, "SketchSupport")
                    .property(
                        "DataBloc",
                        Property::Reals(vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
                    )
                    .owned_by(SKETCH),
            ],
        );
        let direction = operation(result.ir(), USER)["direction"].clone();
        assert_eq!(
            direction["inputs"][0]["reversed"], reversed,
            "reversed {reversed}"
        );
        assert!((direction["resolved"]["z"].as_f64().unwrap() - z).abs() < 1.0e-12);
    }
}

/// The section sketch confirms a counterbore (including anchor 1), a
/// counterdrill, a mode-1 countersink, and a narrowing taper; mismatches and
/// missing sections keep `design.hole-recess-assumed`.
#[test]
fn a_hole_section_sketch_confirms_recesses() {
    let run =
        |recess: NamedEntity, anchor: u8, bore: f64, extra: Vec<NamedEntity>, lines: &[Segment]| {
            let mut ops = vec![length(10, "Diameter", bore), recess];
            ops.extend(extra);
            if !lines.is_empty() {
                ops.extend(section_sketch(
                    30,
                    31,
                    USER,
                    [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    lines,
                ));
            }
            let mut hole = NamedEntity::new(USER, "Hole")
                .one("Diameter", 10)
                .one("TypeObject", 15)
                .property("AnchorType", Property::Integer(anchor));
            if !lines.is_empty() {
                hole = hole.one("Profile", 30);
            }
            user(hole, ops)
        };
    let cb = || {
        NamedEntity::new(15, "HoleCounterBoredType")
            .one("Diameter", 16)
            .one("Depth", 17)
    };
    let cb_vals = || vec![length(16, "Diameter", 10.0), length(17, "Depth", 4.0)];
    assert!(!has_loss(
        &run(cb(), 0, 5.0, cb_vals(), &[((0.0, 5.0), (4.0, 5.0))]),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    let anchor1 = run(cb(), 1, 5.0, cb_vals(), &[((-4.0, 5.0), (0.0, 5.0))]);
    assert!(!has_loss(
        &anchor1,
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    assert_eq!(
        operation(anchor1.ir(), USER)["native_options"]["catia:AnchorType"]["value"]["value"],
        1
    );
    assert!(has_loss(
        &run(cb(), 0, 5.0, cb_vals(), &[((0.0, 6.0), (4.0, 6.0))]),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    assert!(has_loss(
        &run(cb(), 0, 5.0, cb_vals(), &[]),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    let cd = NamedEntity::new(15, "HoleCounterDrilledType")
        .one("Diameter", 16)
        .one("Depth", 17)
        .one("Angle", 18);
    assert!(!has_loss(
        &run(
            cd,
            0,
            2.459,
            vec![
                length(16, "Diameter", 6.0),
                length(17, "Depth", 0.1),
                angle(18, "Angle", 90.0),
            ],
            &[((0.0, 3.0), (0.1, 3.0)), ((0.1, 3.0), (1.8705, 1.2295))],
        ),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    let cs1 = NamedEntity::new(15, "HoleCounterSunkType")
        .one("Diameter", 16)
        .one("Depth", 17)
        .one("Angle", 18)
        .property("Mode", Property::Integer(1));
    assert!(!has_loss(
        &run(
            cs1,
            0,
            10.0,
            vec![
                length(16, "Diameter", 18.0),
                length(17, "Depth", 4.0),
                angle(18, "Angle", 90.0),
            ],
            &[((4.0, 5.0), (0.0, 9.0))],
        ),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    let tap = NamedEntity::new(15, "HoleTaperedType").one("Angle", 18);
    let y0 = 5.0 + 10.0 * 10.0_f64.to_radians().tan();
    assert!(!has_loss(
        &run(
            tap.clone(),
            0,
            10.0,
            vec![angle(18, "Angle", 20.0)],
            &[((0.0, y0), (10.0, 5.0))],
        ),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
    assert!(has_loss(
        &run(
            tap,
            0,
            10.0,
            vec![angle(18, "Angle", 20.0)],
            &[((0.0, 5.0), (10.0, y0))],
        ),
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
}
