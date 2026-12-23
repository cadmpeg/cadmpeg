// SPDX-License-Identifier: Apache-2.0
//! The `superseded` mark of the native current pose of a local occurrence.

use cadmpeg_core::serde_erase::json;

use crate::records::xref::XrefCurrentPose;
use crate::test_support::appended_records::with_records;
use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::component_design::nested_local_component_design;
use crate::test_support::local_reference;
use crate::test_support::native_fixture::{f3d_native, update_f3d_native};

/// The component that `CHILD` places, and an occurrence of it in the module.
const CHILD_COMPONENT: u64 = 300;
const CHILD: u64 = 402;
/// The two occurrences of the module in the root component.
const MODULES: [u64; 2] = [401, 404];
const PATH: u64 = 900;

/// A component path of `CHILD` with the closing occurrence chain `chain`.
fn child_path(chain: &[u64]) -> Vec<u8> {
    let mut bytes = 3_u32.to_le_bytes().to_vec();
    bytes.extend(b"000");
    bytes.extend(PATH.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(2_u32.to_le_bytes());
    for record in [CHILD_COMPONENT, CHILD] {
        bytes.extend(local_reference(record));
        bytes.extend(1_u32.to_le_bytes());
    }
    bytes.extend([0, 1]);
    bytes.extend(u32::try_from(chain.len()).unwrap().to_le_bytes());
    for &record in chain.iter().chain(&[3, 6]) {
        bytes.extend(local_reference(record));
    }
    bytes
}

fn decoded(chain: &[u64]) -> cadmpeg_ir::CadIr {
    let (bulk, meta) = with_records(
        nested_local_component_design(&[300]),
        (crate::xref::COMPONENT_PATH_TYPE_GUID, 0, "CommonData"),
        &[(PATH, child_path(chain))],
    );
    super::decode(f3d_with_breps_and_design(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
    ))
    .ir()
    .clone()
}

fn child_pose(ir: &cadmpeg_ir::CadIr) -> XrefCurrentPose {
    f3d_native(ir)
        .design_component_occurrences
        .iter()
        .find(|occurrence| u64::from(occurrence.record_index) == CHILD)
        .and_then(|occurrence| occurrence.current_pose.clone())
        .expect("the path names the child")
}

fn pose_findings(ir: &cadmpeg_ir::CadIr) -> usize {
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, ir)
            .unwrap()
            .iter()
            .filter(|finding| finding.message.contains("current pose does not match"))
            .count()
    })
}

#[test]
fn a_local_current_pose_from_before_a_move_into_a_component_is_marked() {
    for (chain, superseded) in [
        (&[CHILD][..], true),
        (&[MODULES[0], CHILD], false),
        (&[MODULES[1], CHILD], false),
        // A chain that names no occurrence carrier cannot be followed.
        (&[9, CHILD], false),
        (&[], false),
    ] {
        let ir = decoded(chain);
        let pose = child_pose(&ir);
        assert_eq!(pose.superseded, superseded, "{chain:?}");
        let wire = json::to_value(&pose).unwrap();
        assert_eq!(wire.get("superseded").is_some(), superseded, "{chain:?}");
        assert_eq!(pose_findings(&ir), 0, "{chain:?}");
    }
}

#[test]
fn validation_refuses_the_mark_on_a_pose_without_a_chain_to_its_occurrence() {
    for (chain, findings) in [(&[CHILD][..], 0), (&[CHILD, 9], 1), (&[], 1)] {
        let mut ir = decoded(chain);
        update_f3d_native(&mut ir, |native| {
            for occurrence in &mut native.design_component_occurrences {
                if let Some(pose) = &mut occurrence.current_pose {
                    pose.superseded = true;
                }
            }
        });
        assert_eq!(pose_findings(&ir), findings, "{chain:?}");
    }
}
