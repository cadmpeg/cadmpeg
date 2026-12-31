#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Simulate the physics that cadmpeg writes.

Each scene in ``crates/cadmpeg-codec-usd/tests/simulation`` states a physical
relation, such as a gear ratio. The check simulates the scene as authored and
as cadmpeg writes it, verifies the relation in both runs, and verifies that
the two runs agree. ``COUPLED`` puts other couplings into one of the scenes. Each
CAD assembly in ``CAD_CASES`` is converted with ``--simulation``, and the check
verifies the motion that the joints leave. Newton simulates it with the MuJoCo
solver, which holds the joints of an articulation exactly. The engine ``mujoco``
simulates the assemblies as MJCF and as URDF. It is a manual check: it needs
a simulator, not CI.

Run it with an interpreter that has the engine installed, on the CPU. The
PhysX engine runs with these versions; ovphysx 0.8 and ovstage 0.4 changed the
stage population API that the script calls:

    pip install ovphysx==0.7.0.74035321 ovstage==0.3.0.1791986420 \
        physx-usd-schemas==25.11.2.72696984 newton-usd-schemas==0.9.0   # --engine physx
    pip install "newton[sim,importers]"     # --engine newton
    pip install mujoco==4.1.0               # --engine mujoco

    python scripts/check-simulation.py --engine physx
    python scripts/check-simulation.py --engine newton --cadmpeg target/release/cadmpeg
    python scripts/check-simulation.py --engine mujoco
"""

import argparse
import json
import math
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCENES = ROOT / "crates/cadmpeg-codec-usd/tests/simulation"
STEP = 1.0 / 240.0
# Relative agreement of a simulated relation with its stated value.
RELATION_TOLERANCE = 0.01
# Agreement of the source run and the round-trip run, in metres and degrees.
RUN_TOLERANCE = 1e-3


def gear(result):
    turned = abs(result["/World/B"]["turned"]), abs(result["/World/A"]["turned"])
    return [] if close(turned[0], 2.0 * turned[1]) else [f"|B| {turned[0]:.4f} is not 2 |A| {turned[1]:.4f}"]


def rack(result):
    turned = abs(result["/World/Pinion"]["turned"])
    travel = abs(result["/World/Rack"]["position"][0])
    expected = 36.0 * travel
    return [] if close(turned, expected) else [f"pinion {turned:.4f} deg is not 36 deg/m x {travel:.5f} m"]


def fallen(seconds, gravity=9.81):
    steps = round(seconds / STEP)
    # Semi-implicit Euler: the drop after n steps is g dt^2 n (n + 1) / 2.
    return gravity * STEP * STEP * steps * (steps + 1) / 2.0


def fall(result):
    position = result["/World/Ball"]["position"]
    drop = fallen(1.0)
    failures = []
    if not close(position[0], 0.1):
        failures.append(f"x {position[0]:.5f} m is not 0.1 m")
    if not close(1.0 - position[2], drop):
        failures.append(f"drop {1.0 - position[2]:.5f} m is not {drop:.5f} m")
    return failures


def mimic(result):
    follower, leader = result["/World/Follower"]["turned"], result["/World/Leader"]["turned"]
    return [] if close(follower, 2.0 * leader) else [f"follower {follower:.4f} is not 2 x leader {leader:.4f}"]


def linkage(result):
    """A motor turns the crank of a parallelogram, whose sides are 1 m and 2 m."""
    crank, coupler, rocker = (result[f"/World/{name}"] for name in ("Crank", "Coupler", "Rocker"))
    turned = crank["turned"]
    failures = [] if turned > 45.0 else [f"the crank turned by {turned:.3f} degrees"]
    if not close(rocker["turned"], turned):
        failures.append(f"the rocker turned by {rocker['turned']:.3f} degrees, not by {turned:.3f}")
    if abs(coupler["turned"]) > RELATION_TOLERANCE * turned:
        failures.append(f"the coupler turned by {coupler['turned']:.3f} degrees")
    angle = math.atan2(0.8, 0.6) + math.radians(turned)
    for found, expected in zip(coupler["position"], (math.cos(angle), math.sin(angle), 0.0)):
        if abs(found - expected) > RELATION_TOLERANCE:
            failures.append(f"the coupler is at {found:.4f} m, not at {expected:.4f} m")
    return failures


# (scene, seconds, bodies, relation, engines).
CASES = [
    ("gear.usda", 1.0, ["/World/A", "/World/B"], gear, {"physx"}),
    ("rack.usda", 1.0, ["/World/Pinion", "/World/Rack"], rack, {"physx"}),
    ("rack_cm.usda", 1.0, ["/World/Pinion", "/World/Rack"], rack, {"physx"}),
    ("fall_cm.usda", 1.0, ["/World/Ball"], fall, {"physx", "newton"}),
    ("mimic.usda", 1.0, ["/World/Leader", "/World/Follower"], mimic, {"physx", "newton"}),
    ("linkage.usda", 1.0, ["/World/Crank", "/World/Coupler", "/World/Rocker"], linkage, {"physx", "newton", "mujoco"}),
]


def linked(result, turning, sliding, ratio):
    travel = result[sliding]["position"][2] - result[sliding]["start"][2]
    turned = result[turning]["turned"]
    failures = [] if travel < -RUN_TOLERANCE else [f"{sliding} moved by {travel} m, not down"]
    return failures + (
        [] if close(turned, ratio * travel) else [f"{turning} turned by {turned:.3f} degrees at {travel:.5f} m"]
    )


def held(result, falls, placed=True):
    """Each part that ``falls`` names is lower by its value. The others stand still.

    The joints start with each part where the file places it, unless the
    source file states a placement that its joints do not allow.
    """
    failures = []
    for name, body in result.items():
        if placed and body["displaced"] > RUN_TOLERANCE:
            failures.append(f"{name} starts {body['displaced']:.4f} from its place in the file")
        moved = [after - before for after, before in zip(body["position"], body["start"])]
        drop = falls.get(name, 0.0)
        if max(abs(moved[0]), abs(moved[1]), abs(moved[2] + drop)) > max(RUN_TOLERANCE, RELATION_TOLERANCE * drop):
            failures.append(f"{name} moved by {moved} m, not down by {drop} m")
    return failures


def driven(result, names):
    """The nut of a screw with a pitch of 200 mm falls, and drives a gear, a pulley, and a rack.

    The relations are those that FreeCAD gives the parts in its own simulation.
    """
    screw, gear, pulley, rack, nut = (result[name] for name in names)
    travel = nut["position"][2] - nut["start"][2]
    turned = screw["turned"]
    failures = [] if travel < -RUN_TOLERANCE else [f"the nut moved by {travel} m, not down"]
    for name, found, expected in [
        ("screw", turned, -travel / 0.2 * 360.0),
        ("gear", gear["turned"], -0.5 * turned),
        ("pulley", pulley["turned"], 0.5 * turned),
        ("rack", rack["position"][0] - rack["start"][0], 0.01 * math.radians(turned)),
    ]:
        if not close(found, expected):
            failures.append(f"the {name} moved by {found:.5f}, not by {expected:.5f}")
    return failures


COUPLED_PARTS = [
    f"/fcstd_native_object_Assembly/fcstd_native_object_{name}"
    for name in ("Leader", "Gear", "Pulley", "Rack", "Nut")
]

# The axis of each joint is vertical. Gravity turns no hinge, and a slider falls
# to its limit, which is 11 mm below the place where its file saves it.
# (source, bodies, relation, seconds).
CAD_CASES = [
    (
        "f3d/joint_revolute_angle_offset_limits.f3d",
        ["/Occurrence", "/Occurrence_1"],
        lambda result: held(result, {}),
        1.0,
    ),
    (
        "f3d/joint_slider_offset_limits.f3d",
        ["/Occurrence", "/Occurrence_1"],
        lambda result: held(result, {"/Occurrence_1": 0.011}),
        1.0,
    ),
    (
        "f3d/joint_revolute_limits.f3d",
        ["/World/Occurrence"],
        lambda result: held(result, {}),
        1.0,
    ),
    (
        "f3d/component_insert_moved_by_joint.f3z",
        ["/Occurrence", "/Occurrence_1", "/Occurrence_2", "/Occurrence_3"],
        lambda result: held(result, {}),
        1.0,
    ),
    # The slider turns the hinge as it falls. PhysX limits the speed of a body to
    # 100 radians per second, which this hinge has after 0.12 seconds.
    (
        "f3d/motion_link_revolute_slider.f3d",
        ["/Occurrence", "/Occurrence_1", "/Occurrence_2"],
        lambda result: linked(result, "/Occurrence_1", "/Occurrence_2", 30.0 / 0.005),
        0.1,
    ),
    (
        "f3d/occurrence_ground_pin_nested.f3d",
        ["/Occurrence", "/Occurrence_1/Occurrence", "/Occurrence_1/Occurrence_1"],
        lambda result: held(result, {}, placed=False),
        1.0,
    ),
    # One part stands on another one, which is grounded. Faces that touch hold it
    # up, with or without a pin in it. The pin alone lets it fall.
    (
        "alibre/M01a.AD_ASM",
        ["/M01a/P01a_1_", "/M01a/P01a_2_"],
        lambda result: held(result, {}),
        1.0,
    ),
    (
        "alibre/M02b.AD_ASM",
        ["/M02b/P03a_1_", "/M02b/P16a_1_"],
        lambda result: held(result, {}),
        1.0,
    ),
    (
        "alibre/M02a.AD_ASM",
        ["/M02a/P03a_1_", "/M02a/P16a_1_"],
        lambda result: held(result, {"/M02a/P16a_1_": fallen(0.5)}),
        0.5,
    ),
    (
        "freecad_fcstd/fixtures/couplings.FCStd",
        COUPLED_PARTS,
        lambda result: driven(result, COUPLED_PARTS),
        0.3,
    ),
]

SCREW = "Hexagon_Socket_Head_Cap_Screw_DIN_912___M3_x_0_5_x_12_Steel_4_6_Plain"
# The links that robot formats have for the bodies of each CAD assembly. The other
# assemblies name them as the last component of the USD path.
LINKS = {
    "f3d/joint_revolute_angle_offset_limits.f3d": ["A", "B"],
    "f3d/joint_slider_offset_limits.f3d": ["A", "B"],
    "f3d/joint_revolute_limits.f3d": ["link"],
    "f3d/component_insert_moved_by_joint.f3z": ["f2sc_screws_plate", SCREW, f"{SCREW}_2", f"{SCREW}_3"],
    "f3d/motion_link_revolute_slider.f3d": ["A", "B_2", "B"],
    "f3d/occurrence_ground_pin_nested.f3d": ["A", "Q", "P"],
}


def links(source, bodies):
    return LINKS.get(source) or [body.rsplit("/", 1)[1] for body in bodies]



def literal(value):
    return {"kind": "literal", "value": value}


def linear(second, ratio, offset):
    axes = [{"kind": kind, "axis": "z"} for kind in ("rotation", second)]
    return {"kind": "linear", "value": {"axes": axes, "ratio": ratio, "offset": offset}}


# In ``coupled.usda`` a motor turns the leader. The second hinge starts at 30
# degrees and the slide at 50 mm. Each row states a coupling to each of them, as
# CADIR records it, with its rate in degrees or metres per degree. The first two
# rows are what the scene states; in the second, each joint holds its body to the
# world, so that no two are in one articulation.
WORLD = "gear, rack, on the world"
COUPLED = [
    ("gear, rack", None, -2.0, 0.1 / 90.0),
    (WORLD, None, -2.0, 0.1 / 90.0),
    (
        "belt, screw",
        [
            {"kind": "belt", "value": {"radii": [literal(20.0), literal(10.0)]}},
            {"kind": "screw", "value": {"pitch": literal(-400.0)}},
        ],
        2.0,
        -0.4 / 360.0,
    ),
    (
        "linear",
        [linear("rotation", -0.5, math.radians(30.0)), linear("translation", 200.0 / math.pi, 50.0)],
        -0.5,
        0.1 / 90.0,
    ),
]


def couple(document, couplings):
    """Replaces the couplings of a CADIR document, the one to the hinge first."""
    joints = [value for value in objects(document) if "coupling" in value]
    joints.sort(key=lambda joint: joint["coupling"]["kind"])
    for joint, coupling in zip(joints, couplings, strict=True):
        joint["coupling"] = coupling


def objects(value):
    if isinstance(value, dict):
        yield value
    children = value.values() if isinstance(value, dict) else value if isinstance(value, list) else ()
    for child in children:
        yield from objects(child)


def coupled(result, turn, travel):
    leader = result["/World/Leader"]["turned"]
    follower = result["/World/Follower"]["heading"] + result["/World/Follower"]["turned"]
    slid = result["/World/Slide"]["position"][2]
    failures = [] if leader > 45.0 else [f"the leader turned by {leader:.3f} degrees"]
    for name, found, expected in [
        ("follower", follower, 30.0 + turn * leader),
        ("slide", slid, 0.05 + travel * leader),
    ]:
        if not close(found, expected):
            failures.append(f"the {name} is at {found:.5f}, not at {expected:.5f}")
    return failures


def close(found, expected):
    return abs(found - expected) <= RELATION_TOLERANCE * max(abs(expected), 1e-6)


def meters_per_unit(path):
    match = re.search(r"metersPerUnit\s*=\s*([0-9.eE+-]+)", pathlib.Path(path).read_text())
    return float(match.group(1)) if match else 0.01


def heading(qx, qy, qz, qw):
    """The angle about z of the x axis of a body."""
    return math.degrees(math.atan2(2.0 * (qx * qy + qw * qz), 1.0 - 2.0 * (qy * qy + qz * qz)))


class Tracker:
    """Accumulates the rotation about z of each body from its start pose."""

    def __init__(self, start):
        self.start = [heading(*pose[3:7]) for pose in start]
        self.previous = list(self.start)
        self.turned = [0.0] * len(self.previous)

    def update(self, poses):
        for index, pose in enumerate(poses):
            angle = heading(*pose[3:7])
            self.turned[index] += (angle - self.previous[index] + 180.0) % 360.0 - 180.0
            self.previous[index] = angle


def simulate_physx(path, seconds, bodies):
    import warnings

    import numpy as np
    import ovstage
    from ovphysx import PhysX, newton_schema_root
    from ovphysx.samples.python_samples.schema_support import physx_schema_paths
    from ovphysx.types import TensorType

    if not getattr(simulate_physx, "registered", False):
        # Without its schema, the stage has no mimic joint of Newton.
        schemas = [*physx_schema_paths(), newton_schema_root()]
        ovstage.population.register_usd_schemas([str(path) for path in schemas])
        PhysX.set_cpu_mode(True)
        simulate_physx.registered = True
    physx = PhysX()
    stage = ovstage.Stage("check-simulation")
    try:
        ovstage.population.open_usd(stage, str(path), ordinal=1, domains=ovstage.PopulationDomain.ALL)
        stage.advance_write_floor(ordinal=1).wait()
        physx.wait_task(physx.attach_ovstage(stage, read_ordinal=1))
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", DeprecationWarning)
            binding = physx.create_tensor_binding(prim_paths=bodies, tensor_type=TensorType.RIGID_BODY_POSE)
        poses = np.zeros(binding.shape, dtype=np.float32)
        binding.read(poses)
        start, first = poses.copy(), None
        tracker = Tracker(start)
        for _ in range(round(seconds / STEP)):
            physx.step_sync(STEP)
            binding.read(poses)
            # A joint that starts elsewhere moves its parts in the first step.
            first = poses.copy() if first is None else first
            tracker.update(poses)
        order = list(binding.prim_paths)
        result = {
            name: {
                "position": [float(v) for v in poses[order.index(name)][:3]],
                "start": [float(v) for v in start[order.index(name)][:3]],
                "displaced": displacement(start[order.index(name)], first[order.index(name)]),
                "heading": tracker.start[order.index(name)],
                "turned": tracker.turned[order.index(name)],
            }
            for name in bodies
        }
        binding.destroy()
        physx.wait_task(physx.detach_ovstage())
        return result
    finally:
        stage.destroy()
        physx.destroy()


def displacement(first, second):
    """The largest difference of two poses, in metres and in quaternion parts."""
    sign = 1.0 if sum(a * b for a, b in zip(first[3:], second[3:])) >= 0.0 else -1.0
    parts = [a - b for a, b in zip(first[:3], second[:3])] + [a - sign * b for a, b in zip(first[3:], second[3:])]
    return max(abs(float(part)) for part in parts)


def hold_lone_joints(builder):
    """Gives an articulation to each joint of a body whose joints all lead to the world.

    Newton computes no place for such a body. It also takes the place of the body
    in the file as the zero of the joint, and then adds the start of the joint.
    """
    import newton
    import warp as wp

    trees = list(builder.joint_articulation)
    held = {child for tree, child in zip(trees, builder.joint_child, strict=True) if tree >= 0}
    for joint, tree in enumerate(trees):
        child = builder.joint_child[joint]
        if tree >= 0 or builder.joint_parent[joint] != -1 or child in held:
            continue
        held.add(child)
        builder.add_articulation([joint])
        kind = builder.joint_type[joint]
        if kind in (newton.JointType.REVOLUTE, newton.JointType.PRISMATIC):
            axis = builder.joint_axis[builder.joint_qd_start[joint]]
            start = builder.joint_q[builder.joint_q_start[joint]]
            back = (
                wp.transform(wp.vec3(), wp.quat_from_axis_angle(axis, -start))
                if kind == newton.JointType.REVOLUTE
                else wp.transform(-start * axis, wp.quat_identity())
            )
            builder.joint_X_p[joint] = wp.transform(*builder.joint_X_p[joint]) * back


def simulate_newton(path, seconds, bodies, solver="SolverXPBD"):
    import warp as wp

    wp.config.quiet = True
    import newton

    builder = newton.ModelBuilder()
    # Newton reads a tendon only with the attributes of MuJoCo, and the start of
    # a joint only through its PhysX resolver.
    newton.solvers.SolverMuJoCo.register_custom_attributes(builder)
    builder.add_usd(
        str(path),
        schema_resolvers=[newton.usd.SchemaResolverNewton(), newton.usd.SchemaResolverPhysx()],
    )
    hold_lone_joints(builder)
    model = builder.finalize(device="cpu")
    solver = getattr(newton.solvers, solver)(model)
    state, next_state, control = model.state(), model.state(), model.control()
    labels = list(model.body_label)
    authored = model.body_q.numpy().copy()
    newton.eval_fk(model, model.joint_q, model.joint_qd, state)
    start = state.body_q.numpy().copy()
    tracker = Tracker(start)
    for _ in range(round(seconds / STEP)):
        state.clear_forces()
        solver.step(state, next_state, control, None, STEP)
        state, next_state = next_state, state
        tracker.update(state.body_q.numpy())
    poses = state.body_q.numpy()
    return {
        name: {
            "position": [float(v) for v in poses[labels.index(name)][:3]],
            "start": [float(v) for v in start[labels.index(name)][:3]],
            "displaced": displacement(authored[labels.index(name)], start[labels.index(name)]),
            "heading": tracker.start[labels.index(name)],
            "turned": tracker.turned[labels.index(name)],
        }
        for name in bodies
    }


def simulate_mujoco(path, seconds, bodies, starts):
    """Simulates a model. ``starts`` has the coordinates that URDF does not state."""
    import mujoco

    spec = mujoco.MjSpec.from_file(str(path))
    if path.suffix == ".urdf":
        # MuJoCo makes one body of links without a joint between them.
        spec.compiler.fusestatic = False
        # URDF does not state which links collide.
        spec.option.disableflags |= mujoco.mjtDisableBit.mjDSBL_CONTACT
    model = spec.compile()
    step = STEP
    if path.suffix == ".urdf":
        # MuJoCo holds a mimic joint softly. The shorter its step, the stiffer it can be.
        step = STEP / 4.0
        model.eq_solref[:] = [2.0 * step, 1.0]
        model.eq_solimp[:, :3] = [0.9999, 0.9999, 0.001]
    model.opt.timestep = step
    data = mujoco.MjData(model)
    for joint, start in starts:
        data.joint(joint).qpos = start
    if model.nkey:
        mujoco.mj_resetDataKeyframe(model, data, 0)

    def poses():
        # MuJoCo states the real part of a quaternion first.
        return [[*body.xpos, *body.xquat[1:], body.xquat[0]] for body in map(data.body, bodies)]

    mujoco.mj_forward(model, data)
    start, first = poses(), None
    tracker = Tracker(start)
    for _ in range(round(seconds / step)):
        mujoco.mj_step(model, data)
        mujoco.mj_kinematics(model, data)
        first = first or poses()
        tracker.update(poses())
    return {
        name: {
            "position": end[:3],
            "start": begin[:3],
            "displaced": displacement(begin, after),
            "heading": tracker.start[index],
            "turned": tracker.turned[index],
        }
        for index, (name, begin, after, end) in enumerate(zip(bodies, start, first, poses(), strict=True))
    }


def in_metres(result, path):
    scale = meters_per_unit(path)
    return {
        name: {"position": [value * scale for value in body["position"]], "turned": body["turned"]}
        for name, body in result.items()
    }


def convert(cadmpeg, source, written, *flags):
    subprocess.run(
        [cadmpeg, "convert", str(source), "--force", *flags, "-o", str(written)],
        check=True,
        capture_output=True,
    )


def report(engine, case, problems):
    print(f"{engine} {case}: {'FAILED' if problems else 'ok'}")
    for problem in problems:
        print(f"  {problem}")
    return bool(problems)


def omitted_starts(losses):
    """The message that states the coordinates of the joints that do not start at zero."""
    losses = losses["export"]["losses"]
    starts = (loss["message"] for loss in losses if loss["code"]["value"]["code"] == "joint.start-omitted")
    return next(starts, "")


def check_mujoco(cadmpeg):
    """Simulates the coupled scene and the CAD assemblies as MJCF and as URDF."""
    leader = ["/World/Leader", "/World/Follower", "/World/Slide"]
    cases = [
        (SCENES / scene, bodies, relation, seconds)
        for scene, seconds, bodies, relation, engines in CASES
        if "mujoco" in engines
    ]
    cases.append((SCENES / "coupled.usda", leader, lambda result: coupled(result, *COUPLED[0][2:]), 1.0))
    cases += [(ROOT / "corpus" / source, *rest) for source, *rest in CAD_CASES]
    failures = 0
    with tempfile.TemporaryDirectory() as scratch:
        for suffix in (".xml", ".urdf"):
            for source, bodies, relation, seconds in cases:
                # URDF states no loop and no motor.
                if suffix == ".urdf" and source.parent == SCENES:
                    continue
                written = pathlib.Path(scratch) / f"{source.stem}{suffix}"
                losses = written.with_suffix(".json")
                convert(cadmpeg, source, written, "--report", str(losses))
                starts = re.findall(r"(\w+) at (-?[\d.]+)", omitted_starts(json.loads(losses.read_text())))
                names = links(f"{source.parent.name}/{source.name}", bodies)
                found = simulate_mujoco(written, seconds, names, [(name, float(start)) for name, start in starts])
                result = {body: found[name] for body, name in zip(bodies, names, strict=True)}
                failures += report("mujoco", written.name, relation(result))
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--engine", choices=["physx", "newton", "mujoco"], required=True)
    parser.add_argument("--cadmpeg", default=str(ROOT / "target/release/cadmpeg"))
    args = parser.parse_args()
    if args.engine == "mujoco":
        sys.exit(1 if check_mujoco(args.cadmpeg) else 0)
    simulate = simulate_physx if args.engine == "physx" else simulate_newton
    solver = ["SolverMuJoCo"] if args.engine == "newton" else []
    failures = 0
    with tempfile.TemporaryDirectory() as scratch:
        for scene, seconds, bodies, relation, engines in CASES:
            if args.engine not in engines:
                continue
            source = SCENES / scene
            written = pathlib.Path(scratch) / scene
            convert(args.cadmpeg, source, written)
            runs = {"round trip": in_metres(simulate(written, seconds, bodies), written)}
            # Newton reads lengths as metres and does not scale other units.
            if args.engine == "physx" or meters_per_unit(source) == 1.0:
                runs["source"] = in_metres(simulate(source, seconds, bodies), source)
            problems = [f"{run}: {problem}" for run, result in runs.items() for problem in relation(result)]
            if len(runs) == 2:
                for name in bodies:
                    first, second = runs["source"][name], runs["round trip"][name]
                    deltas = [abs(a - b) for a, b in zip(first["position"], second["position"])]
                    deltas.append(abs(first["turned"] - second["turned"]))
                    if max(deltas) > RUN_TOLERANCE:
                        problems.append(f"{name}: the round trip differs from the source by {max(deltas):.2e}")
            failures += report(args.engine, f"{scene} ({', '.join(sorted(runs))})", problems)
        for name, couplings, turn, travel in COUPLED:
            # USD keeps a layer that it opened, by its path.
            document, written = (
                pathlib.Path(scratch) / f"{name.replace(', ', '_')}.{end}" for end in ("cadir.json", "usda")
            )
            scene, flags = SCENES / "coupled.usda", ()
            if name == WORLD:
                text = scene.read_text().replace("rel physics:body0 = </World/Base>", "")
                scene, flags = written.with_name("world.usda"), ("--simulation",)
                scene.write_text(text.replace('"PhysicsArticulationRootAPI"', ""))
            convert(args.cadmpeg, scene, document, *flags)
            if couplings:
                stated = json.loads(document.read_text())
                couple(stated, couplings)
                document.write_text(json.dumps(stated))
            convert(args.cadmpeg, document, written)
            result = simulate(written, 1.0, ["/World/Leader", "/World/Follower", "/World/Slide"], *solver)
            failures += report(args.engine, f"coupled.usda ({name})", coupled(result, turn, travel))
        for source, bodies, relation, seconds in CAD_CASES:
            written = (pathlib.Path(scratch) / source).with_suffix(".usda")
            written.parent.mkdir(parents=True, exist_ok=True)
            convert(args.cadmpeg, ROOT / "corpus" / source, written, "--simulation")
            result = simulate(written, seconds, bodies, *solver)
            failures += report(args.engine, source, relation(result))
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
