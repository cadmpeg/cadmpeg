// SPDX-License-Identifier: Apache-2.0
//! The MJCF writer.
//!
//! A model is one file: its meshes are in the text. Each link is a `body` in
//! the body that holds it. `MuJoCo` holds the joints of a tree exactly, and
//! has no joint that closes a loop: there, a second body with a share of the
//! mass is on that joint, and a weld holds it on the link. Chains deeper than
//! `MuJoCo`'s 496-body nesting limit are cut the same way into separate trees
//! under `worldbody` joined by stiff welds.
//!
//! The coordinates of the joints are those of the document, so that limits and
//! targets keep their values. A drive is an actuator, whose control is the
//! position that it holds, or the speed where it has no stiffness. The
//! keyframe `initial` has the controls of the document.

use std::borrow::Cow;
use std::fmt::Write as _;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ArenaCoverage, ExportBody, NativeDispositions};
use cadmpeg_ir::CadIr;
use cadmpeg_mechanism::robot::{
    Drive, Follower, Form, Freedom, Held, Hold, Inertial, Link, Motion, Pose, Robot, Shape,
    COVERAGE,
};

use crate::loss::MjcfLossCode;

/// A limit that no coordinate reaches: a range has two bounds.
const UNREACHED: f64 = 1e9;

/// The least count of vertices of a mesh.
const LEAST_VERTICES: usize = 4;

/// The least mass and inertia of a body: `MuJoCo` refuses one that is not above
/// 1e-15.
const LEAST_INERTIA: &str = "0.00000000000001";

/// The most bodies in one another that `MuJoCo` reads.
const MOST_NESTED: usize = 496;

/// The stiffest form of a relation. `MuJoCo` sizes a relation by the masses of
/// the bodies that it joins, not by the load that they carry: with its default,
/// a light link lets go of a heavy load. The time constant is two steps of the
/// simulation, the least that `MuJoCo` takes, and 0.9999 its greatest share.
const STIFF: &str = "solref=\"0.004 1\" solimp=\"0.9999 0.9999 0.001\"";

/// The group of the shapes that the viewer of `MuJoCo` does not show.
const HIDDEN: u8 = 3;

pub(crate) fn plan(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<ExportBody, CodecError> {
    let (robot, mut losses) = Robot::of(ctx, ir)?;
    let layout = Layout::of(&robot);
    if !layout.cuts.is_empty() {
        let cuts = layout.cuts.len();
        let nested = layout.uncut_nested;
        losses.push(MjcfLossCode::ModelTooDeep.note(format!(
            "MuJoCo reads at most {MOST_NESTED} nested bodies and this chain has {nested}; \
             inserted {cuts} stiff weld cut(s) to stay within {MOST_NESTED} bodies \
             (welds are slightly soft; use URDF for an uncut tree without welds)"
        )));
    }
    let mut body = ExportBody::synthesized(
        write_with(&robot, &layout).into_bytes(),
        ir,
        ArenaCoverage::Declared(COVERAGE),
        NativeDispositions::dropped("which the MJCF writer does not write"),
    );
    body.losses = losses;
    Ok(body)
}

/// How a [`Robot`] is laid out in XML so no `<body>` nests beyond [`MOST_NESTED`].
struct Layout {
    /// Maximum `<body>` nesting depth if no chain were cut.
    uncut_nested: usize,
    /// `cut[i]` is `true` when link `i` is detached to `<worldbody>` with a
    /// `<freejoint>` and held to its parent by a stiff `<equality><weld>`.
    cut: Vec<bool>,
    /// Indices of cut links, in link order.
    cuts: Vec<usize>,
    /// Composed world pose of every link (populated only when `cuts` is non-empty).
    world: Vec<Pose>,
}

impl Layout {
    fn of(robot: &Robot) -> Self {
        let count = robot.links.len();
        let uncut_nested = nested(robot);

        // Any parent hosting a moving child link or a moving loop shadow body
        // needs room for at least one child `<body>`, so it cannot sit at depth
        // `MOST_NESTED`.
        let mut needs_child_body: Vec<bool> = robot.links.iter().map(|_| false).collect();
        for link in &robot.links {
            if let Held::By(hold) = &link.held {
                if !hold.joint.freedoms.is_empty() {
                    if let Some(parent) = hold.parent {
                        needs_child_body[parent] = true;
                    }
                }
            }
        }
        for (_, hold) in &robot.loops {
            if !hold.joint.freedoms.is_empty() {
                if let Some(parent) = hold.parent {
                    needs_child_body[parent] = true;
                }
            }
        }

        let mut depths: Vec<usize> = Vec::with_capacity(count);
        let mut cut: Vec<bool> = robot.links.iter().map(|_| false).collect();
        let mut cuts = Vec::new();
        for (index, link) in robot.links.iter().enumerate() {
            let max_depth = if needs_child_body[index] {
                MOST_NESTED - 1
            } else {
                MOST_NESTED
            };
            let depth = match &link.held {
                Held::Free(_) => 1,
                Held::By(hold) => {
                    let natural = within(&depths, hold);
                    if natural > max_depth {
                        cut[index] = true;
                        cuts.push(index);
                        1
                    } else {
                        natural
                    }
                }
            };
            depths.push(depth);
        }
        debug_assert_eq!(!cuts.is_empty(), uncut_nested > MOST_NESTED);

        let mut world: Vec<Pose> = Vec::new();
        if !cuts.is_empty() {
            world.reserve(count);
            for link in &robot.links {
                let pose = match &link.held {
                    Held::Free(place) => normalize_pose(*place),
                    Held::By(hold) => match hold.parent {
                        None => normalize_pose(hold.place),
                        Some(parent) => normalize_pose(world[parent].then(&hold.place)),
                    },
                };
                world.push(pose);
            }
        }

        Self {
            uncut_nested,
            cut,
            cuts,
            world,
        }
    }
}

/// Keeps accumulated world-pose quaternions unit-length and canonical (`w >= 0`,
/// no `-0.0`) across deep chains.
fn normalize_pose(pose: Pose) -> Pose {
    let clean = |v: f64| if v == 0.0 { 0.0 } else { v };
    let rotation = crate::math::quat_normalize(pose.rotation)
        .unwrap_or_else(|| Pose::default().rotation)
        .map(clean);
    let position = pose.position.map(clean);
    Pose { position, rotation }
}

/// The most bodies in one another.
fn nested(robot: &Robot) -> usize {
    let mut depths: Vec<usize> = Vec::with_capacity(robot.links.len());
    for link in &robot.links {
        let depth = match &link.held {
            Held::By(hold) => within(&depths, hold),
            Held::Free(_) => 1,
        };
        depths.push(depth);
    }
    let loops = robot
        .loops
        .iter()
        .filter(|(_, hold)| !hold.joint.freedoms.is_empty())
        .map(|(_, hold)| within(&depths, hold));
    depths.iter().copied().chain(loops).max().unwrap_or(0)
}

/// The depth of a body that `hold` holds in links of `depths`.
fn within(depths: &[usize], hold: &Hold) -> usize {
    hold.parent.map_or(0, |parent| depths[parent]) + 1
}

/// Adds formatted text; writing to a `String` does not fail.
macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        if write!($out, $($arg)*).is_err() {
            debug_assert!(false, "a string takes text");
        }
    };
}

/// The numbers separated by blanks.
fn list<T: std::fmt::Display>(values: impl IntoIterator<Item = T>) -> String {
    let mut out = String::new();
    for (index, value) in values.into_iter().enumerate() {
        put!(out, "{}{value}", if index == 0 { "" } else { " " });
    }
    out
}

/// What is written of one body.
enum Step<'r> {
    Open {
        name: Cow<'r, str>,
        link: &'r Link,
        /// What holds the body; `None` is nothing.
        hold: Option<&'r Hold>,
        place: Pose,
        /// The share of the mass of the link.
        share: f64,
        /// The bodies that this one holds, if it is the link itself.
        index: Option<usize>,
    },
    Close,
}

#[cfg(test)]
fn write(robot: &Robot) -> String {
    write_with(robot, &Layout::of(robot))
}

fn write_with(robot: &Robot, layout: &Layout) -> String {
    let mut out = String::new();
    put!(out, "<mujoco model=\"{}\">\n", robot.name);
    put!(
        out,
        "  <compiler angle=\"radian\" balanceinertia=\"true\" boundmass=\"{LEAST_INERTIA}\" boundinertia=\"{LEAST_INERTIA}\"/>\n"
    );
    // The default integrator is not stable with a stiff drive.
    put!(
        out,
        "  <option gravity=\"0 0 {}\" integrator=\"implicitfast\"/>\n",
        0.0 - robot.gravity
    );
    assets(robot, &mut out);
    bodies(robot, layout, &mut out);
    excludes(robot, &mut out);
    equalities(robot, layout, &mut out);
    drives(robot, &mut out);
    out.push_str("</mujoco>\n");
    out
}

fn assets(robot: &Robot, out: &mut String) {
    if robot.meshes.is_empty() {
        return;
    }
    out.push_str("  <asset>\n");
    for mesh in &robot.meshes {
        // A mesh of a surface has no volume, and each body states its mass.
        put!(out, "    <mesh name=\"{}\" inertia=\"shell\"", mesh.name);
        let last = mesh.vertices.last().into_iter().cycle();
        let count = mesh.vertices.len().max(LEAST_VERTICES);
        let vertices = mesh.vertices.iter().chain(last).take(count).flatten();
        put!(out, " vertex=\"{}\"", list(vertices));
        put!(
            out,
            " face=\"{}\"/>\n",
            list(mesh.triangles.iter().flatten())
        );
    }
    out.push_str("  </asset>\n");
}

/// The name of the second body of a link on the joint of `hold`. The names of
/// links have no colon.
fn second(link: &Link, hold: &Hold) -> String {
    format!("{}:{}", link.name, hold.joint.name)
}

fn bodies(robot: &Robot, layout: &Layout, out: &mut String) {
    let count = robot.links.len();
    let mut within: Vec<Vec<Step<'_>>> = std::iter::repeat_with(Vec::new).take(count + 1).collect();
    let mut shares: Vec<f64> = robot.links.iter().map(|_| 1.0).collect();
    // A loop without a motion needs no second body.
    let split = || {
        robot
            .loops
            .iter()
            .filter(|(_, hold)| !hold.joint.freedoms.is_empty())
    };
    for (link, _) in split() {
        shares[*link] += 1.0;
    }
    // A cut link with a moving joint also places a second body on its parent to
    // host its joint freedoms, sharing the link's mass.
    let cut_shadows = || {
        layout
            .cuts
            .iter()
            .filter_map(|&index| match &robot.links[index].held {
                Held::By(hold) if !hold.joint.freedoms.is_empty() => Some((index, hold)),
                _ => None,
            })
    };
    for (link, _) in cut_shadows() {
        shares[link] += 1.0;
    }
    for (index, link) in robot.links.iter().enumerate() {
        let (holder, hold, place) = if layout.cut[index] {
            (count, None, layout.world[index])
        } else {
            let (hold, place) = match &link.held {
                Held::Free(place) => (None, *place),
                Held::By(hold) => (Some(hold), hold.place),
            };
            let holder = hold.and_then(|hold| hold.parent).unwrap_or(count);
            (holder, hold, place)
        };
        within[holder].push(Step::Open {
            name: Cow::Borrowed(&link.name),
            link,
            hold,
            place,
            share: 1.0 / shares[index],
            index: Some(index),
        });
    }
    for (index, hold) in cut_shadows() {
        let link = &robot.links[index];
        within[hold.parent.unwrap_or(count)].push(Step::Open {
            name: Cow::Owned(second(link, hold)),
            link,
            hold: Some(hold),
            place: hold.place,
            share: 1.0 / shares[index],
            index: None,
        });
    }
    for (index, hold) in split() {
        let link = &robot.links[*index];
        within[hold.parent.unwrap_or(count)].push(Step::Open {
            name: Cow::Owned(second(link, hold)),
            link,
            hold: Some(hold),
            place: hold.place,
            share: 1.0 / shares[*index],
            index: None,
        });
    }
    out.push_str("  <worldbody>\n");
    for shape in &robot.fixed {
        geom(robot, shape, "    ", out);
    }
    let mut steps = std::mem::take(&mut within[count]);
    steps.reverse();
    let mut indent = "    ".to_owned();
    while let Some(step) = steps.pop() {
        let Step::Open {
            name,
            link,
            hold,
            place,
            share,
            index,
        } = step
        else {
            indent.truncate(indent.len() - 2);
            put!(out, "{indent}</body>\n");
            continue;
        };
        put!(out, "{indent}<body name=\"{name}\"{}>\n", placed(&place));
        indent.push_str("  ");
        match hold {
            None => put!(out, "{indent}<freejoint name=\"{name}:free\"/>\n"),
            Some(hold) => {
                for freedom in &hold.joint.freedoms {
                    joint(freedom, &indent, out);
                }
            }
        }
        inertial(&link.inertial, share, &indent, out);
        steps.push(Step::Close);
        if let Some(index) = index {
            for shape in &link.shapes {
                geom(robot, shape, &indent, out);
            }
            steps.extend(std::mem::take(&mut within[index]).into_iter().rev());
        }
    }
    out.push_str("  </worldbody>\n");
}

fn placed(place: &Pose) -> String {
    let mut out = String::new();
    if place.position != Pose::default().position {
        put!(out, " pos=\"{}\"", list(place.position));
    }
    if place.rotation != Pose::default().rotation {
        put!(out, " quat=\"{}\"", list(place.rotation));
    }
    out
}

fn joint(freedom: &Freedom, indent: &str, out: &mut String) {
    let kind = match freedom.motion {
        Motion::Turn => "hinge",
        Motion::Slide => "slide",
        Motion::Ball => "ball",
    };
    put!(
        out,
        "{indent}<joint name=\"{}\" type=\"{kind}\"",
        freedom.name
    );
    if freedom.motion != Motion::Slide {
        put!(out, " pos=\"{}\"", list(freedom.point));
    }
    if freedom.motion != Motion::Ball {
        put!(out, " axis=\"{}\"", list(freedom.along));
        if freedom.at != 0.0 {
            put!(out, " ref=\"{}\"", freedom.at);
        }
        if let Some([least, most]) = freedom.range(UNREACHED) {
            put!(out, " range=\"{least} {most}\"");
        }
    }
    out.push_str("/>\n");
}

fn inertial(inertial: &Inertial, share: f64, indent: &str, out: &mut String) {
    let place = &inertial.center;
    put!(out, "{indent}<inertial pos=\"{}\"", list(place.position));
    if place.rotation != Pose::default().rotation {
        put!(out, " quat=\"{}\"", list(place.rotation));
    }
    let moments = inertial.moments.map(|moment| moment * share);
    put!(
        out,
        " mass=\"{}\" diaginertia=\"{}\"/>\n",
        inertial.mass * share,
        list(moments)
    );
}

fn geom(robot: &Robot, shape: &Shape, indent: &str, out: &mut String) {
    put!(out, "{indent}<geom");
    match shape.form {
        Form::Mesh(mesh) => put!(out, " type=\"mesh\" mesh=\"{}\"", robot.meshes[mesh].name),
        Form::Ball(radius) => put!(out, " type=\"sphere\" size=\"{radius}\""),
        Form::Cuboid(size) => {
            put!(
                out,
                " type=\"box\" size=\"{}\"",
                list(size.map(|side| side / 2.0))
            );
        }
        Form::Capsule { radius, length } => {
            put!(out, " type=\"capsule\" size=\"{radius} {}\"", length / 2.0);
        }
    }
    out.push_str(&placed(&shape.place));
    if let Some(color) = shape.color {
        put!(out, " rgba=\"{}\"", list(color));
    }
    if !shape.shown {
        put!(out, " group=\"{HIDDEN}\"");
    }
    match shape.contact {
        None => out.push_str(" contype=\"0\" conaffinity=\"0\""),
        Some(contact) => {
            if let Some(friction) = contact.friction {
                put!(out, " friction=\"{friction}\"");
            }
        }
    }
    out.push_str("/>\n");
}

/// Parts that a joint connects do not touch: the hull of a bearing has no hole
/// for its shaft. `MuJoCo` leaves these contacts out where no side is fixed.
fn excludes(robot: &Robot, out: &mut String) {
    let trees = robot.links.iter().enumerate();
    let trees = trees.filter_map(|(link, held)| match &held.held {
        Held::By(hold) => Some((link, hold)),
        Held::Free(_) => None,
    });
    let loops = robot.loops.iter().map(|(link, hold)| (*link, hold));
    let mut pairs: Vec<_> = trees
        .chain(loops)
        .map(|(link, hold)| (hold.parent, link))
        .collect();
    pairs.sort_unstable();
    pairs.dedup();
    if pairs.is_empty() {
        return;
    }
    out.push_str("  <contact>\n");
    for (parent, link) in pairs {
        let parent = parent.map_or("world", |parent| robot.links[parent].name.as_str());
        let link = &robot.links[link].name;
        put!(out, "    <exclude body1=\"{parent}\" body2=\"{link}\"/>\n");
    }
    out.push_str("  </contact>\n");
}

fn equalities(robot: &Robot, layout: &Layout, out: &mut String) {
    if robot.loops.is_empty() && layout.cuts.is_empty() && robot.followers.is_empty() {
        return;
    }
    out.push_str("  <equality>\n");
    let loop_holds = robot.loops.iter().map(|(link, hold)| (*link, hold));
    let cut_holds = layout
        .cuts
        .iter()
        .filter_map(|&index| match &robot.links[index].held {
            Held::By(hold) => Some((index, hold)),
            Held::Free(_) => None,
        });
    for (link, hold) in loop_holds.chain(cut_holds) {
        let link = &robot.links[link];
        let other = if hold.joint.freedoms.is_empty() {
            let parent = hold.parent.map(|parent| robot.links[parent].name.as_str());
            parent.unwrap_or("world").to_owned()
        } else {
            second(link, hold)
        };
        put!(
            out,
            "    <weld body1=\"{other}\" body2=\"{}\" {STIFF}/>\n",
            link.name
        );
    }
    for Follower {
        follower,
        leader,
        rate,
        offset,
    } in &robot.followers
    {
        let (Some(follower), Some(leader)) = (robot.freedom(*follower), robot.freedom(*leader))
        else {
            continue;
        };
        // `MuJoCo` relates the travels from the coordinates of the document.
        let mut rest = offset + rate * leader.at - follower.at;
        let mut rate = *rate;
        let mut sides = [follower, leader];
        // It gives a relation the stiffness of one with a rate of 1, so that a
        // small rate leaves it soft.
        if rate != 0.0 && rate.abs() < 1.0 {
            rest = 0.0 - rest / rate;
            rate = 1.0 / rate;
            sides.reverse();
        }
        let [first, second] = sides.map(|side| &side.name);
        put!(
            out,
            "    <joint joint1=\"{first}\" joint2=\"{second}\" polycoef=\"{rest} {rate} 0 0 0\" {STIFF}/>\n"
        );
    }
    out.push_str("  </equality>\n");
}

fn drives(robot: &Robot, out: &mut String) {
    let trees = robot.links.iter().filter_map(|link| match &link.held {
        Held::By(hold) => Some(hold),
        Held::Free(_) => None,
    });
    let holds = trees.chain(robot.loops.iter().map(|(_, hold)| hold));
    let freedoms = holds.flat_map(|hold| &hold.joint.freedoms);
    let driven = freedoms.flat_map(|freedom| {
        let drives = freedom.drives.iter().enumerate();
        drives.map(move |(index, drive)| (freedom, index, drive))
    });
    let mut controls = Vec::new();
    let mut actuators = String::new();
    for (freedom, index, drive) in driven {
        let Drive {
            position,
            velocity,
            stiffness,
            damping,
            limit,
        } = *drive;
        let (gain, control, rest) = if stiffness > 0.0 {
            (stiffness, position, damping * velocity)
        } else {
            (damping, velocity, 0.0)
        };
        put!(actuators, "    <general name=\"{}", freedom.name);
        if index > 0 {
            put!(actuators, ":{index}");
        }
        put!(
            actuators,
            "\" joint=\"{}\" gainprm=\"{gain}\" biastype=\"affine\" biasprm=\"{rest} {} {}\"",
            freedom.name,
            0.0 - stiffness,
            0.0 - damping
        );
        if let Some(limit) = limit {
            put!(actuators, " forcerange=\"-{limit} {limit}\"");
        }
        actuators.push_str("/>\n");
        controls.push(control);
    }
    if controls.is_empty() {
        return;
    }
    put!(out, "  <actuator>\n{actuators}  </actuator>\n");
    put!(
        out,
        "  <keyframe>\n    <key name=\"initial\" ctrl=\"{}\"/>\n  </keyframe>\n",
        list(controls)
    );
}

#[cfg(test)]
mod tests;
