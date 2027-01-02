// SPDX-License-Identifier: Apache-2.0
//! The URDF writer.
//!
//! A model is a text file and one STL file for each mesh. URDF states a link
//! in the frame of the joint that holds it, so that each link has the second
//! frame of its joint for its own. A joint has one freedom: links with a small
//! share of the mass are between the freedoms of a joint that has more.
//!
//! One tree that nothing holds has its base for the root link, in the
//! coordinates of the world. Any other model has a root link `world`.

mod hull;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::xml::{has_no_form, push_xml, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ArenaCoverage, Companion, ExportBody, NativeDispositions};
use cadmpeg_ir::math::array;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_mechanism::robot::{
    At, Drive, Follower, Form, Freedom, Held, Hold, Inertial, Mesh, Motion, Names, On, Pose, Robot,
    Shape, COVERAGE,
};

use self::hull::{convex_hull_within, MAX_STL_TRIANGLES};
use crate::loss::UrdfLossCode;

/// A limit, a force, or a speed that no joint reaches: URDF needs a value.
const UNREACHED: f64 = 1e6;

/// The share of the mass of a link that a link between two freedoms has.
const BETWEEN: f64 = 1e-3;

/// The largest rounding of a coordinate that is zero.
const AT_ZERO: f64 = 1e-6;

/// The gravity that a reader of URDF assumes, and the most by which a rounded
/// one differs from it, in metres per second squared.
const GRAVITY: (f64, f64) = (9.81, 0.01);

/// The most bytes of a name in the name of a file or a folder, of which a file
/// system takes 255.
const NAME_BYTES: usize = 200;

/// The least mass and the least moment of inertia. `MuJoCo` refuses less than
/// 1e-14, also where a rounding makes it less.
const LEAST: f64 = 1e-13;

const WORLD: &str = "world";

pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    stem: Option<&str>,
) -> Result<ExportBody, CodecError> {
    let (robot, mut losses) = Robot::of(ctx, ir)?;
    let meshes = plan_meshes(&robot, stem);
    let mut writer = Writer::new(&robot, &meshes);
    writer.write();
    losses.extend(writer.losses());
    let mut body = ExportBody::synthesized(
        writer.out.into_bytes(),
        ir,
        ArenaCoverage::Declared(COVERAGE),
        NativeDispositions::dropped("which the URDF writer does not write"),
    );
    body.losses = losses;
    let companions = meshes.companions.into_iter().map(|(file, payload)| {
        let refused = || CodecError::InvalidInput(format!("no STL file can hold the mesh {file}"));
        let bytes = payload.to_stl().ok_or_else(refused)?;
        let name = NonBlankString::new(file.as_str()).ok_or_else(refused)?;
        Ok(Companion { name, bytes })
    });
    body.companions = companions.collect::<Result<_, CodecError>>()?;
    Ok(body)
}

/// Adds formatted text; writing to a `String` does not fail.
macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        if write!($out, $($arg)*).is_err() {
            debug_assert!(false, "a string takes text");
        }
    };
}

/// Three numbers separated by blanks. Adding zero gives both zeros one
/// spelling.
fn triple([x, y, z]: [f64; 3]) -> String {
    format!("{} {} {}", x + 0.0, y + 0.0, z + 0.0)
}

/// `name` up to its last whole character that fits within `limit` bytes.
fn short_to(name: &str, limit: usize) -> &str {
    let ends = name.char_indices().map(|(at, c)| at + c.len_utf8());
    let end = ends.take_while(|end| *end <= limit).last();
    &name[..end.unwrap_or(0)]
}

/// `name` up to its last whole character that a file system takes.
fn short(name: &str) -> &str {
    short_to(name, NAME_BYTES)
}

/// A unique file stem derived from `base` and `suffix` within `NAME_BYTES`.
fn derived_name(names: &mut Names, base: &str, suffix: &str) -> String {
    let prefix = if let Some(limit) = NAME_BYTES.checked_sub(suffix.len()) {
        short_to(base, limit)
    } else {
        ""
    };
    names.unique(Some(&format!("{prefix}{suffix}")), "mesh")
}

/// Splits `0..total` evenly into `ceil(total / max_chunk)` non-empty ranges,
/// each of length at most `max_chunk`.
fn even_chunks(total: usize, max_chunk: usize) -> Vec<Range<usize>> {
    if total == 0 || max_chunk == 0 {
        return Vec::new();
    }
    let parts = (total - 1) / max_chunk + 1;
    let base = total / parts;
    let extra = total % parts;
    let mut ranges = Vec::with_capacity(parts);
    let mut start = 0;
    for index in 0..parts {
        let len = if index < extra { base + 1 } else { base };
        let end = start + len;
        ranges.push(start..end);
        start = end;
    }
    ranges
}

/// The folder name for a robot's STL files, relative to the URDF model.
fn mesh_folder(robot: &Robot, stem: Option<&str>) -> String {
    short(stem.unwrap_or(&robot.name)).replace(has_no_form, "_")
}

/// The base file stems for every mesh in `robot`, deduplicated case-insensitively.
fn base_mesh_names(robot: &Robot) -> (Names, Vec<String>) {
    let mut names = Names::default();
    let bases = robot
        .meshes
        .iter()
        .map(|mesh| names.unique(Some(&short(&mesh.name).to_ascii_lowercase()), "mesh"))
        .collect();
    (names, bases)
}

/// The path of the file of each mesh, from the folder of the model. `stem` is
/// the file name of the model without its extension. A file system can take
/// names that differ in case alone for one.
#[cfg(test)]
fn files(robot: &Robot, stem: Option<&str>) -> Vec<String> {
    let folder = mesh_folder(robot, stem);
    let (_, bases) = base_mesh_names(robot);
    bases
        .into_iter()
        .map(|name| format!("{folder}_meshes/{name}.stl"))
        .collect()
}

/// The triangle data to write into one companion STL file.
enum MeshPayload<'r> {
    Slice { mesh: &'r Mesh, range: Range<usize> },
    Owned(Mesh),
}

impl MeshPayload<'_> {
    fn to_stl(&self) -> Option<Vec<u8>> {
        match self {
            Self::Slice { mesh, range } => {
                stl_triangles(&mesh.vertices, &mesh.triangles[range.clone()])
            }
            Self::Owned(mesh) => stl(mesh),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct MeshUsage {
    visual: bool,
    collision: bool,
}

/// Planned STL files for every mesh in a [`Robot`].
///
/// Meshes at or below [`MAX_STL_TRIANGLES`] emit one file unchanged. Oversized
/// visual meshes split evenly across multiple STL files; oversized collision
/// meshes substitute their 3D convex hull when it fits within the limit, and
/// otherwise keep the full mesh and record a loss entry.
struct MeshPlan<'r> {
    visual: Vec<Vec<String>>,
    collision: Vec<String>,
    companions: Vec<(String, MeshPayload<'r>)>,
    oversized: Vec<String>,
}

fn plan_meshes<'r>(robot: &'r Robot, stem: Option<&str>) -> MeshPlan<'r> {
    plan_meshes_within(robot, stem, MAX_STL_TRIANGLES)
}

fn plan_meshes_within<'r>(
    robot: &'r Robot,
    stem: Option<&str>,
    max_triangles: usize,
) -> MeshPlan<'r> {
    let mut usage: Vec<MeshUsage> = (0..robot.meshes.len())
        .map(|_| MeshUsage::default())
        .collect();
    let all_shapes = robot
        .fixed
        .iter()
        .chain(robot.links.iter().flat_map(|link| &link.shapes));
    for shape in all_shapes {
        if let Form::Mesh(index) = shape.form {
            if let Some(entry) = usage.get_mut(index) {
                entry.visual |= shape.shown;
                entry.collision |= shape.contact.is_some();
            }
        }
    }

    let folder = mesh_folder(robot, stem);
    let (mut names, bases) = base_mesh_names(robot);
    let mut visual = Vec::with_capacity(robot.meshes.len());
    let mut collision = Vec::with_capacity(robot.meshes.len());
    let mut companions = Vec::with_capacity(robot.meshes.len());
    let mut oversized = Vec::new();

    for (index, (mesh, base)) in robot.meshes.iter().zip(&bases).enumerate() {
        let base_file = format!("{folder}_meshes/{base}.stl");
        if mesh.triangles.len() <= max_triangles {
            visual.push(vec![base_file.clone()]);
            collision.push(base_file.clone());
            companions.push((
                base_file,
                MeshPayload::Slice {
                    mesh,
                    range: 0..mesh.triangles.len(),
                },
            ));
            continue;
        }

        let used = usage[index];
        if used.visual {
            let chunks = even_chunks(mesh.triangles.len(), max_triangles);
            let mut part_files = Vec::with_capacity(chunks.len());
            for (part_idx, range) in chunks.into_iter().enumerate() {
                let part_num = part_idx + 1;
                let part_name = derived_name(&mut names, base, &format!("_part{part_num}"));
                let part_file = format!("{folder}_meshes/{part_name}.stl");
                part_files.push(part_file.clone());
                companions.push((part_file, MeshPayload::Slice { mesh, range }));
            }
            visual.push(part_files);
        } else {
            visual.push(Vec::new());
        }

        if used.collision {
            if let Some(hull_mesh) = convex_hull_within(mesh, max_triangles) {
                let hull_name = derived_name(&mut names, base, "_hull");
                let hull_file = format!("{folder}_meshes/{hull_name}.stl");
                collision.push(hull_file.clone());
                companions.push((hull_file, MeshPayload::Owned(hull_mesh)));
            } else {
                collision.push(base_file.clone());
                oversized.push(format!(
                    "{} ({base_file}, {} triangles)",
                    mesh.name,
                    mesh.triangles.len()
                ));
                companions.push((
                    base_file,
                    MeshPayload::Slice {
                        mesh,
                        range: 0..mesh.triangles.len(),
                    },
                ));
            }
        } else {
            collision.push(String::new());
        }
    }

    MeshPlan {
        visual,
        collision,
        companions,
        oversized,
    }
}

/// A binary STL file. `None` for a mesh with more triangles than it can count
/// or a triangle without its vertices.
fn stl(mesh: &Mesh) -> Option<Vec<u8>> {
    stl_triangles(&mesh.vertices, &mesh.triangles)
}

/// A binary STL file for a slice of indexed triangles.
fn stl_triangles(vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> Option<Vec<u8>> {
    let count = u32::try_from(triangles.len()).ok()?;
    let capacity = triangles
        .len()
        .checked_mul(50)
        .and_then(|body| body.checked_add(84))?;
    let mut bytes = Vec::with_capacity(capacity);
    bytes.extend([0; 80]);
    bytes.extend(count.to_le_bytes());
    for triangle in triangles {
        let mut corners = [[0.0_f32; 3]; 3];
        for (corner, at) in corners.iter_mut().zip(triangle) {
            *corner = *vertices.get(usize::try_from(*at).ok()?)?;
        }
        let [a, b, c] = corners.map(|corner| corner.map(f64::from));
        let normal: [f64; 3] = array::cross(array::sub(b, a), array::sub(c, a));
        let size = array::norm(normal);
        let normal = normal.map(|value| {
            let unit = if size > 0.0 { value / size } else { 0.0 };
            cadmpeg_core::convert::f32_from_f64(unit).unwrap_or(0.0)
        });
        let values = [normal].into_iter().chain(corners).flatten();
        bytes.extend(values.flat_map(f32::to_le_bytes));
        bytes.extend([0; 2]);
    }
    Some(bytes)
}

/// Whether the document states the friction of one of `shapes`.
fn rubs(shapes: &[Shape]) -> bool {
    let mut contacts = shapes.iter().filter_map(|shape| shape.contact);
    contacts.any(|contact| contact.friction.is_some())
}

/// The loss of `code` for `records`, where there are any.
fn listed<S: std::borrow::Borrow<str>>(
    code: UrdfLossCode,
    what: &str,
    records: &[S],
) -> Option<LossNote> {
    let count = records.len();
    (count > 0).then(|| code.note(format!("{count} {what}: {}", records.join(", "))))
}

/// A joint of URDF, which has one freedom or none.
struct Step<'r> {
    name: String,
    kind: &'static str,
    /// Its place in the frame of the link that holds it.
    origin: Pose,
    axis: Option<[f64; 3]>,
    /// The freedom, which a third of a ball is not.
    freedom: Option<(&'r Freedom, At)>,
}

struct Writer<'r> {
    robot: &'r Robot,
    meshes: &'r MeshPlan<'r>,
    out: String,
    links: Names,
    joints: Names,
    /// The frame of URDF in the coordinates of each link.
    frames: Vec<Pose>,
    followers: BTreeMap<At, &'r Follower>,
    /// The joints with a drive that is no damper.
    driven: Vec<&'r str>,
    /// The root link, where nothing holds it.
    loose: Option<&'r str>,
    /// The joints that the document does not have at zero, each with its
    /// coordinate.
    started: Vec<String>,
}

impl<'r> Writer<'r> {
    fn new(robot: &'r Robot, meshes: &'r MeshPlan<'r>) -> Self {
        let holds = robot.links.iter().filter_map(|link| match &link.held {
            Held::By(hold) => Some(&hold.joint),
            Held::Free(_) => None,
        });
        let joints = holds.flat_map(|joint| {
            let own = joint.freedoms.iter().map(|freedom| freedom.name.as_str());
            own.chain([joint.name.as_str()])
        });
        let on_tree = |(on, _): At| matches!(on, On::Link(_));
        let followers = robot.followers.iter();
        let followers = followers.filter(|pair| on_tree(pair.follower) && on_tree(pair.leader));
        Self {
            robot,
            meshes,
            out: String::new(),
            links: Names::of(robot.links.iter().map(|link| link.name.as_str())),
            joints: Names::of(joints),
            frames: Vec::new(),
            followers: followers.map(|pair| (pair.follower, pair)).collect(),
            driven: Vec::new(),
            loose: None,
            started: Vec::new(),
        }
    }

    fn write(&mut self) {
        let robot = self.robot;
        self.out.push_str("<?xml version=\"1.0\"?>\n");
        put!(self.out, "<robot name=\"{}\">\n", robot.name);
        let bases = robot.links.iter().filter(|link| match &link.held {
            Held::Free(_) => true,
            Held::By(hold) => hold.parent.is_none(),
        });
        let mut bases = bases.map(|link| &link.held);
        // One free base is the root in place of the world.
        let alone = matches!((bases.next(), bases.next()), (Some(Held::Free(_)), None));
        let rooted = alone && robot.fixed.is_empty();
        if !rooted {
            put!(self.out, "  <link name=\"{WORLD}\">\n");
            self.shapes(&robot.fixed, Pose::default());
            self.out.push_str("  </link>\n");
        }
        for (index, link) in robot.links.iter().enumerate() {
            let own = match &link.held {
                Held::Free(place) if rooted => {
                    self.loose = Some(&link.name);
                    place.inverse()
                }
                Held::Free(place) => {
                    let name = self
                        .joints
                        .unique(Some(&format!("{}_free", link.name)), "free");
                    let step = Step {
                        name,
                        kind: "floating",
                        origin: *place,
                        axis: None,
                        freedom: None,
                    };
                    self.joint(&step, WORLD, &link.name);
                    Pose::default()
                }
                Held::By(hold) => {
                    self.hold(index, hold);
                    hold.joint.frames[1]
                }
            };
            self.frames.push(own);
            put!(self.out, "  <link name=\"{}\">\n", link.name);
            self.inertial(&link.inertial, own);
            self.shapes(&link.shapes, own);
            self.out.push_str("  </link>\n");
        }
        self.out.push_str("</robot>\n");
    }

    /// What a file of URDF does not state of the robot.
    fn losses(&self) -> Vec<LossNote> {
        let robot = self.robot;
        let loops = robot.loops.iter().map(|(_, hold)| hold.joint.name.as_str());
        let on_loop = |(on, _): At| matches!(on, On::Loop(_));
        let open = robot.followers.iter();
        let open = open.filter(|pair| on_loop(pair.follower) || on_loop(pair.leader));
        let open = open.filter_map(|pair| Some(robot.freedom(pair.follower)?.name.as_str()));
        let rough = robot.links.iter().filter(|link| rubs(&link.shapes));
        let rough = rough.map(|link| link.name.as_str());
        let rough = rubs(&robot.fixed).then_some(WORLD).into_iter().chain(rough);
        let (assumed, rounding) = GRAVITY;
        let gravity = robot.gravity;
        let gravity = ((gravity - assumed).abs() > rounding).then(|| {
            UrdfLossCode::SceneGravityOmitted.note(format!(
                "URDF has no gravity, and a simulator takes {assumed} m/s² and not {gravity} m/s²"
            ))
        });
        [
            listed(
                UrdfLossCode::JointLoopOmitted,
                "joint(s) close a loop, which URDF does not have, and hold nothing",
                &loops.collect::<Vec<_>>(),
            ),
            listed(
                UrdfLossCode::JointDriveOmitted,
                "joint(s) have a motor or a spring, which URDF does not have, and move freely",
                &self.driven,
            ),
            listed(
                UrdfLossCode::JointStartOmitted,
                "joint(s) start at zero and not where the document has them, in radians and metres",
                &self.started,
            ),
            listed(
                UrdfLossCode::CouplingOmitted,
                "coordinate(s) follow another through a joint that closes a loop, and move freely",
                &open.collect::<Vec<_>>(),
            ),
            listed(
                UrdfLossCode::ContactFrictionOmitted,
                "link(s) have a friction, which URDF does not have",
                &rough.collect::<Vec<_>>(),
            ),
            listed(
                UrdfLossCode::MeshTooManyTriangles,
                &format!(
                    "collision mesh(es) exceed MuJoCo's {MAX_STL_TRIANGLES}-triangle STL limit and could not be reduced to a convex hull within that limit"
                ),
                &self.meshes.oversized,
            ),
            gravity,
            self.loose.map(|link| {
                UrdfLossCode::LinkFreeOmitted.note(format!(
                    "nothing holds the root link {link}, which URDF does not state: some simulators fix it to the world"
                ))
            }),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Writes the joints of `hold`, and the links between them, down to the
    /// link at `index`.
    fn hold(&mut self, index: usize, hold: &'r Hold) {
        let robot = self.robot;
        let (above, frame) = match hold.parent {
            Some(parent) => (robot.links[parent].name.as_str(), self.frames[parent]),
            None => (WORLD, Pose::default()),
        };
        let mut origin = frame.inverse().then(&hold.joint.frames[0]);
        let mut steps = Vec::new();
        if hold.joint.freedoms.is_empty() {
            steps.push(Step {
                name: hold.joint.name.clone(),
                kind: "fixed",
                origin,
                axis: None,
                freedom: None,
            });
        }
        for (at, freedom) in hold.joint.freedoms.iter().enumerate() {
            let bounded = freedom.limits != [None; 2];
            let mut step = |name, kind, axis, freedom| {
                steps.push(Step {
                    name,
                    kind,
                    origin: std::mem::take(&mut origin),
                    axis: Some(axis),
                    freedom,
                });
            };
            let own = Some((freedom, (On::Link(index), at)));
            let name = freedom.name.clone();
            match freedom.motion {
                Motion::Turn if bounded => step(name, "revolute", freedom.axis, own),
                Motion::Turn => step(name, "continuous", freedom.axis, own),
                Motion::Slide => step(name, "prismatic", freedom.axis, own),
                // A turn with a drive or a limit is no ball.
                Motion::Ball => {
                    for (letter, axis) in [
                        ("x", [1.0, 0.0, 0.0]),
                        ("y", [0.0, 1.0, 0.0]),
                        ("z", [0.0, 0.0, 1.0]),
                    ] {
                        let name = self
                            .joints
                            .unique(Some(&format!("{name}_{letter}")), "turn");
                        step(name, "continuous", axis, None);
                    }
                }
            }
        }
        let link = &robot.links[index];
        let last = steps.len() - 1;
        let mut above = above.to_owned();
        for (at, step) in steps.iter().enumerate() {
            let below = if at == last {
                link.name.clone()
            } else {
                self.between(&format!("{}_{}", link.name, step.name), &link.inertial)
            };
            self.joint(step, &above, &below);
            above = below;
        }
    }

    /// Writes a link without a shape between two freedoms of a joint that
    /// holds a link of `held`. Simulators move no link without a mass.
    fn between(&mut self, name: &str, held: &Inertial) -> String {
        let name = self.links.unique(Some(name), "link");
        put!(self.out, "  <link name=\"{name}\">\n");
        let most = held.moments.into_iter().fold(0.0, f64::max);
        let inertial = Inertial {
            mass: held.mass * BETWEEN,
            center: Pose::default(),
            moments: [most * BETWEEN; 3],
        };
        self.inertial(&inertial, Pose::default());
        self.out.push_str("  </link>\n");
        name
    }

    fn joint(&mut self, step: &Step<'r>, above: &str, below: &str) {
        put!(
            self.out,
            "  <joint name=\"{}\" type=\"{}\">\n    <parent link=\"{above}\"/>\n    <child link=\"{below}\"/>\n",
            step.name,
            step.kind
        );
        self.origin(&step.origin, "    ");
        if let Some(axis) = step.axis {
            put!(self.out, "    <axis xyz=\"{}\"/>\n", triple(axis));
            self.coordinate(step.freedom);
        }
        self.out.push_str("  </joint>\n");
    }

    fn coordinate(&mut self, freedom: Option<(&'r Freedom, At)>) {
        let drives = freedom.map_or(&[][..], |(freedom, _)| freedom.drives.as_slice());
        let force = drives.iter().filter_map(|drive| drive.limit);
        let force = force.reduce(|all, one| all + one).unwrap_or(UNREACHED);
        self.out.push_str("    <limit");
        if let Some((freedom, _)) = freedom {
            let slides = (freedom.motion == Motion::Slide).then_some([-UNREACHED, UNREACHED]);
            if let Some([least, most]) = freedom.range(UNREACHED).or(slides) {
                put!(self.out, " lower=\"{least}\" upper=\"{most}\"");
            }
        }
        put!(self.out, " effort=\"{force}\" velocity=\"{UNREACHED}\"/>\n");
        let Some((freedom, at)) = freedom else {
            return;
        };
        // The damping of URDF has no greatest force.
        let damps = |drive: &&Drive| {
            drive.stiffness == 0.0 && drive.velocity == 0.0 && drive.limit.is_none()
        };
        let damping: f64 = drives.iter().filter(damps).map(|drive| drive.damping).sum();
        if damping > 0.0 {
            put!(
                self.out,
                "    <dynamics damping=\"{damping}\" friction=\"0\"/>\n"
            );
        }
        if !drives.iter().all(|drive| damps(&drive)) {
            self.driven.push(&freedom.name);
        }
        let follows = self.followers.get(&at);
        let leader = follows.and_then(|pair| Some((pair, self.robot.freedom(pair.leader)?)));
        if let Some((pair, leader)) = leader {
            put!(
                self.out,
                "    <mimic joint=\"{}\" multiplier=\"{}\" offset=\"{}\"/>\n",
                leader.name,
                pair.rate,
                pair.offset
            );
        }
        if freedom.at.abs() > AT_ZERO {
            let start = format!("{} at {}", freedom.name, freedom.at);
            self.started.push(start);
        }
    }

    fn origin(&mut self, place: &Pose, indent: &str) {
        if *place != Pose::default() {
            put!(
                self.out,
                "{indent}<origin xyz=\"{}\" rpy=\"{}\"/>\n",
                triple(place.position),
                triple(place.roll_pitch_yaw())
            );
        }
    }

    /// Writes the mass of a link whose frame of URDF is `own`.
    fn inertial(&mut self, inertial: &Inertial, own: Pose) {
        self.out.push_str("    <inertial>\n");
        self.origin(&own.inverse().then(&inertial.center), "      ");
        let [x, y, z] = inertial.moments.map(|moment| moment.max(LEAST));
        put!(
            self.out,
            "      <mass value=\"{}\"/>\n      <inertia ixx=\"{x}\" ixy=\"0\" ixz=\"0\" iyy=\"{y}\" iyz=\"0\" izz=\"{z}\"/>\n    </inertial>\n",
            inertial.mass.max(LEAST)
        );
    }

    /// Writes the shapes of a link whose frame of URDF is `own`.
    fn shapes(&mut self, shapes: &[Shape], own: Pose) {
        let inward = own.inverse();
        for shape in shapes {
            let place = inward.then(&shape.place);
            for (used, tag) in [
                (shape.shown, "visual"),
                (shape.contact.is_some(), "collision"),
            ] {
                if !used {
                    continue;
                }
                let visual = tag == "visual";
                for (form, at) in self.forms(shape.form, visual) {
                    put!(self.out, "    <{tag}>\n");
                    self.origin(&place.then(&at), "      ");
                    put!(
                        self.out,
                        "      <geometry>\n        {form}\n      </geometry>\n"
                    );
                    if let (Some([r, g, b, a]), true) = (shape.color, visual) {
                        // Materials of one name are one material.
                        put!(
                            self.out,
                            "      <material name=\"rgba_{r}_{g}_{b}_{a}\">\n        <color rgba=\"{r} {g} {b} {a}\"/>\n      </material>\n"
                        );
                    }
                    put!(self.out, "    </{tag}>\n");
                }
            }
        }
    }

    /// The elements that make `form`, each at its place.
    fn forms(&self, form: Form, visual: bool) -> Vec<(String, Pose)> {
        let ball = |radius| format!("<sphere radius=\"{radius}\"/>");
        let mesh_element = |path: &str| {
            let mut element = "<mesh filename=\"".to_owned();
            let dropped = push_xml(&mut element, path, XmlPlace::Attribute);
            debug_assert!(!dropped, "the name of a folder has a form in XML");
            element + "\"/>"
        };
        let element = match form {
            Form::Mesh(mesh) if visual => {
                return self.meshes.visual[mesh]
                    .iter()
                    .map(|file| (mesh_element(file), Pose::default()))
                    .collect();
            }
            Form::Mesh(mesh) => mesh_element(&self.meshes.collision[mesh]),
            Form::Ball(radius) => ball(radius),
            Form::Cuboid(size) => format!("<box size=\"{}\"/>", triple(size)),
            Form::Capsule { radius, length } => {
                let tube = format!("<cylinder radius=\"{radius}\" length=\"{length}\"/>");
                let end = |z| Pose {
                    position: [0.0, 0.0, z],
                    ..Pose::default()
                };
                let half = length / 2.0;
                return vec![
                    (tube, Pose::default()),
                    (ball(radius), end(-half)),
                    (ball(radius), end(half)),
                ];
            }
        };
        vec![(element, Pose::default())]
    }
}

#[cfg(test)]
mod tests;
