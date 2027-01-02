// SPDX-License-Identifier: Apache-2.0

use crate::sketch::read::CurveUse;
use crate::sketch::read::ReadCurve;
use crate::sketch::read::ReadEntity;
use crate::sketch::read::ReadSketch;
use crate::test_support::origin_plane_sketch;
use crate::test_support::read_entity;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_test_support::ids::mint;

use super::*;

fn sketch_id() -> cadmpeg_ir::design::ids::SketchId {
    mint::<cadmpeg_ir::design::ids::SketchId>("test:model:sketch#islands")
}

fn point(value: (f64, f64)) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(value.0, value.1)).expect("point")
}

fn entity(ordinal: u32, curve: ReadCurve) -> ReadEntity {
    read_entity(
        format!("test:model:sketch-entity#{ordinal}"),
        sketch_id(),
        curve,
    )
}

fn line(ordinal: u32, start: (f64, f64), end: (f64, f64)) -> ReadEntity {
    entity(
        ordinal,
        ReadCurve::geometric(PlanarCurve::Line {
            start: point(start),
            end: point(end),
        }),
    )
}

fn circle(ordinal: u32, center: (f64, f64), radius: f64) -> ReadEntity {
    entity(
        ordinal,
        ReadCurve::geometric(PlanarCurve::Circle {
            center: point(center),
            radius: cadmpeg_ir::scalar::PositiveLength::new(radius).expect("radius"),
        }),
    )
}

fn rectangle(first: u32, low: (f64, f64), high: (f64, f64)) -> Vec<ReadEntity> {
    let corners = [low, (high.0, low.1), high, (low.0, high.1)];
    (0..4_u32)
        .map(|side| {
            let side_index = usize::try_from(side).expect("side index");
            line(
                first + side,
                corners[side_index],
                corners[(side_index + 1) % 4],
            )
        })
        .collect()
}

fn use_of(entity: &ReadEntity) -> CurveUse {
    CurveUse {
        entity: entity.id.clone(),
        reversed: false,
    }
}

fn sketch(profiles: Vec<Vec<CurveUse>>) -> ReadSketch {
    ReadSketch {
        profiles,
        ..origin_plane_sketch(
            sketch_id(),
            "test:design:feature#sketch",
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
    }
}

fn square_and_circles(circles: &[((f64, f64), f64)]) -> (ReadSketch, Vec<ReadEntity>) {
    let mut entities = rectangle(1, (0.0, 0.0), (40.0, 40.0));
    for (ordinal, (center, radius)) in (10..).zip(circles) {
        entities.push(circle(ordinal, *center, *radius));
    }
    let mut loops = vec![entities[..4].iter().map(use_of).collect::<Vec<_>>()];
    loops.extend(entities[4..].iter().map(|circle| vec![use_of(circle)]));
    (sketch(loops), entities)
}

fn faces(
    circles: &[((f64, f64), f64)],
    extra: Vec<ReadEntity>,
    selected: &[usize],
    nested: &[(usize, Vec<usize>)],
) -> Option<Vec<LoopRegion>> {
    let (sketch, mut entities) = square_and_circles(circles);
    entities.extend(extra);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    index.material_faces(&sketch, &sketch.profiles, selected, nested, &[])
}

fn region(outer: u32, holes: &[u32]) -> LoopRegion {
    LoopRegion {
        outer,
        holes: holes.to_vec(),
    }
}

#[test]
fn unselected_loops_in_the_material_become_faces_after_the_exterior() {
    let circles = [
        ((10.0, 10.0), 2.0),
        ((30.0, 30.0), 2.0),
        ((20.0, 20.0), 1.0),
    ];
    assert_eq!(
        faces(&circles, Vec::new(), &[0, 1], &[(0, vec![1])]),
        Some(vec![region(0, &[1, 2, 3]), region(2, &[]), region(3, &[])])
    );
}

#[test]
fn an_unselected_loop_inside_an_unselected_loop_is_a_hole_of_that_face() {
    let circles = [((20.0, 20.0), 8.0), ((20.0, 20.0), 3.0)];
    assert_eq!(
        faces(&circles, Vec::new(), &[0], &[(0, Vec::new())]),
        Some(vec![region(0, &[1]), region(1, &[2]), region(2, &[])])
    );
}

#[test]
fn a_selected_hole_inside_an_unselected_loop_is_a_hole_of_that_face() {
    let circles = [((20.0, 20.0), 8.0), ((20.0, 20.0), 3.0)];
    assert_eq!(
        faces(&circles, Vec::new(), &[0, 2], &[(0, vec![1])]),
        Some(vec![region(0, &[1]), region(1, &[2])])
    );
}

#[test]
fn loops_inside_a_selected_hole_are_not_material() {
    let circles = [((20.0, 20.0), 8.0), ((20.0, 20.0), 3.0)];
    assert_eq!(faces(&circles, Vec::new(), &[0, 1], &[(0, vec![1])]), None);
}

#[test]
fn a_selected_island_in_a_hole_keeps_its_own_unselected_loops() {
    let circles = [
        ((20.0, 20.0), 12.0),
        ((20.0, 20.0), 8.0),
        ((20.0, 20.0), 3.0),
        ((3.0, 3.0), 1.0),
    ];
    assert_eq!(
        faces(
            &circles,
            Vec::new(),
            &[0, 1, 2],
            &[(0, vec![1]), (2, Vec::new())]
        ),
        Some(vec![
            region(0, &[1, 4]),
            region(4, &[]),
            region(2, &[3]),
            region(3, &[])
        ])
    );
}

#[test]
fn loops_that_meet_leave_the_selected_rings_to_state_the_material() {
    let apart = [((10.0, 20.0), 6.0), ((30.0, 20.0), 6.0)];
    assert_eq!(
        faces(&apart, Vec::new(), &[0], &[(0, Vec::new())]),
        Some(vec![region(0, &[1, 2]), region(1, &[]), region(2, &[])])
    );
    let overlapping = [((15.0, 20.0), 6.0), ((22.0, 20.0), 6.0)];
    assert_eq!(
        faces(&overlapping, Vec::new(), &[0], &[(0, Vec::new())]),
        None
    );
    let touching = [((20.0, 6.0), 6.0)];
    assert_eq!(faces(&touching, Vec::new(), &[0], &[(0, Vec::new())]), None);
    let sharing = [((20.0, 20.0), 6.0), ((20.0, 20.0), 6.0)];
    assert_eq!(faces(&sharing, Vec::new(), &[0], &[(0, Vec::new())]), None);
}

#[test]
fn a_table_without_loop_geometry_or_past_the_budget_leaves_the_selected_rings_to_state_the_material(
) {
    let (mut sketch, mut entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
    let ellipse = entity(
        50,
        ReadCurve::native(cadmpeg_core::nonblank_literal!("ellipse")),
    );
    sketch.profiles.push(vec![use_of(&ellipse)]);
    entities.push(ellipse);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        None
    );
    let (sketch, entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
    let mut index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    let charged = std::cell::Cell::new(0);
    let refuse = |pairs| {
        charged.set(pairs);
        false
    };
    index.charge = Some(&refuse);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        None
    );
    // Four sides and one circle.
    assert_eq!(charged.get(), 10);
}

#[test]
fn a_table_of_many_loops_splits_into_its_faces() {
    let circles = (0..129)
        .map(|at| {
            (
                (
                    f64::from(at % 13) * 3.0 + 2.0,
                    f64::from(at / 13) * 3.0 + 2.0,
                ),
                1.0,
            )
        })
        .collect::<Vec<_>>();
    let split = faces(&circles, Vec::new(), &[0], &[(0, Vec::new())]).expect("faces of the table");
    assert_eq!(split.len(), 130);
    assert_eq!(split[0].holes.len(), 129);
}

#[test]
fn ellipse_and_spline_curves_are_handled_by_material_faces() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::scalar::UnitVector2;
    let ellipse = |ordinal, center, radii: [f64; 2]| {
        entity(
            ordinal,
            ReadCurve::geometric(PlanarCurve::Ellipse {
                center: point(center),
                major: UnitVector2::new([1.0, 0.0]).expect("major"),
                radii: radii.map(|r| PositiveLength::new(r).expect("radius")),
                range: None,
            }),
        )
    };
    let (mut sketch, mut entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
    let inner_ellipse = ellipse(50, (25.0, 25.0), [4.0, 2.0]);
    sketch.profiles.push(vec![use_of(&inner_ellipse)]);
    entities.push(inner_ellipse);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        Some(vec![region(0, &[1, 2]), region(1, &[]), region(2, &[])])
    );

    let spline = |poles: [(f64, f64); 3]| {
        entity(
            60,
            ReadCurve::geometric(PlanarCurve::Nurbs(
                PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    poles.map(|(u, v)| Point2::new(u, v)).to_vec(),
                    None,
                    false,
                )
                .expect("spline"),
            )),
        )
    };
    assert!(faces(
        &[((10.0, 10.0), 2.0)],
        vec![spline([(50.0, 5.0), (55.0, 15.0), (60.0, 5.0)])],
        &[0],
        &[(0, Vec::new())],
    )
    .is_some());
    assert!(faces(
        &[((10.0, 10.0), 2.0)],
        vec![spline([(-5.0, 20.0), (20.0, 30.0), (45.0, 20.0)])],
        &[0],
        &[(0, Vec::new())],
    )
    .is_none());
}

fn segment(start: (f64, f64), end: (f64, f64)) -> LoopCurve {
    LoopCurve::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    }
}

fn round(center: (f64, f64), radius: f64) -> LoopCurve {
    LoopCurve::Circle {
        center: Point2::new(center.0, center.1),
        radius: PositiveLength::new(radius).unwrap(),
    }
}

#[test]
fn lines_meet_where_they_cross_touch_or_overlap() {
    assert!(curves_meet(
        segment((0.0, 0.0), (4.0, 4.0)),
        segment((0.0, 4.0), (4.0, 0.0))
    ));
    assert!(curves_meet(
        segment((0.0, 0.0), (4.0, 0.0)),
        segment((4.0, 0.0), (4.0, 3.0))
    ));
    assert!(curves_meet(
        segment((0.0, 0.0), (4.0, 0.0)),
        segment((2.0, 0.0), (9.0, 0.0))
    ));
    assert!(!curves_meet(
        segment((0.0, 0.0), (4.0, 0.0)),
        segment((5.0, 0.0), (9.0, 0.0))
    ));
    assert!(!curves_meet(
        segment((0.0, 0.0), (4.0, 0.0)),
        segment((0.0, 1.0), (4.0, 1.0))
    ));
    assert!(!curves_meet(
        segment((0.0, 0.0), (4.0, 0.0)),
        segment((6.0, -1.0), (6.0, 1.0))
    ));
}

#[test]
fn a_line_meets_a_circle_where_it_crosses_or_touches_it() {
    let circle = round((0.0, 0.0), 2.0);
    assert!(curves_meet(segment((-5.0, 0.0), (5.0, 0.0)), circle));
    assert!(curves_meet(circle, segment((2.0, -5.0), (2.0, 5.0))));
    assert!(!curves_meet(segment((-5.0, 3.0), (5.0, 3.0)), circle));
    assert!(!curves_meet(segment((-1.0, 0.0), (1.0, 0.0)), circle));
    assert!(!curves_meet(segment((3.0, 0.0), (6.0, 0.0)), circle));
}

#[test]
fn circles_meet_where_they_cross_touch_or_coincide_and_not_when_nested() {
    assert!(curves_meet(round((0.0, 0.0), 2.0), round((3.0, 0.0), 2.0)));
    assert!(curves_meet(round((0.0, 0.0), 2.0), round((4.0, 0.0), 2.0)));
    assert!(curves_meet(round((0.0, 0.0), 2.0), round((0.0, 0.0), 2.0)));
    assert!(!curves_meet(round((0.0, 0.0), 2.0), round((0.0, 0.0), 1.0)));
    assert!(!curves_meet(round((0.0, 0.0), 2.0), round((9.0, 0.0), 2.0)));
    assert!(!curves_meet(round((0.0, 0.0), 5.0), round((1.0, 0.0), 1.0)));
}

#[test]
fn an_arc_meets_a_line_only_within_its_sweep() {
    let arc = LoopCurve::Arc {
        center: Point2::new(0.0, 0.0),
        radius: PositiveLength::new(2.0).unwrap(),
        start_angle: 0.0,
        sweep: std::f64::consts::FRAC_PI_2,
    };
    assert!(curves_meet(arc, segment((0.0, -3.0), (0.0, 3.0))));
    assert!(!curves_meet(arc, segment((-3.0, 0.0), (-1.0, 0.0))));
    assert!(!curves_meet(arc, segment((0.0, -3.0), (0.0, -1.0))));
}

#[test]
fn loose_lines_block_the_split_at_the_boundary_and_inside_the_outer_closure() {
    let circles = [((10.0, 10.0), 2.0)];
    for (start, end, blocks) in [
        ((50.0, 10.0), (60.0, 10.0), false),
        ((-10.0, 20.0), (50.0, 20.0), true),
        ((5.0, 30.0), (35.0, 30.0), true),
        ((40.0, 15.0), (50.0, 15.0), true),
    ] {
        assert_eq!(
            faces(
                &circles,
                vec![line(50, start, end)],
                &[0],
                &[(0, Vec::new())]
            )
            .is_none(),
            blocks,
        );
    }
}

#[test]
fn loose_round_curves_use_their_locus_for_the_split() {
    let circles = [((10.0, 10.0), 2.0)];
    for (center, radius, blocks) in [
        ((60.0, 20.0), 2.0, false),
        ((20.0, 20.0), 2.0, true),
        ((40.0, 20.0), 2.0, true),
        ((20.0, 20.0), 50.0, false),
    ] {
        assert_eq!(
            faces(
                &circles,
                vec![circle(50, center, radius)],
                &[0],
                &[(0, Vec::new())]
            )
            .is_none(),
            blocks,
        );
    }
    for (center, radius, start, end, blocks) in [
        ((41.0, 20.0), 2.0, 0.0, std::f64::consts::FRAC_PI_2, false),
        (
            (41.0, 20.0),
            2.0,
            std::f64::consts::PI,
            std::f64::consts::TAU,
            true,
        ),
        ((20.0, 20.0), 50.0, 0.0, std::f64::consts::FRAC_PI_2, false),
        ((20.0, 20.0), 2.0, 0.0, std::f64::consts::FRAC_PI_2, true),
    ] {
        let arc = entity(
            50,
            ReadCurve::geometric(PlanarCurve::Arc {
                center: point(center),
                radius: cadmpeg_ir::scalar::PositiveLength::new(radius).expect("radius"),
                start: Angle::new(start).expect("angle"),
                end: Angle::new(end).expect("angle"),
            }),
        );
        assert_eq!(
            faces(&circles, vec![arc], &[0], &[(0, Vec::new())]).is_none(),
            blocks
        );
    }
}

fn raw(ordinal: u32, owner: u32, kind: &serde_json::Value) -> crate::sketch::PmDcSketchEntity {
    raw_with_flags(ordinal, owner, 0, kind)
}

fn raw_with_flags(
    ordinal: u32,
    owner: u32,
    flags: u32,
    kind: &serde_json::Value,
) -> crate::sketch::PmDcSketchEntity {
    let mut entity: crate::sketch::PmDcSketchEntity = json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:pmdc:sketch-entity#segment-{ordinal}"),
        "type_id": "3bdf52ced011d0d20008ccbc0663dc09",
        "segment_token": "segment", "record_ordinal": ordinal,
        "save_version_major": 22,
        "header": {"header_value": 0, "header_id": 0, "flags": 0, "source_index": 0,
            "next": {"index": 0, "qualified": false},
            "context": {"index": 0, "qualified": false}},
        "entity_flags": flags, "sketch": {"index": owner, "qualified": true}, "kind": kind,
    }))
    .expect("raw entity");
    entity.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(entity.kind.record_type_id());
    entity
}

fn native(raw: &crate::sketch::PmDcSketchEntity) -> ReadEntity {
    let mut read = entity(
        0,
        ReadCurve::native(cadmpeg_core::nonblank_literal!("test")),
    );
    read.id = crate::sketch::entity_id(raw).expect("id");
    read.native_ref = Some(raw.id());
    read
}

fn non_curve_kinds() -> [serde_json::Value; 3] {
    [
        cadmpeg_core::json!({"form": "point", "position": [0.0, 0.0],
            "endpoint_of": {"marker": 2, "metadata": null, "references": []},
            "center_of": {"marker": 2, "metadata": null, "references": []},
            "state": null, "associations": null}),
        cadmpeg_core::json!({"form": "polygon", "reference": {"index": 0, "qualified": false}, "value": 0}),
        cadmpeg_core::json!({"form": "block_member", "instances": {"marker": 2, "metadata": null, "references": []},
            "member": {"index": 0, "qualified": false}}),
    ]
}

fn block(ordinal: u32, owner: u32, definition: u32) -> crate::sketch::PmDcSketchEntity {
    raw(
        ordinal,
        owner,
        &cadmpeg_core::json!({
            "form": "block_instance", "definition": {"index": definition, "qualified": true},
            "group": {"index": 0, "qualified": false}, "masks": [273, 202],
            "placement": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], "value": 1,
        }),
    )
}

#[test]
fn a_block_requires_every_placed_definition_curve() {
    let instance = block(50, 1, 101);
    let definition_curve = |ordinal| {
        raw(
            ordinal,
            101,
            &cadmpeg_core::json!({
                "form": "circle", "points": {"marker": 2, "metadata": null, "references": []},
                "auxiliary": [], "center": {"index": 0, "qualified": false}, "radius": 0.2, "state": 1,
            }),
        )
    };
    let definitions = [definition_curve(101), definition_curve(102)];
    for (definition_count, placed_count, native_geometry) in [
        (0, 0, false),
        (2, 0, false),
        (2, 1, false),
        (2, 2, false),
        (2, 2, true),
    ] {
        let (sketch, mut entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
        entities.push(native(&instance));
        for definition in &definitions[..placed_count] {
            let mut placed = circle(60, (60.0, 20.0), 2.0);
            placed.id = crate::sketch::block_curve_id(&instance, definition).expect("id");
            if native_geometry {
                placed.curve = ReadCurve::native(cadmpeg_core::nonblank_literal!("test"));
            }
            entities.push(placed);
        }
        let mut raw_entities = vec![instance.clone()];
        raw_entities.extend(definitions[..definition_count].iter().cloned());
        let index = ProfileIndex::new(&[], &[], &[], &raw_entities, &entities);
        let missing = index
            .incomplete_sketches
            .get(&("segment", 0))
            .map_or(&[][..], Vec::as_slice);
        assert_eq!(
            index
                .material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], missing)
                .is_some(),
            definition_count == 2 && placed_count == 2 && !native_geometry
        );
    }
}

#[test]
fn block_completion_requires_every_geometry_producer_in_the_definition() {
    let instance = block(50, 1, 101);
    let curve = raw(
        101,
        101,
        &cadmpeg_core::json!({
            "form": "circle", "points": {"marker": 2, "metadata": null, "references": []},
            "auxiliary": [], "center": {"index": 0, "qualified": false}, "radius": 0.2, "state": 1,
        }),
    );
    let mut spline = crate::test_support::sketch_curves::open_cubic_entities()
        .into_iter()
        .find(|entity| {
            matches!(
                entity.kind,
                crate::sketch::PmDcSketchEntityKind::Spline { .. }
            )
        })
        .expect("spline");
    spline.identity.segment_token = cadmpeg_ir::identity_key!("segment");
    spline.identity.record_ordinal = 102;
    spline.edit(|payload| payload.sketch = crate::pmdc::PmDcReference::from_packed(0x8000_0065));
    let mut nested_curve = curve.clone();
    nested_curve.identity.record_ordinal = 201;
    nested_curve
        .edit(|payload| payload.sketch = crate::pmdc::PmDcReference::from_packed(0x8000_00c9));
    for (additional, complete) in [
        (Vec::new(), true),
        (vec![block(102, 101, 201), nested_curve], false),
        (vec![spline], false),
    ]
    .into_iter()
    .chain(
        non_curve_kinds()
            .into_iter()
            .map(|kind| (vec![raw(102, 101, &kind)], true)),
    ) {
        let (sketch, mut entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
        entities.push(native(&instance));
        let mut placed = circle(60, (60.0, 20.0), 2.0);
        placed.id = crate::sketch::block_curve_id(&instance, &curve).expect("id");
        entities.push(placed);
        let mut raw_entities = vec![instance.clone(), curve.clone()];
        raw_entities.extend(additional);
        let index = ProfileIndex::new(&[], &[], &[], &raw_entities, &entities);
        let missing = index
            .incomplete_sketches
            .get(&("segment", 0))
            .map_or(&[][..], Vec::as_slice);
        assert_eq!(
            index
                .material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], missing,)
                .is_some(),
            complete
        );
    }
}

#[test]
fn missing_raw_lines_are_located_before_the_split_gate() {
    let references = |indices: &[u32]| {
        cadmpeg_core::json!({
            "marker": 2,
            "metadata": if indices.is_empty() { serde_json::Value::Null } else {
                cadmpeg_core::json!({"values": [2, 0], "width": "u32"})
            },
            "references": indices.iter().map(|index| cadmpeg_core::json!({"index": index, "qualified": true})).collect::<Vec<_>>(),
        })
    };
    for (start, end, blocks) in [
        ([5.0, 1.0], [6.0, 1.0], false),
        ([-1.0, 2.0], [5.0, 2.0], true),
        ([0.5, 3.0], [3.5, 3.0], true),
    ] {
        let point = |ordinal, position| {
            raw(
                ordinal,
                1,
                &cadmpeg_core::json!({
                    "form": "point", "position": position,
                    "endpoint_of": references(&[]), "center_of": references(&[]),
                    "state": null, "associations": null,
                }),
            )
        };
        let mut raw_entities = [
            point(50, start),
            point(51, end),
            raw(
                52,
                1,
                &cadmpeg_core::json!({
                    "form": "line", "points": references(&[51, 52]), "auxiliary": [],
                    "origin": start, "direction": [1.0, 0.0],
                }),
            ),
        ];
        let (sketch, entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
        let index = ProfileIndex::new(&[], &[], &[], &raw_entities, &entities);
        let missing = index
            .incomplete_sketches
            .get(&("segment", 0))
            .expect("missing line");
        assert!(matches!(missing.as_slice(), [Some(LoopCurve::Line { .. })]));
        assert_eq!(
            index
                .material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], missing)
                .is_none(),
            blocks
        );
        let mut construction = json::to_value(&raw_entities[2]).expect("line");
        construction["entity_flags"] = cadmpeg_core::json!(0x80000);
        raw_entities[2] = json::from_value(construction).expect("construction line");
        let index = ProfileIndex::new(&[], &[], &[], &raw_entities, &entities);
        assert!(!index.incomplete_sketches.contains_key(&("segment", 0)));
        assert!(index
            .material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[])
            .is_some());
    }
}

#[test]
fn stray_line_inside_material_records_refusal_instead_of_silent_fallback() {
    let circles = [((10.0, 10.0), 2.0)];
    let (sketch, mut entities) = square_and_circles(&circles);
    entities.push(line(50, (5.0, 30.0), (35.0, 30.0)));
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        None
    );
    let losses = index.split_losses();
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>(),
        ["feature.profile-split-refused"]
    );
}

#[test]
fn unrelated_touching_loops_outside_selected_material_emit_no_split_refusal() {
    let (mut sketch, mut entities) = square_and_circles(&[]);
    let a = circle(50, (60.0, 20.0), 5.0);
    let b = circle(51, (65.0, 20.0), 5.0);
    sketch.profiles.push(vec![use_of(&a)]);
    sketch.profiles.push(vec![use_of(&b)]);
    entities.extend([a, b]);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        None
    );
    assert!(index.split_losses().is_empty());
}

#[test]
fn disjoint_region_splits_despite_stray_line_in_other_unsplit_region() {
    let (mut sketch, mut entities) =
        square_and_circles(&[((20.0, 20.0), 4.0), ((20.0, 20.0), 8.0)]);
    let rect_b = rectangle(20, (60.0, 0.0), (100.0, 40.0));
    let hole_b = circle(24, (80.0, 20.0), 4.0);
    let stray = line(30, (55.0, 20.0), (105.0, 20.0));
    sketch
        .profiles
        .push(rect_b.iter().map(use_of).collect::<Vec<_>>());
    sketch.profiles.push(vec![use_of(&hole_b)]);
    entities.extend(rect_b);
    entities.push(hole_b);
    entities.push(stray);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(
            &sketch,
            &sketch.profiles,
            &[0, 1, 3, 4],
            &[(0, vec![1]), (2, vec![3])],
            &[]
        ),
        Some(vec![region(0, &[2]), region(2, &[1]), region(3, &[4])])
    );
    assert!(index.split_losses().is_empty());
}

#[test]
fn disjoint_region_splits_despite_overlapping_unrelated_loops() {
    let (mut sketch, mut entities) = square_and_circles(&[((20.0, 20.0), 4.0)]);
    let a = circle(50, (70.0, 20.0), 6.0);
    let b = circle(51, (77.0, 20.0), 6.0);
    sketch.profiles.push(vec![use_of(&a)]);
    sketch.profiles.push(vec![use_of(&b)]);
    entities.extend([a, b]);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        Some(vec![region(0, &[1]), region(1, &[])])
    );
    assert!(index.split_losses().is_empty());
}

#[test]
fn refused_sibling_stays_unsplit_and_reports_loss_while_clean_region_splits() {
    let (mut sketch, mut entities) = square_and_circles(&[((20.0, 20.0), 4.0)]);
    let rect_b = rectangle(20, (60.0, 0.0), (100.0, 40.0));
    let inner_b = circle(24, (80.0, 20.0), 4.0);
    let stray = line(30, (55.0, 20.0), (105.0, 20.0));
    sketch
        .profiles
        .push(rect_b.iter().map(use_of).collect::<Vec<_>>());
    sketch.profiles.push(vec![use_of(&inner_b)]);
    entities.extend(rect_b);
    entities.push(inner_b);
    entities.push(stray);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(
            &sketch,
            &sketch.profiles,
            &[0, 2],
            &[(0, Vec::new()), (1, Vec::new())],
            &[]
        ),
        Some(vec![region(0, &[1]), region(1, &[]), region(2, &[])])
    );
    let losses = index.split_losses();
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>(),
        ["feature.profile-split-refused"]
    );
}

#[test]
fn near_tangent_line_and_circle_pairs_do_not_cross_properly() {
    let radius = PositiveLength::new(10.0).expect("radius");
    let offset = 0.5 * EPS_PROFILE_WIRE_POINT_MM;
    let ring = LoopCurve::Circle {
        center: Point2::new(0.0, 0.0),
        radius,
    };
    // Chord length ~sqrt(8 * 10 * 5e-6) = 0.02 >> EPS_PROFILE_WIRE_POINT_MM (1e-5).
    for y in [radius.get() - offset, radius.get() + offset] {
        let tangent = LoopCurve::Line {
            start: Point2::new(-20.0, y),
            end: Point2::new(20.0, y),
        };
        assert!(
            !curves_cross_properly(tangent, ring),
            "line at y={y} must be treated as tangent"
        );
    }
    for cx in [2.0 * radius.get() - offset, 2.0 * radius.get() + offset] {
        let other = LoopCurve::Circle {
            center: Point2::new(cx, 0.0),
            radius,
        };
        assert!(
            !curves_cross_properly(ring, other),
            "circle at cx={cx} must be treated as tangent"
        );
    }
}

#[test]
fn an_unplaceable_loop_beside_a_covered_one_is_a_reported_refusal() {
    let (mut sketch, mut entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
    let unplaced = entity(
        50,
        ReadCurve::native(cadmpeg_core::nonblank_literal!("ellipse")),
    );
    sketch.profiles.push(vec![use_of(&unplaced)]);
    entities.push(unplaced);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, &[0], &[(0, Vec::new())], &[]),
        None
    );
    assert_eq!(
        index
            .split_losses()
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>(),
        ["feature.profile-split-refused"]
    );
}

fn split_refusals(
    mut sketch: ReadSketch,
    mut entities: Vec<ReadEntity>,
    selected: &[usize],
    nested: &[(usize, Vec<usize>)],
) -> Vec<String> {
    let unplaced = entity(
        50,
        ReadCurve::native(cadmpeg_core::nonblank_literal!("ellipse")),
    );
    sketch.profiles.push(vec![use_of(&unplaced)]);
    entities.push(unplaced);
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.material_faces(&sketch, &sketch.profiles, selected, nested, &[]),
        None
    );
    index
        .split_losses()
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

#[test]
fn a_loop_beside_an_unplaceable_outer_loop_is_a_reported_refusal() {
    let (sketch, entities) = square_and_circles(&[((10.0, 10.0), 2.0)]);
    assert_eq!(
        split_refusals(sketch, entities, &[2], &[(0, Vec::new())]),
        ["feature.profile-split-refused"]
    );
}

#[test]
fn a_loop_inside_a_selected_hole_beside_an_unplaceable_hole_is_not_a_refusal() {
    let (sketch, entities) = square_and_circles(&[((20.0, 20.0), 8.0), ((20.0, 20.0), 3.0)]);
    assert_eq!(
        split_refusals(sketch, entities, &[0, 1, 3], &[(0, vec![1, 2])]),
        Vec::<&str>::new()
    );
}
