// SPDX-License-Identifier: Apache-2.0
use cadmpeg_mechanism::robot::{
    Contact, Drive, Follower, Form, Freedom, Held, Hold, Inertial, Joint, Link, Mesh, Motion, On,
    Pose, Robot, Shape,
};

use super::{nested, write};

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
