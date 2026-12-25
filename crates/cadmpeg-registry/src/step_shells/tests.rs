// SPDX-License-Identifier: Apache-2.0

use cadmpeg_codec_step::{ShellRoles, StepCodec};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::{solids_of_shells, ShellShape};

use super::{region_shells, MeasuredShell, UncertainShell};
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

/// The solids of the one region of `ir` as positions in its shell list with
/// the assumption they rest on, or why they are undecided.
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

/// The solids of a region whose roles rest on no assumption.
fn roles(ir: &CadIr) -> Result<Vec<Vec<usize>>, String> {
    let (solids, assumed) = stated_roles(ir)?;
    assert_eq!(assumed, None);
    Ok(solids)
}

/// The text of an export and its count of losses with the code `code`.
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

/// The text of an export and its `region-shell-order-assumed` count.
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
    // The first cavity also lies in the box of the outer solid.
    let assumed = assumed.expect("two boxes hold the first cavity");
    assert!(assumed.contains("in the boxes of 2 shells"), "{assumed}");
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
        })
    };
    let solid = |low, high| {
        Ok(MeasuredShell {
            positive: true,
            min: point(low),
            max: point(high),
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
        super::roles(stated, &stated.iter().zip(shells).collect())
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
        // No box, a cavity outside the box, and a cavity that crosses it.
        vec![cavity(1.0, 2.0), uncertain(None)],
        vec![cavity(11.0, 12.0), uncertain(around)],
        vec![cavity(9.0, 12.0), uncertain(around)],
        // Another shell can be the outer one.
        vec![solid(1.0, 2.0), uncertain(around)],
        vec![solid(-1.0, 20.0), uncertain(around), cavity(4.0, 6.0)],
        vec![uncertain(around), uncertain(around), cavity(4.0, 6.0)],
        // No cavity states that the shell is a solid.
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
