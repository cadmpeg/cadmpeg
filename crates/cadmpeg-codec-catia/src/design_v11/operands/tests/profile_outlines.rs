// SPDX-License-Identifier: Apache-2.0
//! Sketch profile outlines and subset selections through the public decode path
//! (`catia.md` §7.3.3).

use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve};
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::math::Point2;
use cadmpeg_test_support::EditableDecodeResult;

use super::{admit, input, operation, picks, sketch, PROFILE, SKETCH, USER};
use crate::design_v11::tests::has_loss;
use crate::loss::CatiaLossCode;
use crate::test_support::test_feature_tree::{named_part, NamedEntity, Property};

/// A `2DLine` record from `start` to `end` with report key `report_name`.
fn line(entity: u8, start: [f64; 2], end: [f64; 2], report_name: u8) -> NamedEntity {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = dx.hypot(dy);
    NamedEntity::new(entity, "2DLine")
        .property(
            "DataBloc",
            Property::Reals(vec![
                start[0],
                start[1],
                dx / length,
                dy / length,
                0.0,
                length,
                1.0,
            ]),
        )
        .property("ReportName", Property::Integers(vec![1, 0, report_name]))
}

/// A full `2DCircle` record with `center`, `radius`, and report key
/// `report_name`.
fn circle(entity: u8, center: [f64; 2], radius: f64, report_name: u8) -> NamedEntity {
    NamedEntity::new(entity, "2DCircle")
        .property(
            "DataBloc",
            Property::Reals(vec![
                center[0],
                center[1],
                0.0,
                radius,
                0.0,
                std::f64::consts::TAU,
                1.0,
            ]),
        )
        .property("ReportName", Property::Integers(vec![1, 0, report_name]))
}

/// A closed rectangle of four lines starting at entity `first` and report key
/// `first_key`.
fn rectangle(
    first: u8,
    min: [f64; 2],
    max: [f64; 2],
    first_key: u8,
) -> (Vec<u8>, Vec<NamedEntity>) {
    let corners = [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ];
    let ids = (0..4).map(|offset| first + offset).collect::<Vec<_>>();
    let records = (0..4)
        .map(|offset| {
            line(
                first + offset,
                corners[usize::from(offset)],
                corners[usize::from((offset + 1) % 4)],
                first_key + offset,
            )
        })
        .collect();
    (ids, records)
}

/// A part whose body lists `body_members`, where `USER` is a `Pad` whose
/// `Profile` selects `profile_target`, and `SKETCH` holds `roster`.
fn pad_with_sketch(
    body_members: &[u8],
    profile_target: u8,
    roster: &[u8],
    sketch_entities: Vec<NamedEntity>,
    extra: Vec<NamedEntity>,
) -> EditableDecodeResult {
    let mut members = vec![6];
    members.extend_from_slice(roster);
    let mut records = vec![
        NamedEntity::new(USER, "Pad").one("Profile", PROFILE),
        sketch().roster("_FtrList", &members).one("AbsoluteAxis", 7),
        NamedEntity::new(PROFILE, "Profile").member("ProfileList", profile_target, 0),
        NamedEntity::new(6, "SolveManager"),
        NamedEntity::new(7, "SketchSupport").owned_by(SKETCH),
    ];
    records.extend(sketch_entities);
    records.extend(extra);
    let result = admit(&named_part(body_members, records));
    assert!(!has_loss(&result, CatiaLossCode::DesignProfileUnread, ""));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileIdentityMismatch,
        ""
    ));
    result
}

/// A whole-sketch profile with an outer and an inner closed outline states the
/// sketch with no profile loss and leaves `Sketch.loops` empty; the workspace
/// arrangement recovers both nested loops.
#[test]
fn two_outlines_with_an_inner_one() {
    let (outer_ids, mut curves) = rectangle(20, [0.0, 0.0], [20.0, 20.0], 1);
    let (inner_ids, inner) = rectangle(24, [5.0, 5.0], [15.0, 15.0], 5);
    curves.extend(inner);
    let mut roster = outer_ids;
    roster.extend(inner_ids);

    let result = pad_with_sketch(&[SKETCH, USER], SKETCH, &roster, curves, Vec::new());
    let ir = result.ir();
    let pad = operation(ir, USER);
    assert_eq!(picks(&pad["profile"]), input(&["sketch 8"]));
    let sketch = &ir.design.sketches[0];
    assert!(sketch.loops.is_empty());

    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).unwrap();
    let loops = arrangement.whole_loops().unwrap();
    assert_eq!(loops.len(), 2);
    assert_eq!(
        loops.iter().filter(|loop_| loop_.parent.is_some()).count(),
        1
    );
    assert_eq!(
        loops.iter().filter(|loop_| loop_.parent.is_none()).count(),
        1
    );
}

/// A construction circle (`MngFlgs = 0x02`) is marked as construction and
/// excluded when deriving loops from the sketch entities.
#[test]
fn a_construction_circle_is_excluded_from_profile_loops() {
    let (mut roster, mut curves) = rectangle(20, [0.0, 0.0], [10.0, 10.0], 1);
    curves.push(circle(24, [5.0, 5.0], 2.0, 5).property("MngFlgs", Property::Octets(vec![0x02])));
    roster.push(24);

    let result = pad_with_sketch(&[SKETCH, USER], SKETCH, &roster, curves, Vec::new());
    let ir = result.ir();
    let pad = operation(ir, USER);
    assert_eq!(picks(&pad["profile"]), input(&["sketch 8"]));
    let sketch = &ir.design.sketches[0];
    assert!(sketch.loops.is_empty());

    let circle_entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                entity.definition.solved_curve(),
                Some(PlanarCurve::Circle { .. })
            )
        })
        .expect("construction circle");
    assert_eq!(circle_entity.construction, Some(true));

    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).unwrap();
    let loops = arrangement.whole_loops().unwrap();
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].uses.len(), 4);
}

/// A `GSMMultiExtract` selecting one outline from a two-outline sketch states
/// only that outline's curve as the extract source and the feature result as
/// the pad profile, never the whole sketch.
#[test]
fn a_multi_extract_selects_one_outline_out_of_two() {
    let (mut roster, mut curves) = rectangle(20, [0.0, 0.0], [10.0, 10.0], 1);
    curves.push(circle(24, [30.0, 0.0], 4.0, 5));
    roster.push(24);
    let extract = vec![
        NamedEntity::new(30, "GSMMultiExtract").list("ListOfMultiExtractConstraints", &[31]),
        NamedEntity::new(31, "GSMMultiExtractConstraint").list("MultiExtractConstraint", &[32]),
        NamedEntity::new(32, "FeatureWIREREDGE").one("Label", 33),
        NamedEntity::new(33, "BrpWire").one("_Support", 34),
        NamedEntity::new(34, "ShortBrpLocation")
            .list("_SpecList", &[SKETCH])
            .property("_Label", Property::Octets(b"2(E,5)".to_vec())),
    ];

    let result = pad_with_sketch(&[SKETCH, 30, USER], 30, &roster, curves, extract);
    let ir = result.ir();
    let pad = operation(ir, USER);
    assert_eq!(picks(&pad["profile"]).1, ["feature_result 30"]);
    let extracted = operation(ir, 30);
    let source = &extracted["source"]["picks"]["value"];
    let picked = source.as_array().expect("named extract picks");
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0]["target"]["kind"], "sketch_entity");
    let circle_entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                entity.definition.solved_curve(),
                Some(PlanarCurve::Circle { .. })
            )
        })
        .expect("selected circle");
    assert_eq!(
        picked[0]["target"]["value"].as_str(),
        Some(circle_entity.id.as_str())
    );
}

/// An open profile of three lines takes the whole sketch with no profile loss
/// and yields one open chain rather than a closed loop.
#[test]
fn an_open_profile_takes_the_sketch_without_closed_loops() {
    let curves = vec![
        line(20, [0.0, 0.0], [10.0, 0.0], 1),
        line(21, [10.0, 0.0], [10.0, 10.0], 2),
        line(22, [10.0, 10.0], [0.0, 10.0], 3),
    ];
    let result = pad_with_sketch(&[SKETCH, USER], SKETCH, &[20, 21, 22], curves, Vec::new());
    let ir = result.ir();
    let pad = operation(ir, USER);
    assert_eq!(picks(&pad["profile"]), input(&["sketch 8"]));
    let sketch = &ir.design.sketches[0];
    assert!(sketch.loops.is_empty());

    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).unwrap();
    assert!(arrangement.whole_loops().is_none());

    let key = |p: Point2| format!("{:.0},{:.0}", p.u, p.v);
    let ends = ir
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match entity.definition.solved_curve() {
            Some(PlanarCurve::Line { start, end }) => Some([key(start.get()), key(end.get())]),
            _ => None,
        })
        .collect::<Vec<_>>();
    let found = chains(&ends);
    assert_eq!(found.len(), 1);
    assert!(matches!(&found[0], Chain::Open(links) if links.len() == 3));
}

fn projected_line(set_id: u8, element_id: u8, source_id: u8, mark: u8) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(set_id, "Projected3DGeometrySet")
            .one("ImportedGeometry", source_id)
            .list("_FtrList", &[element_id]),
        NamedEntity::new(element_id, "Imported3DGeometry")
            .property("DataType", Property::Integer(2))
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
            )
            .property("MngFlgs", Property::Octets(vec![mark])),
    ]
}

#[test]
fn a_profile_sketch_with_an_unsettled_mark_reports_profile_marks_unread() {
    let (mut roster, curves) = rectangle(20, [0.0, 0.0], [10.0, 10.0], 1);
    roster.push(30);
    let mut extra = vec![NamedEntity::new(40, "GSMPlane")];
    extra.extend(projected_line(30, 31, 40, 0x18));

    let result = pad_with_sketch(&[40, SKETCH, USER], SKETCH, &roster, curves, extra);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignProfileMarksUnread,
        ""
    ));
    let ir = result.ir();
    let projected = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                &entity.definition,
                EntityDefinition::Defined { form, .. }
                    if matches!(form.as_ref(), EntityForm::Derived(_))
            )
        })
        .expect("projected line");
    assert_eq!(projected.construction, Some(false));
    assert_eq!(projected.centerline, Some(false));
}

#[test]
fn a_profile_sketch_with_settled_marks_reports_no_profile_marks_unread() {
    let (mut roster, curves) = rectangle(20, [0.0, 0.0], [10.0, 10.0], 1);
    roster.extend([30, 32, 34]);
    let mut extra = vec![NamedEntity::new(40, "GSMPlane")];
    extra.extend(projected_line(30, 31, 40, 0x08));
    extra.extend(projected_line(32, 33, 40, 0x48));
    extra.extend(projected_line(34, 35, 40, 0x5a));

    let result = pad_with_sketch(&[40, SKETCH, USER], SKETCH, &roster, curves, extra);
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileMarksUnread,
        ""
    ));
}

#[test]
fn a_non_profile_selection_skips_profile_marks_unread() {
    let (mut roster, mut curves) = rectangle(20, [0.0, 0.0], [10.0, 10.0], 1);
    curves.push(circle(24, [30.0, 0.0], 4.0, 5));
    roster.extend([24, 30]);
    let mut extra = vec![
        NamedEntity::new(40, "GSMPlane"),
        NamedEntity::new(45, "GSMMultiExtract").list("ListOfMultiExtractConstraints", &[46]),
        NamedEntity::new(46, "GSMMultiExtractConstraint").list("MultiExtractConstraint", &[47]),
        NamedEntity::new(47, "FeatureWIREREDGE").one("Label", 48),
        NamedEntity::new(48, "BrpWire").one("_Support", 49),
        NamedEntity::new(49, "ShortBrpLocation")
            .list("_SpecList", &[SKETCH])
            .property("_Label", Property::Octets(b"2(E,5)".to_vec())),
    ];
    extra.extend(projected_line(30, 31, 40, 0x18));

    let result = pad_with_sketch(&[40, SKETCH, 45, USER], 45, &roster, curves, extra);
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileMarksUnread,
        ""
    ));
}
