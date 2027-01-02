// SPDX-License-Identifier: Apache-2.0

use cadmpeg_codec_step::{ShellRoles, StepCodec};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::{solids_of_shells, ShellShape};

use super::{region_roles, region_shells, MeasuredShell, ShellMeshes, UncertainShell};
use crate::{build_encoder, Format};

const fn cube(low: f64, high: f64, cavity: bool) -> ShellShape {
    ShellShape::Box {
        min: [low; 3],
        max: [high; 3],
        cavity,
    }
}

const MAIN: ShellShape = cube(0.0, 10.0, false);
const CAVITY: ShellShape = cube(4.0, 6.0, true);
const ROUND_CAVITY: ShellShape = ShellShape::SphereCavity {
    center: [5.0; 3],
    radius: 2.0,
};

fn region_of(shapes: &[ShellShape]) -> CadIr {
    solids_of_shells(&[shapes]).expect("shell fixture is admitted")
}

fn stated_roles(ir: &CadIr) -> Result<(Vec<Vec<usize>>, Option<String>), String> {
    let region = &ir.geometry.regions[0];
    let mut entries = region_shells(ir);
    assert_eq!(entries.len(), 1);
    let entry = entries.remove(0);
    assert_eq!(entry.region, region.id);
    let (solids, assumed) = match entry.roles {
        ShellRoles::Undecided(reason) => return Err(reason),
        ShellRoles::Solids(solids) => (solids, None),
        ShellRoles::AssumedVoids { solids, reason } => (solids, Some(reason)),
    };
    let positions = solids
        .iter()
        .map(|solid| {
            solid
                .iter()
                .map(|shell| {
                    region
                        .stated_shells()
                        .position(|stated| stated == shell)
                        .expect("a shell of the region")
                })
                .collect()
        })
        .collect();
    Ok((positions, assumed))
}

fn roles(ir: &CadIr) -> Result<Vec<Vec<usize>>, String> {
    let (solids, assumed) = stated_roles(ir)?;
    assert_eq!(assumed, None);
    Ok(solids)
}

fn written_with(encoder: &dyn Encoder, ir: &CadIr, code: &str) -> (String, usize) {
    let plan = encoder.plan(EncodeInput::new(ir, None)).expect("plan");
    let assumed = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    (String::from_utf8(bytes).expect("STEP text"), assumed)
}

fn written(encoder: &dyn Encoder, ir: &CadIr) -> (String, usize) {
    written_with(encoder, ir, "topology.region-shell-order-assumed")
}

#[test]
fn a_region_of_one_shell_is_not_measured() {
    assert!(region_shells(&region_of(&[MAIN])).is_empty());
}

#[test]
fn the_outer_shell_does_not_depend_on_the_order() {
    assert_eq!(roles(&region_of(&[MAIN, CAVITY])), Ok(vec![vec![0, 1]]));
    assert_eq!(roles(&region_of(&[CAVITY, MAIN])), Ok(vec![vec![1, 0]]));
}

#[test]
fn a_curved_cavity_is_a_void() {
    assert_eq!(
        roles(&region_of(&[ROUND_CAVITY, MAIN])),
        Ok(vec![vec![1, 0]])
    );
}

#[test]
fn disjoint_lumps_are_separate_solids() {
    assert_eq!(
        roles(&region_of(&[MAIN, cube(20.0, 23.0, false)])),
        Ok(vec![vec![0], vec![1]])
    );
}

#[test]
fn a_cavity_belongs_to_the_smallest_shell_around_it() {
    let nested = [
        cube(30.0, 40.0, true),
        cube(0.0, 100.0, false),
        cube(10.0, 90.0, true),
        cube(20.0, 60.0, false),
    ];
    let (solids, assumed) = stated_roles(&region_of(&nested)).expect("separated shells");
    assert_eq!(solids, vec![vec![1, 2], vec![3, 0]]);
    let assumed = assumed.expect("two shells enclose the first cavity");
    assert!(assumed.contains("is enclosed by 2 shells"), "{assumed}");
}

#[test]
fn an_outward_shell_inside_an_outward_shell_is_undecided() {
    let inner = cube(4.0, 6.0, false);
    for shapes in [[MAIN, inner], [inner, MAIN], [MAIN, MAIN]] {
        let reason = roles(&region_of(&shapes)).expect_err("no cavity shell separates them");
        assert!(
            reason.contains("no cavity shell separates them"),
            "{reason}"
        );
    }
    let beside = [MAIN, inner, cube(7.0, 9.0, true)];
    let reason = roles(&region_of(&beside)).expect_err("the cavity lies beside the inner shell");
    assert!(
        reason.contains("no cavity shell separates them"),
        "{reason}"
    );
}

#[test]
fn a_cavity_in_two_boxes_goes_to_the_smaller_with_a_loss() {
    let beside = ShellShape::Box {
        min: [3.0; 3],
        max: [12.0, 12.0, 11.0],
        cavity: false,
    };
    let ir = region_of(&[MAIN, CAVITY, beside]);
    let (solids, assumed) = stated_roles(&ir).expect("a smallest box");
    assert_eq!(solids, vec![vec![0], vec![2, 1]]);
    assert!(assumed.is_some());
    let encoder = build_encoder(Format::Step);
    let code = "topology.region-void-owner-assumed";
    assert_eq!(written_with(encoder.as_ref(), &ir, code).1, 1);
    assert_eq!(written(encoder.as_ref(), &ir).1, 0);
}

#[test]
fn uncertain_shells_leave_the_region_undecided() {
    let outside = region_of(&[MAIN, cube(20.0, 22.0, true)]);
    let reason = roles(&outside).expect_err("no container");
    assert!(
        reason.contains("no shell of positive volume contains"),
        "{reason}"
    );

    let reason = roles(&region_of(&[CAVITY, cube(20.0, 22.0, true)])).expect_err("no outer");
    assert_eq!(reason, "no shell has a positive volume");

    let mut open = region_of(&[MAIN, CAVITY]);
    let cavity = open.geometry.regions[0].stated_shells().nth(1).cloned();
    let face = open
        .geometry
        .faces
        .iter()
        .position(|face| Some(&face.shell) == cavity.as_ref())
        .expect("a cavity face");
    open.geometry.faces.remove(face);
    let reason = roles(&open).expect_err("open");
    assert!(reason.contains("is open"), "{reason}");

    let mut coarse = region_of(&[MAIN, CAVITY]);
    for edge in &mut coarse.geometry.edges {
        edge.tolerance = PositiveLength::new(1.0);
    }
    let reason = roles(&coarse).expect_err("within error");
    assert!(reason.contains("is within its error"), "{reason}");
}

#[test]
fn one_uncertain_shell_around_every_cavity_is_the_outer_shell() {
    let ids = [0, 1, 2].map(|n| ShellId::mint(format!("test:model:shell#{n}")).unwrap());
    let point = |at: f64| Point3::new(at, at, at);
    let cavity = |low, high| {
        Ok(MeasuredShell {
            positive: false,
            min: point(low),
            max: point(high),
            slack: 0.0,
        })
    };
    let solid = |low, high| {
        Ok(MeasuredShell {
            positive: true,
            min: point(low),
            max: point(high),
            slack: 0.0,
        })
    };
    let uncertain = |bounds: Option<[f64; 2]>| {
        Err(UncertainShell {
            reason: "a member has no volume".to_owned(),
            bounds: bounds.map(|ends| ends.map(point)),
        })
    };
    let decided = |shells: Vec<Result<MeasuredShell, UncertainShell>>| {
        let stated = &ids[..shells.len()];
        let ir = CadIr::empty();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
            0,
        )
        .expect("service context");
        let mut meshes = super::ShellMeshes::new(&ir, &ctx);
        let result = super::roles(stated, &stated.iter().zip(shells).collect(), &mut meshes);
        drop(meshes);
        ctx.finish_session().expect("session");
        result
    };
    let around = Some([0.0, 10.0]);
    assert_eq!(
        decided(vec![cavity(1.0, 2.0), uncertain(around), cavity(4.0, 6.0)]),
        Ok(ShellRoles::Solids(vec![vec![
            ids[1].clone(),
            ids[0].clone(),
            ids[2].clone()
        ]]))
    );
    for shells in [
        vec![cavity(1.0, 2.0), uncertain(None)],
        vec![cavity(11.0, 12.0), uncertain(around)],
        vec![cavity(9.0, 12.0), uncertain(around)],
        vec![solid(1.0, 2.0), uncertain(around)],
        vec![solid(-1.0, 20.0), uncertain(around), cavity(4.0, 6.0)],
        vec![uncertain(around), uncertain(around), cavity(4.0, 6.0)],
        vec![uncertain(around)],
    ] {
        let reason = decided(shells).expect_err("the uncertain shell has no certain role");
        assert!(reason.contains("has no certain sign"), "{reason}");
    }
}

#[test]
fn an_outer_shell_with_a_face_without_a_surface_is_undecided() {
    for open in [false, true] {
        let mut ir = region_of(&[MAIN, CAVITY]);
        let main = ir.geometry.regions[0].stated_shells().next().cloned();
        let faces: Vec<_> = (0..ir.geometry.faces.len())
            .filter(|index| Some(&ir.geometry.faces[*index].shell) == main.as_ref())
            .collect();
        let unread = ir.geometry.faces[faces[0]].surface.clone();
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|surface| surface.id == unread)
            .expect("the surface of the face")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        if open {
            ir.geometry.faces.remove(faces[1]);
        }
        let reason = roles(&ir).expect_err("the outer shell has no box or is open");
        assert!(reason.contains("has no certain sign"), "{reason}");
        assert_eq!(reason.contains("is open"), open, "{reason}");
    }
}

#[test]
fn the_registered_writer_applies_the_measured_roles() {
    let first = region_of(&[MAIN, CAVITY]);
    let encoder = build_encoder(Format::Step);
    assert_eq!(
        written(encoder.as_ref(), &first),
        written(&StepCodec::default(), &first)
    );

    let last = region_of(&[CAVITY, MAIN]);
    let (text, assumed) = written(encoder.as_ref(), &last);
    assert_eq!(assumed, 0);
    assert_eq!(text.matches("BREP_WITH_VOIDS(").count(), 1);
    assert_ne!(text, written(&StepCodec::default(), &last).0);

    let undecided = region_of(&[MAIN, cube(20.0, 22.0, true)]);
    let (text, assumed) = written(encoder.as_ref(), &undecided);
    assert_eq!(assumed, 1);
    assert_eq!(text, written(&StepCodec::default(), &undecided).0);
}

fn l_prism_and_boxes(boxes: &[([f64; 3], [f64; 3], bool)]) -> CadIr {
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, Region, Shell};
    use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};

    // Concave L-shape covering x<=3 or y<=3 inside [0,10]^3.
    let mut corners = Vec::new();
    let l_xy = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 3.0],
        [3.0, 3.0],
        [3.0, 10.0],
        [0.0, 10.0],
    ];
    for z in [0.0, 10.0] {
        for [x, y] in l_xy {
            corners.push([x, y, z]);
        }
    }
    let mut rings: Vec<Vec<usize>> = Vec::new();
    let mut ring_shells: Vec<usize> = Vec::new();
    // Bottom (normal -Z), top (normal +Z), and 6 side walls.
    rings.push(vec![0, 5, 4, 3, 2, 1]);
    ring_shells.push(0);
    rings.push(vec![6, 7, 8, 9, 10, 11]);
    ring_shells.push(0);
    for i in 0..6 {
        let j = (i + 1) % 6;
        rings.push(vec![i, j, 6 + j, 6 + i]);
        ring_shells.push(0);
    }
    for (idx, &(min, max, cavity)) in boxes.iter().enumerate() {
        let first = corners.len();
        for z in [min[2], max[2]] {
            corners.push([min[0], min[1], z]);
            corners.push([max[0], min[1], z]);
            corners.push([max[0], max[1], z]);
            corners.push([min[0], max[1], z]);
        }
        for mut ring in box_faces(std::array::from_fn(|corner| first + corner)) {
            if cavity {
                ring.reverse();
            }
            rings.push(ring.to_vec());
            ring_shells.push(idx + 1);
        }
    }
    let face_refs: Vec<&[usize]> = rings.iter().map(Vec::as_slice).collect();
    let mut ir = polyhedron(&corners, &face_refs).expect("polyhedron");
    let region_id = RegionId::mint("synthetic:polyhedron:region#0").unwrap();
    let body_id = BodyId::mint("synthetic:polyhedron:body#0").unwrap();
    let shell_count = boxes.len() + 1;
    let shell_ids: Vec<ShellId> = (0..shell_count)
        .map(|s| ShellId::mint(format!("synthetic:polyhedron:shell#{s}")).unwrap())
        .collect();
    for (face_idx, &shell_idx) in ring_shells.iter().enumerate() {
        let id =
            cadmpeg_ir::ids::FaceId::mint(format!("synthetic:polyhedron:face#{face_idx}")).unwrap();
        ir.geometry
            .faces
            .iter_mut()
            .find(|face| face.id == id)
            .expect("polyhedron face")
            .shell = shell_ids[shell_idx].clone();
    }
    let template = ir.geometry.bodies.remove(0);
    ir.geometry.regions.clear();
    ir.geometry.shells.clear();
    for shell in &shell_ids {
        ir.geometry
            .shells
            .push(Shell::new(shell.clone(), region_id.clone()));
    }
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), shell_ids));
    ir.geometry.bodies.push(Body {
        id: body_id,
        ..template
    });
    ir.finalize();
    ir
}

#[test]
fn a_cavity_in_a_concave_shells_box_goes_to_its_enclosing_solid() {
    // Shell 0: concave L-shape, AABB [0,10]^3 (box_volume 1000).
    // Shell 1: disjoint outer box [4,4,0]..=[15,15,10] (box_volume 1210 > 1000).
    // Shell 2: cavity [5,5,2]..=[8,8,8] inside shell 1 AND inside shell 0's empty concave corner.
    let ir = l_prism_and_boxes(&[
        ([4.0, 4.0, 0.0], [15.0, 15.0, 10.0], false),
        ([5.0, 5.0, 2.0], [8.0, 8.0, 8.0], true),
    ]);
    assert_eq!(roles(&ir), Ok(vec![vec![0], vec![1, 2]]));
}

#[test]
fn a_disjoint_solid_in_a_concave_shells_box_is_a_separate_solid() {
    // Shell 0: concave L-shape, AABB [0,10]^3.
    // Shell 1: disjoint outer box [5,5,2]..=[8,8,8] lying in shell 0's empty concave corner.
    let ir = l_prism_and_boxes(&[([5.0, 5.0, 2.0], [8.0, 8.0, 8.0], false)]);
    assert_eq!(roles(&ir), Ok(vec![vec![0], vec![1]]));
}

#[test]
fn a_tiny_shell_scales_chord_without_one_millimeter_floor() {
    let scale = 1e-4;
    let mut ir = l_prism_and_boxes(&[([5.0, 5.0, 2.0], [8.0, 8.0, 8.0], false)]);
    for point in &mut ir.geometry.points {
        let p = point.position().get();
        let scaled = Point3::new(p.x * scale, p.y * scale, p.z * scale);
        point.set_position(cadmpeg_ir::scalar::FinitePoint3::new(scaled).unwrap());
    }
    for surface in &mut ir.geometry.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry {
            let origin = plane.origin().get();
            let scaled = Point3::new(origin.x * scale, origin.y * scale, origin.z * scale);
            surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    scaled,
                    *plane.frame().axis().as_raw(),
                    *plane.frame().reference().as_raw(),
                )
                .unwrap(),
            ));
        }
    }
    for curve in &mut ir.geometry.curves {
        if let cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
        ) = &curve.geometry
        {
            let origin = line.origin().get();
            let scaled = Point3::new(origin.x * scale, origin.y * scale, origin.z * scale);
            curve.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        scaled,
                        cadmpeg_ir::math::Vector3::from(line.direction()),
                    )
                    .unwrap(),
                ),
            );
        }
    }
    for edge in &mut ir.geometry.edges {
        if let Some(range) = edge.param_range() {
            let [lo, hi] = range.get();
            let curve = edge.curve().cloned().unwrap();
            edge.carrier =
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([lo * scale, hi * scale]))
                    .unwrap();
        }
    }
    ir.finalize();
    assert_eq!(roles(&ir), Ok(vec![vec![0], vec![1]]));
}

#[test]
fn a_spent_decode_budget_leaves_shell_roles_undecided() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::topology::shell_volume::ShellContainment;

    let ir = l_prism_and_boxes(&[([5.0, 5.0, 2.0], [8.0, 8.0, 8.0], false)]);
    let shells: Vec<_> = ir.geometry.regions[0].stated_shells().cloned().collect();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("context");
    ctx.charge_entities(1, "budget spent")
        .expect_err("a budget of no entities is spent at once");
    let mut meshes = super::ShellMeshes::new(&ir, &ctx);
    let box0 = MeasuredShell {
        positive: true,
        min: Point3::new(0.0, 0.0, 0.0),
        max: Point3::new(10.0, 10.0, 10.0),
        slack: 0.0,
    };
    let box1 = MeasuredShell {
        positive: true,
        min: Point3::new(5.0, 5.0, 2.0),
        max: Point3::new(8.0, 8.0, 8.0),
        slack: 0.0,
    };
    let err = meshes
        .encloses(&shells[0], &box0, &shells[1], &box1)
        .expect_err("spent budget must not fall back to AABB");
    assert_ne!(
        err,
        format!("{:?}", ShellContainment::Outside),
        "must return resource limit error"
    );
    assert!(
        err.contains("resource limit"),
        "expected resource limit reason, got: {err}"
    );
}

/// The stated positions of the shells that each exact measurement call got.
fn measured_shells(ir: &CadIr) -> Vec<Vec<usize>> {
    let shells: Vec<ShellId> = ir.geometry.regions[0].stated_shells().cloned().collect();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
        0,
    )
    .expect("service context");
    let open = cadmpeg_measure::open_shells(ir, &shells)
        .into_iter()
        .collect();
    let mut calls = Vec::new();
    let mut meshes = ShellMeshes::new(ir, &ctx);
    region_roles(
        &mut meshes,
        &open,
        std::iter::once(shells.as_slice()),
        |measured| {
            let positions: Vec<usize> = measured
                .iter()
                .filter_map(|id| shells.iter().position(|shell| shell == *id))
                .collect();
            calls.push(positions);
            super::measure_shells(ir, &ctx, measured)
        },
    )
    .expect("measured");
    drop(meshes);
    ctx.finish_session().expect("session");
    calls
}

/// `ir` without one face of the shell stated at `position`.
fn opened(mut ir: CadIr, position: usize) -> CadIr {
    let shell = ir.geometry.regions[0]
        .stated_shells()
        .nth(position)
        .cloned();
    let face = ir
        .geometry
        .faces
        .iter()
        .position(|face| Some(&face.shell) == shell.as_ref())
        .expect("a face of the shell");
    ir.geometry.faces.remove(face);
    ir
}

#[test]
fn a_clear_region_uses_only_its_meshes() {
    assert_eq!(
        measured_shells(&region_of(&[CAVITY, ROUND_CAVITY, MAIN])),
        Vec::<Vec<usize>>::new()
    );
}

#[test]
fn only_a_shell_that_the_mesh_cannot_decide_gets_measured_once() {
    let mut ir = region_of(&[MAIN, CAVITY]);
    let cavity = ir.geometry.regions[0].stated_shells().nth(1).cloned();
    let loops: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| Some(&face.shell) == cavity.as_ref())
        .flat_map(|face| face.loops.stated().cloned())
        .collect();
    let edges: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| loops.contains(&coedge.owner_loop))
        .map(|coedge| coedge.edge.clone())
        .collect();
    for edge in &mut ir.geometry.edges {
        if edges.contains(&edge.id) {
            edge.tolerance = PositiveLength::new(1.0);
        }
    }
    assert_eq!(measured_shells(&ir), vec![vec![1]]);
    let reason = roles(&ir).expect_err("the cavity volume is within its error");
    assert!(reason.contains("is within its error"), "{reason}");
}

#[test]
fn no_shell_from_the_first_open_one_is_measured() {
    for position in [0, 1, 2] {
        let mut ir = opened(
            region_of(&[MAIN, CAVITY, cube(20.0, 23.0, false)]),
            position,
        );
        // Set large tolerances on shells before the open one so they cannot
        // clear the mesh margin and must reach the exact measurer.
        let before: Vec<_> = ir.geometry.regions[0]
            .stated_shells()
            .take(position)
            .cloned()
            .collect();
        let loops: Vec<_> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| before.contains(&face.shell))
            .flat_map(|face| face.loops.stated().cloned())
            .collect();
        let edges: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| loops.contains(&coedge.owner_loop))
            .map(|coedge| coedge.edge.clone())
            .collect();
        for edge in &mut ir.geometry.edges {
            if edges.contains(&edge.id) {
                edge.tolerance = PositiveLength::new(10.0);
            }
        }
        let expected: Vec<Vec<usize>> = if position == 0 {
            Vec::new()
        } else {
            vec![(0..position).collect()]
        };
        assert_eq!(measured_shells(&ir), expected);
        let shell = ir.geometry.regions[0].stated_shells().nth(position);
        assert_eq!(
            roles(&ir),
            Err(format!(
                "shell {} has no certain sign: a shell of the body is open",
                shell.expect("a stated shell")
            ))
        );
    }
}

#[test]
fn boxes_too_close_for_the_mesh_are_measured_exactly() {
    let flush = cube(0.0, 10.0, false);
    let beside = ShellShape::Box {
        min: [10.01, 0.0, 0.0],
        max: [20.0, 10.0, 10.0],
        cavity: false,
    };
    assert_eq!(
        measured_shells(&region_of(&[flush, beside])),
        Vec::<Vec<usize>>::new()
    );
    let lining = ShellShape::Box {
        min: [0.000_005; 3],
        max: [9.999_995; 3],
        cavity: true,
    };
    let ir = region_of(&[lining, MAIN]);
    assert_eq!(measured_shells(&ir), vec![vec![0, 1]]);
    assert_eq!(roles(&ir), Ok(vec![vec![1, 0]]));
}

#[test]
fn a_non_manifold_mesh_edge_is_not_closed() {
    let p = |x, y, z| Point3::new(x, y, z);
    let a = p(0.0, 0.0, 0.0);
    let b = p(1.0, 0.0, 0.0);
    let c = p(0.0, 1.0, 0.0);
    let d = p(0.0, 0.0, 1.0);
    let e = p(0.0, -1.0, 0.0);
    let f = p(0.0, 0.0, -1.0);
    let triangles = vec![
        [a, c, b],
        [a, b, d],
        [a, d, c],
        [b, c, d],
        [a, b, e],
        [a, e, f],
        [a, f, b],
        [b, f, e],
    ];
    let ranges = [(0..triangles.len(), 0.0, 1e-5)];
    assert!(super::closed_volume(&triangles, &ranges, a).is_none());
}

#[test]
fn only_an_edge_that_cannot_collapse_proves_a_shell_open() {
    let mut ir = opened(region_of(&[MAIN, CAVITY]), 1);
    let shells: Vec<ShellId> = ir.geometry.regions[0].stated_shells().cloned().collect();
    assert_eq!(cadmpeg_measure::open_shells(&ir, &shells), vec![&shells[1]]);
    // Each edge becomes one that the measurement can find degenerate on its
    // surface: between one vertex, with no curve.
    for edge in &mut ir.geometry.edges {
        let ends = edge.ends.as_mut().expect("a line edge");
        ends.end = ends.start.clone();
        edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(None, None).expect("no carrier");
    }
    assert_eq!(
        cadmpeg_measure::open_shells(&ir, &shells),
        Vec::<&ShellId>::new()
    );
}

#[test]
fn a_shell_named_twice_is_answered_once() {
    let ir = opened(opened(region_of(&[MAIN, CAVITY]), 1), 0);
    let shells: Vec<ShellId> = ir.geometry.regions[0].stated_shells().cloned().collect();
    assert_eq!(
        cadmpeg_measure::open_shells(&ir, [&shells[1], &shells[0], &shells[1]]),
        vec![&shells[1], &shells[0]]
    );
}

#[test]
fn a_shell_without_a_record_is_not_called_open() {
    let mut ir = opened(region_of(&[MAIN, CAVITY]), 1);
    let shells: Vec<ShellId> = ir.geometry.regions[0].stated_shells().cloned().collect();
    ir.geometry.shells.retain(|shell| shell.id != shells[1]);
    assert_eq!(
        cadmpeg_measure::open_shells(&ir, &shells),
        Vec::<&ShellId>::new()
    );
}
