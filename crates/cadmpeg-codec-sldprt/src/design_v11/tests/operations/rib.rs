// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::swept::{Rib, RibGrowth};
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::dressup::unread;
use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with_read};
use crate::design_read::sketches::SketchPlacement;
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::setbacks::MeasuredLength;

const SIDE: &str = "the side of the sketch plane that the wall of a rib lies on";
const DIRECTION: &str = "the direction of a rib";
const GROWTH: &str = "the side of its curves that a rib grows to";
const SKETCH: &str = "the sketch of a rib";
const DRAFT: &str = "the sense of the draft of a rib and the end that its thickness is stated at";

/// A rib in a cube with the corners `(0, 0, 0)` and `(10, 10, 10)`. A line of
/// its sketch runs along x on the plane `y = 5`, whose normal is y, and its
/// middle is `(5, 5, z)`.
struct Case<'a> {
    z: f64,
    /// The points of the thickness dimension, in millimetres, in each lane.
    points: &'a [[[f64; 3]; 2]],
    dimensions: &'a str,
    /// Whether the history record names the sketch of the rib.
    owned: bool,
}

const THICKNESS: &str = r#"<Dimension Name="D1">2mm</Dimension>"#;

/// The points of a thickness of 2 mm across the middle of the line at `z`,
/// from `y = from`.
fn across(from: f64, z: f64) -> [[f64; 3]; 2] {
    [[5.0, from, z], [5.0, from + 2.0, z]]
}

/// A square with the corners `corners`, in order around the direction `normal`.
struct Square {
    corners: [[f64; 3]; 4],
    normal: [f64; 3],
}

/// The square between `low` and `high` in x and y at the height `z`.
fn level(low: [f64; 2], high: [f64; 2], z: f64) -> Square {
    Square {
        corners: [
            [low[0], low[1], z],
            [high[0], low[1], z],
            [high[0], high[1], z],
            [low[0], high[1], z],
        ],
        normal: [0.0, 0.0, 1.0],
    }
}

/// Writes the loop `key` around `square` on the face `face` into `rows`.
fn write_loop(rows: &mut serde_json::Value, key: &str, face: &str, square: &Square) {
    use cadmpeg_core::json;
    let id = |kind: &str, n: usize| format!("synthetic:rib:{kind}#{key}{n}");
    let xyz = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
    let mut push = |arena: &str, row| rows[arena].as_array_mut().unwrap().push(row);
    for (n, corner) in square.corners.into_iter().enumerate() {
        let next = square.corners[(n + 1) % 4];
        let run: [f64; 3] = std::array::from_fn(|axis| next[axis] - corner[axis]);
        let length = run.iter().map(|part| part * part).sum::<f64>().sqrt();
        push(
            "points",
            json!({"id": id("point", n), "position": xyz(corner)}),
        );
        push(
            "vertices",
            json!({"id": id("vertex", n), "point": id("point", n)}),
        );
        push(
            "curves",
            json!({"id": id("curve", n), "geometry": {"kind": "solved", "value":
            {"kind": "line", "origin": xyz(corner), "direction": xyz(run.map(|part| part / length))}}}),
        );
        push(
            "edges",
            json!({"id": id("edge", n),
            "carrier": {"curve": id("curve", n), "param_range": [0.0, length]},
            "ends": {"start": id("vertex", n), "end": id("vertex", (n + 1) % 4)}}),
        );
        push(
            "coedges",
            json!({"id": id("coedge", n), "owner_loop": id("loop", 0),
            "edge": id("edge", n), "radial_next": id("coedge", n), "sense": "forward", "pcurves": []}),
        );
    }
    let coedges: Vec<_> = (0..4).map(|n| id("coedge", n)).collect();
    push(
        "loops",
        json!({"id": id("loop", 0), "face": face,
        "boundary": {"kind": "ring", "coedges": coedges, "vertex_uses": []}}),
    );
}

/// The cube whose top face has the hole `hole`, or none of its top face, with
/// the faces `added`.
fn cube_changed(hole: Option<&Square>, added: &[Square]) -> cadmpeg_ir::document::Topology {
    use cadmpeg_core::json;
    const TOP: &str = "synthetic:cube:face#top";
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut rows = cadmpeg_core::serde_erase::json::to_value(&cube).unwrap();
    let faces = rows["faces"].as_array_mut().unwrap();
    let top = faces.iter().position(|face| face["id"] == TOP).unwrap();
    if let Some(hole) = hole {
        let loops = faces[top]["loops"]["loops"].as_array_mut().unwrap();
        loops.push(json!("synthetic:rib:loop#hole0"));
        write_loop(&mut rows, "hole", TOP, hole);
    } else {
        faces.remove(top);
    }
    for (n, square) in added.iter().enumerate() {
        let key = format!("added{n}-");
        let face = format!("synthetic:rib:face#{n}");
        let surface = format!("synthetic:rib:surface#{n}");
        let xyz = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
        let [first, second, ..] = square.corners;
        let run: [f64; 3] = std::array::from_fn(|axis| second[axis] - first[axis]);
        let length = run.iter().map(|part| part * part).sum::<f64>().sqrt();
        let axis = run.map(|part| part / length);
        rows["surfaces"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": surface,
            "geometry": {"kind": "solved", "value": {"kind": "plane", "origin": xyz(first),
                "normal": xyz(square.normal), "u_axis": xyz(axis)}}}));
        rows["faces"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": face,
            "shell": "synthetic:cube:shell#0", "surface": surface, "sense": "forward",
            "loops": {"kind": "unspecified", "loops": [format!("synthetic:rib:loop#{key}0")]}}));
        write_loop(&mut rows, &key, &face, square);
    }
    cadmpeg_core::serde_erase::json::from_value(rows).unwrap()
}

/// Projects `case` and checks the rib, whether its sketch is read, and the
/// operands that the decoder names as unread.
fn rib(case: &Case<'_>, check: impl FnOnce(&Rib, bool, &str)) {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    rib_of(cube, case, check);
}

/// [`rib`] in the solid `solid`.
fn rib_of(
    solid: cadmpeg_ir::document::Topology,
    case: &Case<'_>,
    check: impl FnOnce(&Rib, bool, &str),
) {
    let children = if case.owned {
        r#" DissectableChildren="8""#
    } else {
        ""
    };
    let keywords = format!(
        r#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Sketch Name="Sketch1" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Feature Name="Rib1" id="20"{children}>{}</Feature></Keywords>"#,
        case.dimensions
    );
    let ir = part_with_history(
        keywords.as_bytes(),
        &[
            ("moExtrusion_c", "Boss", 5),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moRib_c", "Rib1", 20),
        ],
    );
    let (mut ir, mut read) = super::super::state_zero::read_fixture_for(ir);
    read.sketches[0].placement = SketchPlacement::try_resolved(
        Point3::new(-20.0, 5.0, case.z),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let native = crate::test_support::native::sldprt_native(&ir);
    ir.geometry = solid;
    let mut exact = ExactProfiles::default();
    exact.insert_measured_lengths(
        &native.feature_input_lanes[0].id,
        case.points
            .iter()
            .map(|points| {
                let [start, end] = points.map(|point| point.map(|value| value / 1000.0));
                MeasuredLength {
                    name: "D1".into(),
                    object: 15,
                    start,
                    end,
                }
            })
            .collect(),
    );
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Rib1");
    let Operation::Rib(rib) = &feature.definition.operation else {
        panic!("expected rib")
    };
    assert_eq!(rib.extent, Some(Limit::Next));
    let sketch = match &rib.profile.picks {
        Picks::Named(picks) => {
            assert!(matches!(&picks.as_slice()[0].target, PickTarget::Sketch(_)));
            true
        }
        _ => false,
    };
    let message = if feature.unstated.is_some() {
        unread(feature, &typed)
    } else {
        String::new()
    };
    check(rib, sketch, &message);
}

fn grows(rib: &Rib) -> Option<[f64; 3]> {
    let Some(RibGrowth::Along(direction)) = &rib.growth else {
        return None;
    };
    let direction = Vector3::from(direction.resolved?);
    Some([direction.x, direction.y, direction.z])
}

/// The points of the thickness dimension state the side of the wall, and the
/// open face of the wall states the side of the curves it grows to.
#[test]
fn a_rib_states_its_sides_and_grows_away_from_its_open_face() {
    let down = [0.0, 0.0, -1.0];
    let up = [0.0, 0.0, 1.0];
    for (from, z, side, direction) in [
        (4.0, 10.0, None, down),
        (5.0, 10.0, Some(WallSide::Outside), down),
        (3.0, 10.0, Some(WallSide::Inside), down),
        (4.0, 0.0, None, up),
        (5.0, 0.0, Some(WallSide::Outside), up),
    ] {
        for owned in [true, false] {
            let case = Case {
                z,
                points: &[across(from, z)],
                dimensions: THICKNESS,
                owned,
            };
            rib(&case, |rib, sketch, message| {
                assert!(sketch, "{from} {z} {owned}");
                assert_eq!(message, "", "{from} {z} {owned}");
                match (&rib.thickness, &side) {
                    (Some(Thickness::Symmetric(Dimension::Parameter(_))), None) => {}
                    (
                        Some(Thickness::OneSide {
                            value: Some(Dimension::Parameter(_)),
                            side: read,
                        }),
                        Some(_),
                    ) => assert_eq!(read, &side),
                    (thickness, _) => panic!("{from} {z}: {thickness:?}"),
                }
                assert_eq!(grows(rib), Some(direction));
            });
        }
    }
}

/// With no planar face of the solid at its line, the rib grows in the plane of
/// its sketch to a side that stays unread.
#[test]
fn a_rib_without_its_open_face_names_the_side_it_grows_to() {
    let case = Case {
        z: 7.0,
        points: &[across(4.0, 7.0)],
        dimensions: THICKNESS,
        owned: true,
    };
    rib(&case, |rib, _, message| {
        assert!(matches!(rib.thickness, Some(Thickness::Symmetric(_))));
        assert_eq!(rib.growth, Some(RibGrowth::InPlane));
        assert!(message.contains(GROWTH));
        assert!(!message.contains(SIDE));
    });
}

/// A later feature takes the middle of the open face away: a pocket or a boss
/// there, or a wall that crosses the line of the sketch. The side that the rib
/// grows to stays unread. A pocket beside the middle leaves it.
#[test]
fn a_rib_whose_open_face_lost_its_middle_names_the_side_it_grows_to() {
    let hole = level([3.0, 3.0], [7.0, 7.0], 10.0);
    let beside = level([6.0, 3.0], [9.0, 7.0], 10.0);
    let crossing = Square {
        corners: [
            [5.0, 3.0, 8.0],
            [5.0, 7.0, 8.0],
            [5.0, 7.0, 12.0],
            [5.0, 3.0, 12.0],
        ],
        normal: [1.0, 0.0, 0.0],
    };
    let case = Case {
        z: 10.0,
        points: &[across(4.0, 10.0)],
        dimensions: THICKNESS,
        owned: true,
    };
    for (solid, direction) in [
        (
            cube_changed(Some(&hole), &[level([3.0, 3.0], [7.0, 7.0], 8.0)]),
            None,
        ),
        (
            cube_changed(Some(&hole), &[level([3.0, 3.0], [7.0, 7.0], 12.0)]),
            None,
        ),
        (cube_changed(None, &[crossing]), None),
        (
            cube_changed(Some(&beside), &[level([6.0, 3.0], [9.0, 7.0], 8.0)]),
            Some([0.0, 0.0, -1.0]),
        ),
    ] {
        rib_of(solid, &case, |rib, _, message| {
            assert!(matches!(rib.thickness, Some(Thickness::Symmetric(_))));
            assert_eq!(grows(rib), direction);
            assert_eq!(message.contains(GROWTH), direction.is_none());
        });
    }
}

/// Points that hold no wall against the sketch plane, points of another
/// length, two different pairs of points and no points state no side.
#[test]
fn a_rib_whose_points_place_no_wall_names_its_side_and_its_direction() {
    for points in [
        &[][..],
        &[across(4.5, 10.0)],
        &[[[5.0, 4.0, 10.0], [5.0, 5.0, 10.0]]],
        &[across(4.0, 10.0), across(5.0, 10.0)],
        &[[[4.0, 4.0, 10.0], [6.0, 6.0, 10.0]]],
    ] {
        let case = Case {
            z: 10.0,
            points,
            dimensions: THICKNESS,
            owned: true,
        };
        rib(&case, |rib, sketch, message| {
            assert!(sketch);
            assert!(
                matches!(&rib.thickness, Some(Thickness::OneSide { side: None, .. })),
                "{points:?}"
            );
            assert_eq!(rib.growth, None, "{points:?}");
            assert!(message.contains(SIDE) && message.contains(DIRECTION));
        });
    }
}

/// A thickness in the sketch plane belongs to a rib that grows along the
/// normal of that plane.
#[test]
fn a_thickness_in_the_sketch_plane_grows_the_rib_along_its_normal() {
    let case = Case {
        z: 7.0,
        points: &[[[5.0, 5.0, 6.0], [5.0, 5.0, 8.0]]],
        dimensions: THICKNESS,
        owned: true,
    };
    rib(&case, |rib, _, message| {
        assert_eq!(rib.growth, Some(RibGrowth::Normal));
        assert!(message.contains("the side of its curves that the wall of a rib lies on"));
        assert!(message.contains(GROWTH));
    });
}

/// A rib whose record names no sketch takes the one whose line the points of
/// its thickness lie across. Points elsewhere name none.
#[test]
fn a_rib_measured_off_every_line_names_its_sketch() {
    let case = Case {
        z: 10.0,
        points: &[[[6.0, 4.0, 10.0], [6.0, 6.0, 10.0]]],
        dimensions: THICKNESS,
        owned: false,
    };
    rib(&case, |_, sketch, message| {
        assert!(!sketch);
        assert!(message.contains(SKETCH));
    });
}

/// The angle dimension of a rib is its draft. The sense of the draft stays
/// unread.
#[test]
fn a_rib_states_its_draft_angle_and_names_its_sense() {
    let case = Case {
        z: 10.0,
        points: &[across(4.0, 10.0)],
        dimensions: r#"<Dimension Name="D1">2mm</Dimension><Dimension Name="D2">3°</Dimension>"#,
        owned: true,
    };
    rib(&case, |rib, _, message| {
        assert!(matches!(rib.draft, Some(Dimension::Parameter(_))));
        assert_eq!(rib.thickness_at, None);
        assert!(message.contains(DRAFT));
    });
}

/// The class of the record names a rib. The type and the name in the history
/// are in the language of the program.
#[test]
fn a_rib_with_a_localized_type_and_name_is_a_rib() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Nervio1" Type="Nervio" id="20"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#,
        &[("moRib_c", "Nervio1", 20)],
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Nervio1"))
        .unwrap();
    let Operation::Rib(rib) = &feature.definition.operation else {
        panic!("expected rib")
    };
    assert!(rib.thickness.is_some());
}
