// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_mechanism::robot::{
    Contact, Drive, Follower, Form, Freedom, Held, Hold, Inertial, Joint, Link, Mesh, Motion, On,
    Pose, Robot, Shape,
};

use super::{files, stl, Writer};

fn at(x: f64) -> Pose {
    Pose {
        position: [x, 0.0, 0.0],
        ..Pose::default()
    }
}

/// A quarter turn about z at `x`.
fn turned(x: f64) -> Pose {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    Pose {
        rotation: [half, 0.0, 0.0, half],
        ..at(x)
    }
}

fn freedom(name: &str) -> Freedom {
    Freedom {
        name: name.to_owned(),
        motion: Motion::Turn,
        axis: [0.0, 0.0, 1.0],
        limits: [None; 2],
        at: 0.0,
        point: [0.0; 3],
        along: [0.0, 0.0, 1.0],
        drives: Vec::new(),
    }
}

fn hold(parent: Option<usize>, frames: [Pose; 2], freedoms: Vec<Freedom>) -> Hold {
    let name = freedoms.first().map_or("fixed", |first| &first.name);
    Hold {
        parent,
        place: Pose::default(),
        joint: Joint {
            name: name.to_owned(),
            frames,
            freedoms,
        },
    }
}

fn link(name: &str, held: Held) -> Link {
    Link {
        name: name.to_owned(),
        held,
        inertial: Inertial {
            mass: 6.0,
            center: at(0.5),
            moments: [3.0, 4.0, 5.0],
        },
        shapes: Vec::new(),
    }
}

/// `base`, and `arm` that `freedoms` hold 2 m from it.
fn pair(base: Held, freedoms: Vec<Freedom>) -> Robot {
    Robot {
        name: "pair".to_owned(),
        links: vec![
            link("base", base),
            link(
                "arm",
                Held::By(hold(Some(0), [at(2.0), at(0.25)], freedoms)),
            ),
        ],
        gravity: 9.81,
        ..Robot::default()
    }
}

/// The text of a model and the codes of its losses.
fn write(robot: &Robot) -> (String, BTreeSet<String>) {
    let (files, _) = files(robot, None);
    let mut writer = Writer::new(robot, &files);
    writer.write();
    let losses = writer.losses();
    let codes = losses.iter().map(|loss| loss.code.local_code().to_owned());
    let codes = codes.collect();
    (writer.out, codes)
}

fn codes<const N: usize>(codes: [&str; N]) -> BTreeSet<String> {
    codes.map(str::to_owned).into()
}

/// The element `tag` of the model with this name.
fn named<'a>(model: &'a roxmltree::Document<'_>, tag: &str, name: &str) -> roxmltree::Node<'a, 'a> {
    let mut elements = model.root_element().children();
    elements
        .find(|node| node.has_tag_name(tag) && node.attribute("name") == Some(name))
        .unwrap_or_else(|| panic!("no {tag} {name}"))
}

/// The one element at `path` in `node`.
fn inside<'a>(node: roxmltree::Node<'a, 'a>, path: &str) -> roxmltree::Node<'a, 'a> {
    path.split('/').fold(node, |node, tag| {
        let mut found = node.children().filter(|node| node.has_tag_name(tag));
        let first = found.next().unwrap_or_else(|| panic!("no {tag}"));
        assert!(found.next().is_none(), "more than one {tag}");
        first
    })
}

fn numbers(node: roxmltree::Node<'_, '_>, name: &str) -> Vec<f64> {
    let values = node.attribute(name).unwrap_or_default();
    let values = values.split_ascii_whitespace();
    values.map(|value| value.parse().unwrap()).collect()
}

/// The type, the parent, and the child of a joint.
fn ends<'a>(joint: roxmltree::Node<'a, 'a>) -> [&'a str; 3] {
    let link = |tag| inside(joint, tag).attribute("link").unwrap();
    [
        joint.attribute("type").unwrap(),
        link("parent"),
        link("child"),
    ]
}

fn elements<'a>(model: &'a roxmltree::Document<'_>, tag: &str) -> Vec<&'a str> {
    let children = model.root_element().children();
    let elements = children.filter(|node| node.has_tag_name(tag));
    elements.filter_map(|node| node.attribute("name")).collect()
}

#[test]
fn the_base_of_a_free_tree_is_the_root_in_world_coordinates() {
    let (text, losses) = write(&pair(Held::Free(turned(3.0)), vec![freedom("hinge")]));
    let model = roxmltree::Document::parse(&text).unwrap();
    assert_eq!(elements(&model, "link"), ["base", "arm"]);
    assert_eq!(elements(&model, "joint"), ["hinge"]);
    // The center at 0.5 along x of a link that is turned to y.
    let center = inside(named(&model, "link", "base"), "inertial/origin");
    for (value, stated) in numbers(center, "xyz").into_iter().zip([3.0, 0.5, 0.0]) {
        assert!((value - stated).abs() < 1e-12, "{value} {stated}");
    }
    assert!((numbers(center, "rpy")[2] - FRAC_PI_2).abs() < 1e-12);
    let hinge = named(&model, "joint", "hinge");
    assert_eq!(ends(hinge), ["continuous", "base", "arm"]);
    let place = numbers(inside(hinge, "origin"), "xyz");
    assert!((place[0] - 3.0).abs() < 1e-12 && (place[1] - 2.0).abs() < 1e-12);
    // The frame of the arm is that of the joint, 0.25 along it.
    let arm = inside(named(&model, "link", "arm"), "inertial/origin");
    assert_eq!(numbers(arm, "xyz"), [0.25, 0.0, 0.0]);
    assert_eq!(losses, codes(["link.free-omitted"]));
}

#[test]
fn a_model_with_fixed_geometry_or_more_trees_has_a_world_link() {
    let mut robot = pair(Held::Free(at(3.0)), vec![freedom("hinge")]);
    robot.links.push(link("loose", Held::Free(at(5.0))));
    robot.links.push(link(
        "wall",
        Held::By(hold(None, [at(7.0), at(0.0)], Vec::new())),
    ));
    let (text, losses) = write(&robot);
    // A joint states that each of these is free.
    assert_eq!(losses, codes([]));
    let model = roxmltree::Document::parse(&text).unwrap();
    assert_eq!(
        elements(&model, "link"),
        ["world", "base", "arm", "loose", "wall"]
    );
    for (joint, stated, x) in [
        ("base_free", ["floating", "world", "base"], 3.0),
        ("loose_free", ["floating", "world", "loose"], 5.0),
        ("fixed", ["fixed", "world", "wall"], 7.0),
    ] {
        let joint = named(&model, "joint", joint);
        assert_eq!(ends(joint), stated);
        assert_eq!(numbers(inside(joint, "origin"), "xyz"), [x, 0.0, 0.0]);
    }

    let mut robot = pair(Held::Free(at(3.0)), vec![freedom("hinge")]);
    robot.fixed.push(Shape {
        form: Form::Ball(0.1),
        place: at(1.0),
        color: None,
        shown: true,
        contact: None,
    });
    let (text, _) = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    let ball = inside(named(&model, "link", "world"), "visual/origin");
    assert_eq!(numbers(ball, "xyz"), [1.0, 0.0, 0.0]);
}

#[test]
fn a_joint_with_two_freedoms_has_a_light_link_between_them() {
    let slide = Freedom {
        motion: Motion::Slide,
        limits: [Some(-0.1), None],
        ..freedom("slide")
    };
    let turn = Freedom {
        axis: [1.0, 0.0, 0.0],
        limits: [Some(-1.0), Some(2.0)],
        ..freedom("turn")
    };
    let (text, _) = write(&pair(Held::Free(Pose::default()), vec![slide, turn]));
    let model = roxmltree::Document::parse(&text).unwrap();
    let slide = named(&model, "joint", "slide");
    let turn = named(&model, "joint", "turn");
    let [_, _, between] = ends(slide);
    assert_eq!(ends(slide), ["prismatic", "base", between]);
    assert_eq!(ends(turn), ["revolute", between, "arm"]);
    assert_eq!(numbers(inside(slide, "origin"), "xyz"), [2.0, 0.0, 0.0]);
    assert!(!turn.children().any(|node| node.has_tag_name("origin")));
    assert_eq!(numbers(inside(turn, "axis"), "xyz"), [1.0, 0.0, 0.0]);
    assert_eq!(numbers(inside(slide, "limit"), "lower"), [-0.1]);
    assert!(numbers(inside(slide, "limit"), "upper")[0] > 1e5);
    assert_eq!(numbers(inside(turn, "limit"), "lower"), [-1.0]);
    assert_eq!(numbers(inside(turn, "limit"), "upper"), [2.0]);
    let inertial = inside(named(&model, "link", between), "inertial");
    assert_eq!(numbers(inside(inertial, "mass"), "value"), [0.006]);
    assert_eq!(numbers(inside(inertial, "inertia"), "ixx"), [0.005]);
}

#[test]
fn a_locked_freedom_keeps_a_range() {
    let locked = Freedom {
        limits: [Some(0.5); 2],
        ..freedom("locked")
    };
    let (text, _) = write(&pair(Held::Free(Pose::default()), vec![locked]));
    let model = roxmltree::Document::parse(&text).unwrap();
    let limit = inside(named(&model, "joint", "locked"), "limit");
    let [least, most] = ["lower", "upper"].map(|side| numbers(limit, side)[0]);
    assert!(least < most && most - least < 1e-5, "{least} {most}");
}

#[test]
fn a_ball_is_three_turns_about_the_axes() {
    let ball = Freedom {
        motion: Motion::Ball,
        ..freedom("ball")
    };
    let (text, _) = write(&pair(Held::Free(Pose::default()), vec![ball]));
    let model = roxmltree::Document::parse(&text).unwrap();
    let mut above = "base".to_owned();
    for (letter, axis) in [
        ("x", [1.0, 0.0, 0.0]),
        ("y", [0.0, 1.0, 0.0]),
        ("z", [0.0, 0.0, 1.0]),
    ] {
        let joint = named(&model, "joint", &format!("ball_{letter}"));
        let [kind, parent, child] = ends(joint);
        assert_eq!([kind, parent], ["continuous", above.as_str()]);
        assert_eq!(numbers(inside(joint, "axis"), "xyz"), axis);
        child.clone_into(&mut above);
    }
    assert_eq!(above, "arm");
}

#[test]
fn drives_state_an_effort_and_a_damping_or_are_reported() {
    let drive = Drive {
        position: 0.0,
        velocity: 0.0,
        stiffness: 0.0,
        damping: 3.0,
        limit: Some(40.0),
    };
    let driven = |drives| {
        let hinge = Freedom {
            drives,
            ..freedom("hinge")
        };
        write(&pair(Held::Free(Pose::default()), vec![hinge]))
    };
    let damper = Drive {
        limit: None,
        ..drive
    };
    let (text, losses) = driven(vec![damper]);
    let model = roxmltree::Document::parse(&text).unwrap();
    let hinge = named(&model, "joint", "hinge");
    assert_eq!(numbers(inside(hinge, "dynamics"), "damping"), [3.0]);
    assert_eq!(losses, codes(["link.free-omitted"]));
    let motor = Drive {
        velocity: 5.0,
        ..drive
    };
    // A damper with a greatest force is a clutch.
    for drive in [motor, drive] {
        let (text, losses) = driven(vec![drive]);
        assert!(!text.contains("dynamics"));
        assert!(text.contains("effort=\"40\""));
        assert_eq!(losses, codes(["joint.drive-omitted", "link.free-omitted"]));
    }
}

#[test]
fn a_follower_mimics_its_leader() {
    let mut robot = pair(Held::Free(Pose::default()), vec![freedom("leader")]);
    let second = hold(Some(1), [at(1.0), at(0.0)], vec![freedom("second")]);
    robot.links.push(link("hand", Held::By(second)));
    let follower = Follower {
        follower: (On::Link(2), 0),
        leader: (On::Link(1), 0),
        rate: -0.5,
        offset: 0.75,
    };
    robot.followers.push(follower);
    let (text, losses) = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    let mimic = inside(named(&model, "joint", "second"), "mimic");
    assert_eq!(mimic.attribute("joint"), Some("leader"));
    assert_eq!(numbers(mimic, "multiplier"), [-0.5]);
    assert_eq!(numbers(mimic, "offset"), [0.75]);
    assert_eq!(losses, codes(["link.free-omitted"]));

    let closing = hold(Some(0), [at(1.0), at(0.0)], vec![freedom("closing")]);
    robot.loops.push((2, closing));
    robot.followers = vec![Follower {
        leader: (On::Loop(0), 0),
        ..follower
    }];
    let (text, losses) = write(&robot);
    assert!(!text.contains("mimic"));
    assert_eq!(
        losses,
        codes([
            "coupling.omitted",
            "joint.loop-omitted",
            "link.free-omitted"
        ])
    );
}

#[test]
fn what_urdf_does_not_state_is_reported() {
    let moved = Freedom {
        at: 0.25,
        ..freedom("hinge")
    };
    let mut robot = pair(Held::Free(Pose::default()), vec![moved]);
    robot.gravity = 1.62;
    robot.links[0].shapes.push(Shape {
        form: Form::Ball(0.1),
        place: Pose::default(),
        color: None,
        shown: false,
        contact: Some(Contact {
            friction: Some(0.3),
        }),
    });
    let (_, losses) = write(&robot);
    assert_eq!(
        losses,
        codes([
            "contact.friction-omitted",
            "joint.start-omitted",
            "link.free-omitted",
            "scene.gravity-omitted"
        ])
    );
}

#[test]
fn a_shape_is_seen_and_collides_as_the_document_states() {
    let mut robot = pair(Held::Free(Pose::default()), vec![freedom("hinge")]);
    let shape = Shape {
        form: Form::Capsule {
            radius: 0.1,
            length: 0.6,
        },
        place: at(0.5),
        color: Some([1.0, 0.5, 0.0, 1.0]),
        shown: true,
        contact: None,
    };
    let hidden = Shape {
        form: Form::Cuboid([1.0, 2.0, 3.0]),
        shown: false,
        contact: Some(Contact::default()),
        ..shape.clone()
    };
    robot.links[1].shapes = vec![shape, hidden];
    let (text, _) = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    let arm = named(&model, "link", "arm");
    let seen = arm.children().filter(|node| node.has_tag_name("visual"));
    let mut seen: Vec<_> = seen
        .map(|visual| {
            assert_eq!(
                numbers(inside(visual, "material/color"), "rgba"),
                [1.0, 0.5, 0.0, 1.0]
            );
            let place = numbers(inside(visual, "origin"), "xyz");
            // The frame of the arm is 0.25 along it.
            assert_eq!(place[..2], [0.25, 0.0]);
            let form = inside(visual, "geometry").first_element_child().unwrap();
            assert_eq!(numbers(form, "radius"), [0.1]);
            (form.tag_name().name(), place[2])
        })
        .collect();
    seen.sort_by(|first, second| first.1.total_cmp(&second.1));
    assert_eq!(seen, [("sphere", -0.3), ("cylinder", 0.0), ("sphere", 0.3)]);
    let cuboid = inside(inside(arm, "collision"), "geometry/box");
    assert_eq!(numbers(cuboid, "size"), [1.0, 2.0, 3.0]);
}

fn mesh(name: &str) -> Mesh {
    Mesh {
        name: name.to_owned(),
        vertices: vec![[0.0, 0.0, 1.0], [2.0, 0.0, 1.0], [0.0, 3.0, 1.0]],
        triangles: vec![[0, 1, 2]],
    }
}

#[test]
fn each_mesh_has_a_file_of_its_own_on_any_file_system() {
    let long = "x".repeat(300);
    let mut names = vec!["Cup", "cup"];
    names.resize(200, &long);
    let robot = Robot {
        name: "Arm".to_owned(),
        meshes: names.into_iter().map(mesh).collect(),
        ..Robot::default()
    };
    let folder = |stem| files(&robot, Some(stem)).0[0].clone();
    assert_eq!(folder("left é-arm.v2"), "left é-arm.v2_meshes/cup.stl");
    assert_eq!(folder("a\u{1}b"), "a_b_meshes/cup.stl");
    assert!(files(&robot, Some("a\u{1}b")).1);
    assert!(!files(&robot, Some("arm")).1);
    assert!(folder(&"é".repeat(127)).len() < 255);
    let (files, replaced) = files(&robot, None);
    assert!(!replaced);
    assert_eq!(files[..2], ["Arm_meshes/cup.stl", "Arm_meshes/cup_2.stl"]);
    assert!(files.iter().all(|file| file.len() < 255));
    assert_eq!(files.iter().collect::<BTreeSet<_>>().len(), files.len());
}

#[test]
fn a_mesh_file_states_each_triangle_with_its_normal() {
    let bytes = stl(&mesh("one")).unwrap();
    assert_eq!(bytes.len(), 84 + 50);
    assert_eq!(bytes[80..84], 1_u32.to_le_bytes());
    let values: Vec<_> = bytes[84..132]
        .chunks_exact(4)
        .map(|value| f32::from_le_bytes(value.try_into().unwrap()))
        .collect();
    let corners = [0.0, 0.0, 1.0, 2.0, 0.0, 1.0, 0.0, 3.0, 1.0];
    assert_eq!(values[..3], [0.0, 0.0, 1.0]);
    assert_eq!(values[3..], corners);
}
