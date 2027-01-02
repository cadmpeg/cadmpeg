// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_mechanism::robot::{
    Contact, Drive, Follower, Form, Freedom, Held, Hold, Inertial, Joint, Link, Mesh, Motion, On,
    Pose, Robot, Shape,
};

use super::{nested, write, MOST_NESTED};

fn at(x: f64) -> Pose {
    Pose {
        position: [x, 0.0, 0.0],
        ..Pose::default()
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

fn hold(parent: Option<usize>, x: f64, freedoms: Vec<Freedom>) -> Hold {
    Hold {
        parent,
        place: at(x),
        joint: Joint {
            name: freedoms
                .first()
                .map_or("fixed", |first| &first.name)
                .to_owned(),
            frames: [at(x), Pose::default()],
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

/// A fixed link `a`, and `b` and `c` in a row that `freedoms` hold.
fn row([second, third]: [Freedom; 2]) -> Robot {
    Robot {
        name: "row".to_owned(),
        links: vec![
            link("a", Held::By(hold(None, 1.0, Vec::new()))),
            link("b", Held::By(hold(Some(0), 2.0, vec![second]))),
            link("c", Held::By(hold(Some(1), 3.0, vec![third]))),
        ],
        gravity: 9.81,
        ..Robot::default()
    }
}

fn hinges() -> [Freedom; 2] {
    [freedom("first"), freedom("second")]
}

/// The first element `tag` whose attribute `name` is `value`.
fn find<'a>(
    model: &'a roxmltree::Document<'_>,
    tag: &str,
    name: &str,
    value: &str,
) -> roxmltree::Node<'a, 'a> {
    model
        .descendants()
        .find(|node| node.has_tag_name(tag) && node.attribute(name) == Some(value))
        .unwrap_or_else(|| panic!("no {tag} with {name} {value}"))
}

fn numbers(node: roxmltree::Node<'_, '_>, name: &str) -> Vec<f64> {
    let values = node.attribute(name).unwrap_or_default();
    let values = values.split_ascii_whitespace();
    values.map(|value| value.parse().unwrap()).collect()
}

/// `MuJoCo` takes no time constant below two of its steps of 2 ms, and no share
/// above 0.9999.
#[track_caller]
fn assert_stiff(relation: roxmltree::Node<'_, '_>) {
    assert_eq!(numbers(relation, "solref"), [0.004, 1.0]);
    assert_eq!(numbers(relation, "solimp")[..2], [0.9999, 0.9999]);
}

#[test]
fn each_link_is_a_body_in_the_one_that_holds_it() {
    let mut robot = row([
        Freedom {
            at: 0.25,
            limits: [Some(-0.5), None],
            point: [7.0, 8.0, 9.0],
            ..freedom("first")
        },
        Freedom {
            motion: Motion::Slide,
            ..freedom("second")
        },
    ]);
    robot.links.push(link("free", Held::Free(at(4.0))));
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert_eq!(
        numbers(find(&model, "option", "gravity", "0 0 -9.81"), "gravity")[2],
        -9.81
    );
    for (name, holder, x) in [
        ("a", None, 1.0),
        ("b", Some("a"), 2.0),
        ("c", Some("b"), 3.0),
    ] {
        let body = find(&model, "body", "name", name);
        assert_eq!(body.parent().unwrap().attribute("name"), holder);
        assert_eq!(numbers(body, "pos"), [x, 0.0, 0.0]);
    }
    let first = find(&model, "joint", "name", "first");
    assert_eq!(first.parent().unwrap().attribute("name"), Some("b"));
    assert_eq!(first.attribute("type"), Some("hinge"));
    assert_eq!(numbers(first, "ref"), [0.25]);
    assert_eq!(numbers(first, "pos"), [7.0, 8.0, 9.0]);
    let range = numbers(first, "range");
    assert!(range[0] == -0.5 && range[1] > 1e6, "{range:?}");
    let second = find(&model, "joint", "name", "second");
    assert_eq!(second.attribute("type"), Some("slide"));
    assert_eq!(second.attribute("range"), None);
    let free = find(&model, "freejoint", "name", "free:free");
    assert_eq!(free.parent().unwrap().attribute("name"), Some("free"));
    assert_eq!(
        free.parent().unwrap().parent().unwrap().tag_name().name(),
        "worldbody"
    );
}

#[test]
fn a_loop_closes_with_a_second_body_that_shares_the_mass() {
    let mut robot = row(hinges());
    robot.loops = vec![(2, hold(Some(0), 5.0, vec![freedom("closing")]))];
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    let second = find(&model, "body", "name", "c:closing");
    assert_eq!(second.parent().unwrap().attribute("name"), Some("a"));
    assert_eq!(numbers(second, "pos"), [5.0, 0.0, 0.0]);
    let mut mass = 0.0;
    for name in ["c", "c:closing"] {
        let body = find(&model, "body", "name", name);
        let mut inertial = body.children().filter(|node| node.has_tag_name("inertial"));
        let inertial = inertial.next().unwrap();
        assert_eq!(numbers(inertial, "diaginertia"), [1.5, 2.0, 2.5]);
        mass += numbers(inertial, "mass")[0];
    }
    assert_eq!(mass, 6.0);
    let weld = find(&model, "weld", "body2", "c");
    assert_eq!(weld.attribute("body1"), Some("c:closing"));
    assert_stiff(weld);
    let apart: Vec<_> = model
        .descendants()
        .filter(|node| node.has_tag_name("exclude"))
        .map(|node| ["body1", "body2"].map(|side| node.attribute(side).unwrap()))
        .collect();
    assert_eq!(apart, [["world", "a"], ["a", "b"], ["a", "c"], ["b", "c"]]);
}

#[test]
fn a_loop_without_a_freedom_is_a_weld_of_the_two_links() {
    let mut robot = row(hinges());
    robot.loops = vec![(2, hold(None, 6.0, Vec::new()))];
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    let weld = find(&model, "weld", "body2", "c");
    assert_eq!(weld.attribute("body1"), Some("world"));
    let bodies = model.descendants().filter(|node| node.has_tag_name("body"));
    assert_eq!(bodies.count(), 3);
}

#[test]
fn an_equality_relates_the_coordinates_of_a_follower() {
    let (x0, y0) = (0.5, -2.0);
    for (rate, offset) in [(-3.0, 0.75), (0.01, 0.75), (0.0, -2.0)] {
        let [mut first, mut second] = hinges();
        (first.at, second.at) = (x0, y0);
        let mut robot = row([first, second]);
        robot.followers = vec![Follower {
            follower: (On::Link(2), 0),
            leader: (On::Link(1), 0),
            rate,
            offset,
        }];
        let text = write(&robot);
        let model = roxmltree::Document::parse(&text).unwrap();
        let relation = model
            .descendants()
            .find(|node| node.has_attribute("polycoef"));
        let relation = relation.unwrap();
        assert_stiff(relation);
        let poly = numbers(relation, "polycoef");
        // MuJoCo makes a relation with a rate below 1 soft.
        assert!(rate == 0.0 || poly[1].abs() >= 1.0, "{poly:?}");
        // It holds a − a₀ = c₀ + c₁ (b − b₀), with a₀ and b₀ the `ref`.
        for x in [0.0, 0.5, 4.0] {
            let (x, y) = (x, rate * x + offset);
            let (a, b) = match relation.attribute("joint1") {
                Some("second") => (y - y0, x - x0),
                _ => (x - x0, y - y0),
            };
            let expected = poly[0] + poly[1] * b;
            assert!((a - expected).abs() < 1e-9, "{a} is not {expected}");
        }
    }
}

#[test]
fn an_actuator_has_the_force_of_its_drive() {
    let drive = Drive {
        position: 0.5,
        velocity: 0.25,
        stiffness: 8.0,
        damping: 2.0,
        limit: Some(16.0),
    };
    let motor = Drive {
        stiffness: 0.0,
        limit: None,
        ..drive
    };
    let [mut first, mut second] = hinges();
    first.drives = vec![drive];
    second.drives = vec![motor];
    let text = write(&row([first, second]));
    let model = roxmltree::Document::parse(&text).unwrap();
    let controls = numbers(find(&model, "key", "name", "initial"), "ctrl");
    for ((name, drive), control) in [("first", drive), ("second", motor)]
        .into_iter()
        .zip(controls)
    {
        let actuator = find(&model, "general", "joint", name);
        let gain = numbers(actuator, "gainprm")[0];
        let bias = numbers(actuator, "biasprm");
        for (at, speed) in [(0.0, 0.0), (1.0, -3.0)] {
            let force = gain * control + bias[0] + bias[1] * at + bias[2] * speed;
            let expected =
                drive.stiffness * (drive.position - at) + drive.damping * (drive.velocity - speed);
            assert_eq!(force, expected, "{name}");
        }
        let limit = numbers(actuator, "forcerange");
        assert_eq!(
            limit,
            drive.limit.map_or(Vec::new(), |limit| vec![-limit, limit])
        );
    }
}

#[test]
fn a_shape_is_a_geom_of_its_form() {
    let shape = |form| Shape {
        form,
        place: Pose::default(),
        color: Some([0.25, 0.5, 0.75, 1.0]),
        shown: true,
        contact: Some(Contact {
            friction: Some(0.3),
        }),
    };
    let mut robot = row(hinges());
    robot.meshes = vec![Mesh {
        name: "triangle".to_owned(),
        vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        triangles: vec![[0, 1, 2]],
    }];
    robot.links[0].shapes = vec![
        Shape {
            contact: None,
            ..shape(Form::Mesh(0))
        },
        Shape {
            shown: false,
            ..shape(Form::Ball(2.0))
        },
        shape(Form::Cuboid([2.0, 4.0, 6.0])),
    ];
    robot.fixed = vec![shape(Form::Capsule {
        radius: 1.0,
        length: 8.0,
    })];
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    // The compiler of MuJoCo refuses a mesh of three vertices.
    let mesh = find(&model, "mesh", "name", "triangle");
    assert_eq!(numbers(mesh, "vertex").len(), 12);
    assert_eq!(numbers(mesh, "face"), [0.0, 1.0, 2.0]);
    let seen = find(&model, "geom", "mesh", "triangle");
    assert_eq!(seen.attribute("contype"), Some("0"));
    assert_eq!(numbers(seen, "rgba"), [0.25, 0.5, 0.75, 1.0]);
    let ball = find(&model, "geom", "type", "sphere");
    assert_eq!(numbers(ball, "size"), [2.0]);
    assert_eq!(ball.attribute("group"), Some("3"));
    assert_eq!(numbers(ball, "friction"), [0.3]);
    // MuJoCo states half the sides of a box and half the length of a capsule.
    let cuboid = find(&model, "geom", "type", "box");
    assert_eq!(numbers(cuboid, "size"), [1.0, 2.0, 3.0]);
    let capsule = find(&model, "geom", "type", "capsule");
    assert_eq!(numbers(capsule, "size"), [1.0, 4.0]);
    assert_eq!(capsule.parent().unwrap().tag_name().name(), "worldbody");
}

#[test]
fn a_model_counts_the_bodies_in_one_another() {
    let mut robot = row(hinges());
    assert_eq!(nested(&robot), 3);
    robot.links.push(link("free", Held::Free(at(4.0))));
    assert_eq!(nested(&robot), 3);
    // The second body of a loop is in the last link.
    robot.loops = vec![(1, hold(Some(2), 5.0, vec![freedom("closing")]))];
    assert_eq!(nested(&robot), 4);
}

#[test]
fn no_body_is_lighter_than_a_simulator_takes() {
    let text = write(&row(hinges()));
    let model = roxmltree::Document::parse(&text).unwrap();
    let mut nodes = model.descendants();
    let compiler = nodes.find(|node| node.has_tag_name("compiler")).unwrap();
    for bound in ["boundmass", "boundinertia"] {
        assert!(numbers(compiler, bound)[0] > 1e-15, "{bound}");
    }
}

/// Builds a serial chain of `n` links spaced by `0.1 m` along `+Z`, joined by
/// revolute joints `j0..j{n-2}` about `+Y` (matching Issue #6398).
fn serial_chain(n: usize) -> Robot {
    let step = Pose {
        position: [0.0, 0.0, 0.1],
        ..Pose::default()
    };
    let mut links = Vec::with_capacity(n);
    links.push(Link {
        name: "l0".to_owned(),
        held: Held::Free(Pose::default()),
        inertial: Inertial {
            mass: 1.0,
            center: Pose::default(),
            moments: [1.0, 1.0, 1.0],
        },
        shapes: Vec::new(),
    });
    for i in 1..n {
        let jname = format!("j{}", i - 1);
        let freedom = Freedom {
            name: jname.clone(),
            motion: Motion::Turn,
            axis: [0.0, 1.0, 0.0],
            limits: [Some(-1.0), Some(1.0)],
            at: 0.0,
            point: [0.0; 3],
            along: [0.0, 1.0, 0.0],
            drives: Vec::new(),
        };
        links.push(Link {
            name: format!("l{i}"),
            held: Held::By(Hold {
                parent: Some(i - 1),
                place: step,
                joint: Joint {
                    name: jname,
                    frames: [step, Pose::default()],
                    freedoms: vec![freedom],
                },
            }),
            inertial: Inertial {
                mass: 1.0,
                center: Pose::default(),
                moments: [1.0, 1.0, 1.0],
            },
            shapes: Vec::new(),
        });
    }
    Robot {
        name: "chain".to_owned(),
        links,
        gravity: 9.81,
        ..Robot::default()
    }
}

/// Computes the maximum `<body>` element nesting depth under `<worldbody>`
/// iteratively (1 for a direct child of `<worldbody>`).
fn max_body_depth(model: &roxmltree::Document<'_>) -> usize {
    let worldbody = model
        .descendants()
        .find(|node| node.has_tag_name("worldbody"))
        .expect("missing worldbody");
    let mut stack: Vec<(roxmltree::Node<'_, '_>, usize)> = worldbody
        .children()
        .filter(|node| node.has_tag_name("body"))
        .map(|node| (node, 1))
        .collect();
    let mut max_depth = 0;
    while let Some((node, depth)) = stack.pop() {
        max_depth = max_depth.max(depth);
        for child in node.children().filter(|n| n.has_tag_name("body")) {
            stack.push((child, depth + 1));
        }
    }
    max_depth
}

/// Composes world poses of all `<body>` elements in an MJCF document iteratively.
fn body_world_poses(model: &roxmltree::Document<'_>) -> BTreeMap<String, Pose> {
    let parse_pose = |node: roxmltree::Node<'_, '_>| -> Pose {
        let mut pose = Pose::default();
        let pos = numbers(node, "pos");
        if pos.len() == 3 {
            pose.position = [pos[0], pos[1], pos[2]];
        }
        let quat = numbers(node, "quat");
        if quat.len() == 4 {
            pose.rotation = [quat[0], quat[1], quat[2], quat[3]];
        }
        pose
    };
    let worldbody = model
        .descendants()
        .find(|node| node.has_tag_name("worldbody"))
        .expect("missing worldbody");
    let mut poses = BTreeMap::new();
    let mut stack: Vec<(roxmltree::Node<'_, '_>, Pose)> = worldbody
        .children()
        .filter(|node| node.has_tag_name("body"))
        .map(|node| (node, Pose::default()))
        .collect();
    while let Some((node, parent_world)) = stack.pop() {
        let local = parse_pose(node);
        let world = super::normalize_pose(parent_world.then(&local));
        if let Some(name) = node.attribute("name") {
            poses.insert(name.to_owned(), world);
        }
        for child in node.children().filter(|n| n.has_tag_name("body")) {
            stack.push((child, world));
        }
    }
    poses
}

fn assert_pose_near(actual: Pose, expected: Pose, tol: f64, label: &str) {
    for axis in 0..3 {
        assert!(
            (actual.position[axis] - expected.position[axis]).abs() < tol,
            "{label}: pos[{axis}] actual={} expected={}",
            actual.position[axis],
            expected.position[axis]
        );
    }
    let dot: f64 = actual
        .rotation
        .iter()
        .zip(expected.rotation.iter())
        .map(|(a, b)| a * b)
        .sum();
    assert!(
        (1.0 - dot.abs()) < tol,
        "{label}: quat actual={:?} expected={:?}",
        actual.rotation,
        expected.rotation
    );
}

#[test]
fn chains_within_limit_are_not_cut() {
    for n in [480, MOST_NESTED] {
        let robot = serial_chain(n);
        assert_eq!(nested(&robot), n);
        let text = write(&robot);
        let model = roxmltree::Document::parse(&text).unwrap();
        assert_eq!(max_body_depth(&model), n);
        assert!(
            !model.descendants().any(|node| node.has_tag_name("weld")),
            "no cut weld expected for {n}-link chain"
        );
        let poses = body_world_poses(&model);
        let end = poses[&format!("l{}", n - 1)];
        assert_pose_near(
            end,
            Pose {
                position: [0.0, 0.0, f64::from(u32::try_from(n - 1).unwrap()) * 0.1],
                ..Pose::default()
            },
            1e-9,
            &format!("end of {n}-link chain"),
        );
    }
}

#[test]
fn chain_of_520_links_cuts_once_and_preserves_world_poses_and_mass() {
    let robot = serial_chain(520);
    assert_eq!(nested(&robot), 520);
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(
        max_body_depth(&model) <= MOST_NESTED,
        "depth {} exceeds {MOST_NESTED}",
        max_body_depth(&model)
    );

    let welds: Vec<_> = model
        .descendants()
        .filter(|node| node.has_tag_name("weld"))
        .collect();
    assert_eq!(welds.len(), 1);
    assert_eq!(welds[0].attribute("body1"), Some("l495:j494"));
    assert_eq!(welds[0].attribute("body2"), Some("l495"));
    assert_stiff(welds[0]);

    // Cut link sits directly under <worldbody> with a <freejoint>.
    let cut_body = find(&model, "body", "name", "l495");
    assert_eq!(cut_body.parent().unwrap().tag_name().name(), "worldbody");
    let free = find(&model, "freejoint", "name", "l495:free");
    assert_eq!(free.parent().unwrap().attribute("name"), Some("l495"));

    // Shadow body sits on l494 carrying j494 and half of l495's mass/inertia.
    let shadow = find(&model, "body", "name", "l495:j494");
    assert_eq!(shadow.parent().unwrap().attribute("name"), Some("l494"));
    let cut_joint = find(&model, "joint", "name", "j494");
    assert_eq!(
        cut_joint.parent().unwrap().attribute("name"),
        Some("l495:j494")
    );

    let mut total_mass = 0.0;
    for name in ["l495", "l495:j494"] {
        let body = find(&model, "body", "name", name);
        let inertial = body
            .children()
            .find(|node| node.has_tag_name("inertial"))
            .unwrap();
        assert_eq!(numbers(inertial, "mass"), [0.5]);
        assert_eq!(numbers(inertial, "diaginertia"), [0.5, 0.5, 0.5]);
        total_mass += numbers(inertial, "mass")[0];
    }
    assert_eq!(total_mass, 1.0);

    // Every joint j0..j518 exists once.
    let joint_count = model
        .descendants()
        .filter(|node| node.has_tag_name("joint"))
        .count();
    assert_eq!(joint_count, 519);

    // All world poses match the uncut chain, including shadow/cut coincidence and l519.
    let poses = body_world_poses(&model);
    assert_pose_near(poses["l495:j494"], poses["l495"], 1e-12, "cut coincidence");
    for i in [0_u32, 494, 495, 496, 519] {
        assert_pose_near(
            poses[&format!("l{i}")],
            Pose {
                position: [0.0, 0.0, f64::from(i) * 0.1],
                ..Pose::default()
            },
            1e-9,
            &format!("l{i}"),
        );
    }
}

#[test]
fn chain_of_1050_links_with_3d_rotations_cuts_twice_and_matches_exact_poses() {
    let mut robot = serial_chain(1050);
    // Give each link a non-trivial 3D step + rotation to exercise world-pose accumulation.
    let half = 0.01_f64;
    let step = Pose {
        position: [0.03, -0.02, 0.1],
        rotation: [half.cos(), 0.0, half.sin(), 0.0],
    };
    let mut expected = vec![Pose::default()];
    for i in 1..robot.links.len() {
        if let Held::By(ref mut hold) = robot.links[i].held {
            hold.place = step;
        }
        expected.push(super::normalize_pose(expected[i - 1].then(&step)));
    }

    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(
        max_body_depth(&model) <= MOST_NESTED,
        "depth {} exceeds {MOST_NESTED}",
        max_body_depth(&model)
    );

    let welds: Vec<_> = model
        .descendants()
        .filter(|node| node.has_tag_name("weld"))
        .map(|node| {
            assert_stiff(node);
            (
                node.attribute("body1").unwrap().to_owned(),
                node.attribute("body2").unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        welds,
        vec![
            ("l495:j494".to_owned(), "l495".to_owned()),
            ("l990:j989".to_owned(), "l990".to_owned()),
        ]
    );

    let poses = body_world_poses(&model);
    for (i, &want) in expected.iter().enumerate() {
        assert_pose_near(poses[&format!("l{i}")], want, 1e-9, &format!("l{i}"));
    }
    assert_pose_near(poses["l495:j494"], expected[495], 1e-9, "shadow 1");
    assert_pose_near(poses["l990:j989"], expected[990], 1e-9, "shadow 2");
}

#[test]
fn rigid_joint_at_cut_boundary_welds_directly_without_shadow_body() {
    // Case 1: Rigid hold at link 495 (parent 494 at depth 495, child 496 moving).
    // Link 495 must be cut because it hosts moving child 496, but being rigid it
    // needs no shadow body and keeps its full mass.
    let mut robot = serial_chain(505);
    if let Held::By(ref mut hold) = robot.links[495].held {
        hold.joint.freedoms.clear();
    }
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(max_body_depth(&model) <= MOST_NESTED);
    let weld = find(&model, "weld", "body2", "l495");
    assert_eq!(weld.attribute("body1"), Some("l494"));
    assert_stiff(weld);
    assert!(
        !model
            .descendants()
            .any(|node| node.has_tag_name("body") && node.attribute("name") == Some("l495:j494")),
        "rigid cut must not create a shadow body"
    );
    let cut_body = find(&model, "body", "name", "l495");
    assert_eq!(cut_body.parent().unwrap().tag_name().name(), "worldbody");
    assert!(cut_body.children().any(|n| n.has_tag_name("freejoint")));
    let inertial = cut_body
        .children()
        .find(|n| n.has_tag_name("inertial"))
        .unwrap();
    assert_eq!(numbers(inertial, "mass"), [1.0]);
    let poses = body_world_poses(&model);
    assert_pose_near(
        poses["l504"],
        Pose {
            position: [0.0, 0.0, 50.4],
            ..Pose::default()
        },
        1e-9,
        "rigid cut case 1 end",
    );

    // Case 2: Rigid hold at link 496 (parent 495 stays at depth 496 with no child bodies).
    let mut robot = serial_chain(505);
    if let Held::By(ref mut hold) = robot.links[496].held {
        hold.joint.freedoms.clear();
    }
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert_eq!(max_body_depth(&model), MOST_NESTED);
    let weld = find(&model, "weld", "body2", "l496");
    assert_eq!(weld.attribute("body1"), Some("l495"));
    assert_stiff(weld);
    let cut_body = find(&model, "body", "name", "l496");
    assert_eq!(cut_body.parent().unwrap().tag_name().name(), "worldbody");
    assert!(cut_body.children().any(|n| n.has_tag_name("freejoint")));
    let poses = body_world_poses(&model);
    assert_pose_near(
        poses["l504"],
        Pose {
            position: [0.0, 0.0, 50.4],
            ..Pose::default()
        },
        1e-9,
        "rigid cut case 2 end",
    );
}

#[test]
fn cut_joint_preserves_actuators_keyframes_and_follower_couplings() {
    let mut robot = serial_chain(510);
    if let Held::By(ref mut hold) = robot.links[495].held {
        hold.joint.freedoms[0].drives.push(Drive {
            position: 0.25,
            velocity: 0.0,
            stiffness: 10.0,
            damping: 1.0,
            limit: Some(5.0),
        });
    }
    robot.followers.push(Follower {
        follower: (On::Link(496), 0),
        leader: (On::Link(495), 0),
        rate: 2.0,
        offset: 0.1,
    });
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(max_body_depth(&model) <= MOST_NESTED);

    // Cut joint lives on the shadow body and is referenced by both actuator and equality/joint.
    let shadow_joint = find(&model, "joint", "name", "j494");
    assert_eq!(
        shadow_joint.parent().unwrap().attribute("name"),
        Some("l495:j494")
    );
    let actuator = find(&model, "general", "joint", "j494");
    assert_eq!(numbers(actuator, "gainprm"), [10.0]);
    let key = find(&model, "key", "name", "initial");
    assert_eq!(numbers(key, "ctrl"), [0.25]);
    assert_eq!(key.attribute("qpos"), None);

    let coupling = model
        .descendants()
        .find(|node| node.has_tag_name("joint") && node.has_attribute("polycoef"))
        .expect("missing coupling");
    assert_eq!(coupling.attribute("joint1"), Some("j495"));
    assert_eq!(coupling.attribute("joint2"), Some("j494"));
    assert_stiff(coupling);
}

#[test]
fn deep_chain_with_closing_loops_respects_depth_and_mass_sharing() {
    // Case 1: 496-link chain whose last link hosts a moving loop shadow body
    // (uncut depth 497 -> must cut l495 so the loop shadow sits inside l495 at depth 2).
    let mut robot = serial_chain(MOST_NESTED);
    robot.loops.push((
        0,
        Hold {
            parent: Some(MOST_NESTED - 1),
            place: Pose::default(),
            joint: Joint {
                name: "closing".to_owned(),
                frames: [Pose::default(), Pose::default()],
                freedoms: vec![freedom("closing")],
            },
        },
    ));
    assert_eq!(nested(&robot), MOST_NESTED + 1);
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(
        max_body_depth(&model) <= MOST_NESTED,
        "depth {} exceeds {MOST_NESTED}",
        max_body_depth(&model)
    );
    let loop_shadow = find(&model, "body", "name", "l0:closing");
    assert_eq!(
        loop_shadow.parent().unwrap().attribute("name"),
        Some("l495")
    );

    // Case 2: 520-link chain where the cut link l495 also has a moving closing loop
    // targeting it (3 bodies share l495's mass equally) plus a loop at the far end l519.
    let mut robot = serial_chain(520);
    robot.loops.push((
        495,
        Hold {
            parent: Some(519),
            place: Pose::default(),
            joint: Joint {
                name: "end_loop".to_owned(),
                frames: [Pose::default(), Pose::default()],
                freedoms: vec![freedom("end_loop")],
            },
        },
    ));
    let text = write(&robot);
    let model = roxmltree::Document::parse(&text).unwrap();
    assert!(max_body_depth(&model) <= MOST_NESTED);

    let mut mass_sum = 0.0;
    for name in ["l495", "l495:j494", "l495:end_loop"] {
        let body = find(&model, "body", "name", name);
        let inertial = body
            .children()
            .find(|n| n.has_tag_name("inertial"))
            .unwrap();
        let m = numbers(inertial, "mass")[0];
        assert!((m - 1.0 / 3.0).abs() < 1e-12, "{name} mass {m}");
        mass_sum += m;
    }
    assert!((mass_sum - 1.0).abs() < 1e-12);

    let welds: Vec<_> = model
        .descendants()
        .filter(|node| node.has_tag_name("weld"))
        .map(|node| {
            assert_stiff(node);
            (
                node.attribute("body1").unwrap().to_owned(),
                node.attribute("body2").unwrap().to_owned(),
            )
        })
        .collect();
    assert!(welds.contains(&("l495:j494".to_owned(), "l495".to_owned())));
    assert!(welds.contains(&("l495:end_loop".to_owned(), "l495".to_owned())));
}
