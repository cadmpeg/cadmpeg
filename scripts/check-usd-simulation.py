#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Simulate the USD physics that cadmpeg writes.

Each scene in ``crates/cadmpeg-codec-usd/tests/simulation`` states a physical
relation, such as a gear ratio. The check simulates the scene as authored and
as cadmpeg writes it, verifies the relation in both runs, and verifies that
the two runs agree. Each CAD assembly in ``CAD_CASES`` is converted with
``--simulation``, and the check verifies the motion that the joints leave. Newton
simulates it with the MuJoCo solver, which holds the joints of an articulation
exactly. It is a manual check: it needs a simulator, not CI.

Run it with an interpreter that has the engine installed, on the CPU. The
PhysX engine runs with these versions; ovphysx 0.8 and ovstage 0.4 changed the
stage population API that the script calls:

    pip install ovphysx==0.7.0.74035321 ovstage==0.3.0.1791986420 \
        physx-usd-schemas==25.11.2.72696984   # --engine physx
    pip install "newton[sim,importers]"     # --engine newton

    python scripts/check-usd-simulation.py --engine physx
    python scripts/check-usd-simulation.py --engine newton --cadmpeg target/release/cadmpeg
"""

import argparse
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


def fall(result, seconds=1.0, gravity=9.81):
    position = result["/World/Ball"]["position"]
    steps = round(seconds / STEP)
    # Semi-implicit Euler: the drop after n steps is g dt^2 n (n + 1) / 2.
    drop = gravity * STEP * STEP * steps * (steps + 1) / 2.0
    failures = []
    if not close(position[0], 0.1):
        failures.append(f"x {position[0]:.5f} m is not 0.1 m")
    if not close(1.0 - position[2], drop):
        failures.append(f"drop {1.0 - position[2]:.5f} m is not {drop:.5f} m")
    return failures


def mimic(result):
    follower, leader = result["/World/Follower"]["turned"], result["/World/Leader"]["turned"]
    return [] if close(follower, 2.0 * leader) else [f"follower {follower:.4f} is not 2 x leader {leader:.4f}"]


# (scene, seconds, bodies, relation, engines).
CASES = [
    ("gear.usda", 1.0, ["/World/A", "/World/B"], gear, {"physx"}),
    ("rack.usda", 1.0, ["/World/Pinion", "/World/Rack"], rack, {"physx"}),
    ("rack_cm.usda", 1.0, ["/World/Pinion", "/World/Rack"], rack, {"physx"}),
    ("fall_cm.usda", 1.0, ["/World/Ball"], fall, {"physx", "newton"}),
    ("mimic.usda", 1.0, ["/World/Leader", "/World/Follower"], mimic, {"physx", "newton"}),
]


FREELY = 9.81 * STEP * STEP * round(1.0 / STEP) * (round(1.0 / STEP) + 1) / 2.0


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


# The axis of each joint is vertical. Gravity turns no hinge, and a slider falls
# to its limit, which is 11 mm below the place where its file saves it.
CAD_CASES = [
    (
        "f3d/joint_revolute_angle_offset_limits.f3d",
        ["/Occurrence", "/Occurrence_1"],
        lambda result: held(result, {}),
    ),
    (
        "f3d/joint_slider_offset_limits.f3d",
        ["/Occurrence", "/Occurrence_1"],
        lambda result: held(result, {"/Occurrence_1": 0.011}),
    ),
    (
        "f3d/joint_revolute_limits.f3d",
        ["/World/Occurrence"],
        lambda result: held(result, {}),
    ),
    (
        "f3d/component_insert_moved_by_joint.f3z",
        ["/Occurrence", "/Occurrence_1", "/Occurrence_2", "/Occurrence_3"],
        lambda result: held(result, {}),
    ),
    (
        "f3d/motion_link_revolute_slider.f3d",
        ["/Occurrence", "/Occurrence_1", "/Occurrence_2"],
        lambda result: held(result, {"/Occurrence_2": FREELY}),
    ),
    (
        "f3d/occurrence_ground_pin_nested.f3d",
        ["/Occurrence", "/Occurrence_1/Occurrence", "/Occurrence_1/Occurrence_1"],
        lambda result: held(result, {}, placed=False),
    ),
]


def close(found, expected):
    return abs(found - expected) <= RELATION_TOLERANCE * max(abs(expected), 1e-6)


def meters_per_unit(path):
    match = re.search(r"metersPerUnit\s*=\s*([0-9.eE+-]+)", pathlib.Path(path).read_text())
    return float(match.group(1)) if match else 0.01


def z_angle(qz, qw):
    return math.degrees(2.0 * math.atan2(qz, qw))


class Tracker:
    """Accumulates the rotation about z of each body across steps."""

    def __init__(self, count):
        self.previous = [None] * count
        self.turned = [0.0] * count

    def update(self, index, angle):
        if self.previous[index] is not None:
            self.turned[index] += (angle - self.previous[index] + 180.0) % 360.0 - 180.0
        self.previous[index] = angle


def simulate_physx(path, seconds, bodies):
    import warnings

    import numpy as np
    import ovstage
    from ovphysx import PhysX
    from ovphysx.samples.python_samples.schema_support import physx_schema_paths
    from ovphysx.types import TensorType

    if not getattr(simulate_physx, "registered", False):
        ovstage.population.register_usd_schemas([str(p) for p in physx_schema_paths()])
        PhysX.set_cpu_mode(True)
        simulate_physx.registered = True
    physx = PhysX()
    stage = ovstage.Stage("check-usd-simulation")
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
        tracker = Tracker(len(bodies))
        for _ in range(round(seconds / STEP)):
            physx.step_sync(STEP)
            binding.read(poses)
            # A joint that starts elsewhere moves its parts in the first step.
            first = poses.copy() if first is None else first
            for index, pose in enumerate(poses):
                tracker.update(index, z_angle(pose[5], pose[6]))
        order = list(binding.prim_paths)
        result = {
            name: {
                "position": [float(v) for v in poses[order.index(name)][:3]],
                "start": [float(v) for v in start[order.index(name)][:3]],
                "displaced": displacement(start[order.index(name)], first[order.index(name)]),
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


def simulate_newton(path, seconds, bodies, solver="SolverXPBD"):
    import warp as wp

    wp.config.quiet = True
    import newton

    builder = newton.ModelBuilder()
    # Newton reads the start of a joint only through its PhysX resolver.
    builder.add_usd(
        str(path),
        schema_resolvers=[newton.usd.SchemaResolverNewton(), newton.usd.SchemaResolverPhysx()],
    )
    model = builder.finalize(device="cpu")
    solver = getattr(newton.solvers, solver)(model)
    state, next_state, control = model.state(), model.state(), model.control()
    labels = list(model.body_label)
    tracker = Tracker(len(labels))
    authored = model.body_q.numpy().copy()
    newton.eval_fk(model, model.joint_q, model.joint_qd, state)
    start = state.body_q.numpy().copy()
    for _ in range(round(seconds / STEP)):
        state.clear_forces()
        solver.step(state, next_state, control, None, STEP)
        state, next_state = next_state, state
        for index, pose in enumerate(state.body_q.numpy()):
            tracker.update(index, z_angle(pose[5], pose[6]))
    poses = state.body_q.numpy()
    return {
        name: {
            "position": [float(v) for v in poses[labels.index(name)][:3]],
            "start": [float(v) for v in start[labels.index(name)][:3]],
            "displaced": displacement(authored[labels.index(name)], start[labels.index(name)]),
            "turned": tracker.turned[labels.index(name)],
        }
        for name in bodies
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


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--engine", choices=["physx", "newton"], required=True)
    parser.add_argument("--cadmpeg", default=str(ROOT / "target/release/cadmpeg"))
    args = parser.parse_args()
    simulate = simulate_physx if args.engine == "physx" else simulate_newton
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
        for source, bodies, relation in CAD_CASES:
            written = (pathlib.Path(scratch) / source).with_suffix(".usda")
            written.parent.mkdir(exist_ok=True)
            convert(args.cadmpeg, ROOT / "corpus" / source, written, "--simulation")
            solver = ["SolverMuJoCo"] if args.engine == "newton" else []
            result = simulate(written, 1.0, bodies, *solver)
            failures += report(args.engine, source, relation(result))
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
