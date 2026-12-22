// SPDX-License-Identifier: Apache-2.0
//! Solids written under the stated shell roles of a region.

use std::collections::HashSet;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::{solids_of_shells, ShellShape};

use super::write_step_outcome_with_workers;
use crate::loss::StepLossCode;
use crate::options::{RegionShells, ShellRoles, StepSchema, StepWriteOptions};
use crate::test_support::write_context;
use crate::StepCodec;

const MAIN: ShellShape = ShellShape::Box {
    min: [0.0; 3],
    max: [10.0; 3],
    cavity: false,
};
const LUMP: ShellShape = ShellShape::Box {
    min: [20.0; 3],
    max: [23.0; 3],
    cavity: false,
};
const CAVITY: ShellShape = ShellShape::Box {
    min: [4.0; 3],
    max: [6.0; 3],
    cavity: true,
};
const ROUND_CAVITY: ShellShape = ShellShape::SphereCavity {
    center: [5.0; 3],
    radius: 2.0,
};
/// The shell of a second body. A second item makes the parallel path write.
const OTHER_BODY: ShellShape = ShellShape::Box {
    min: [100.0; 3],
    max: [105.0; 3],
    cavity: false,
};
const OTHER_VOLUME: f64 = 125.0;

fn region_of(shapes: &[ShellShape]) -> CadIr {
    solids_of_shells(&[shapes, &[OTHER_BODY]]).expect("shell fixture is admitted")
}

/// The text and the assumption messages of the export, which are equal for
/// one worker and for four.
fn written(ir: &CadIr, roles: Option<ShellRoles>) -> (String, Vec<String>) {
    let options = StepWriteOptions {
        region_shells: roles
            .map(|roles| RegionShells {
                region: ir.geometry.regions[0].id.clone(),
                roles,
            })
            .into_iter()
            .collect(),
        ..StepWriteOptions::default()
    };
    let [serial, parallel] = [1, 4].map(|workers| {
        let mut bytes = Vec::new();
        let outcome = write_step_outcome_with_workers(
            ir,
            &mut bytes,
            StepSchema::Ap214,
            &options,
            HashSet::new(),
            write_context(),
            workers,
        )
        .expect("write");
        let assumed: Vec<String> = outcome
            .losses
            .into_iter()
            .filter(|loss| loss.code == StepLossCode::RegionShellOrderAssumed.kind())
            .map(|loss| loss.message)
            .collect();
        (String::from_utf8(bytes).expect("STEP text"), assumed)
    });
    assert_eq!(serial, parallel);
    serial
}

fn solids(ir: &CadIr, solids: &[&[usize]]) -> ShellRoles {
    let shells: Vec<ShellId> = ir.geometry.regions[0].stated_shells().cloned().collect();
    ShellRoles::Solids(
        solids
            .iter()
            .map(|solid| solid.iter().map(|shell| shells[*shell].clone()).collect())
            .collect(),
    )
}

/// The volume of each region that a reader of `text` finds, smallest first.
/// A region with a shell in the wrong role has no volume.
fn read_volumes(text: &str) -> Vec<f64> {
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(text), &DecodeOptions::default())
        .expect("decode");
    let report = cadmpeg_measure::test_support::round_trip::measured("shell roles", decoded.ir())
        .expect("measured");
    assert_eq!(report.bodies().len(), decoded.ir().geometry.regions.len());
    let mut volumes: Vec<f64> = report
        .bodies()
        .iter()
        .map(|body| {
            let volume = body.volume().as_ref().expect("a body with faces");
            volume
                .measured()
                .unwrap_or_else(|| panic!("{volume:?}"))
                .value()
                .value
                .get()
        })
        .collect();
    volumes.sort_by(f64::total_cmp);
    volumes
}

fn assert_solids(shapes: &[ShellShape], roles: &[&[usize]], expected: &[f64]) {
    let ir = region_of(shapes);
    let (text, assumed) = written(&ir, Some(solids(&ir, roles)));
    assert!(assumed.is_empty(), "{assumed:?}");
    let with_voids = roles.iter().filter(|solid| solid.len() > 1).count();
    assert_eq!(text.matches("BREP_WITH_VOIDS(").count(), with_voids);
    assert_eq!(
        text.matches("MANIFOLD_SOLID_BREP(").count(),
        roles.len() - with_voids + 1
    );
    let mut expected = [expected, &[OTHER_VOLUME]].concat();
    expected.sort_by(f64::total_cmp);
    let volumes = read_volumes(&text);
    assert_eq!(volumes.len(), expected.len(), "{volumes:?}");
    for (volume, expected) in volumes.iter().zip(&expected) {
        assert!((volume - expected).abs() < 1.0e-5, "{volumes:?}");
    }
}

#[test]
fn a_first_main_shell_keeps_the_stated_output() {
    assert_solids(&[MAIN, CAVITY], &[&[0, 1]], &[992.0]);
    let ir = region_of(&[MAIN, CAVITY]);
    assert_eq!(
        written(&ir, Some(solids(&ir, &[&[0, 1]]))),
        written(&ir, None)
    );
}

#[test]
fn a_last_main_shell_is_the_outer_shell() {
    assert_solids(&[CAVITY, MAIN], &[&[1, 0]], &[992.0]);
}

#[test]
fn disjoint_lumps_are_separate_solids() {
    assert_solids(&[MAIN, LUMP], &[&[0], &[1]], &[1000.0, 27.0]);
}

#[test]
fn a_lump_and_a_hollow_lump_are_separate_solids() {
    assert_solids(&[LUMP, CAVITY, MAIN], &[&[0], &[2, 1]], &[27.0, 992.0]);
}

#[test]
fn a_curved_cavity_is_a_void_of_the_last_shell() {
    let sphere = 32.0 / 3.0 * std::f64::consts::PI;
    assert_solids(&[ROUND_CAVITY, MAIN], &[&[1, 0]], &[1000.0 - sphere]);
}

#[test]
fn undecided_roles_keep_the_stated_output_with_one_loss() {
    let ir = region_of(&[CAVITY, MAIN]);
    let (plain, none) = written(&ir, None);
    assert!(none.is_empty());
    let (text, assumed) = written(&ir, Some(ShellRoles::Undecided("a shell is open".into())));
    assert_eq!(text, plain);
    assert_eq!(assumed.len(), 1, "{assumed:?}");
    assert!(assumed[0].ends_with("because a shell is open"));
}

#[test]
fn solids_that_do_not_list_each_shell_once_keep_the_stated_output() {
    let ir = region_of(&[CAVITY, MAIN]);
    let (plain, _) = written(&ir, None);
    let invalid: [&[&[usize]]; 3] = [&[&[1]], &[&[1, 0], &[0]], &[&[1, 0], &[]]];
    for roles in invalid {
        let (text, assumed) = written(&ir, Some(solids(&ir, roles)));
        assert_eq!(text, plain);
        assert_eq!(assumed.len(), 1, "{assumed:?}");
    }
}
