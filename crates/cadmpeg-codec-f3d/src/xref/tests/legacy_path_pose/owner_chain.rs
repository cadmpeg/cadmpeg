// SPDX-License-Identifier: Apache-2.0
//! Two-element own component paths whose closing chain names local owners.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::appended_records::with_records;
use crate::test_support::assembly_fixture::redirections_json;
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::local_reference;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::own_path_fixture::own_path;
use crate::F3dCodec;

const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
const PLACEMENT: u64 = 10;

fn translation(x: f64) -> [[f64; 4]; 4] {
    let mut rows = crate::xref::IDENTITY_ROWS;
    rows[0][3] = x;
    rows
}

/// The stored `Properties.dat` payload of an assembly document.
fn assembly_properties() -> Vec<u8> {
    let properties = br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut framed = u32::try_from(properties.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    framed.extend(properties);
    framed
}

/// The nested component design with one placement in the component `owner`
/// and one own path of it. Occurrences 401 and 404 place component 201 in the
/// root component 101, and occurrences 402 and 403 place component 301 in 201.
fn nested_document(owner: u64, chain: &[u64]) -> Vec<u8> {
    let mut placement =
        super::super::repeated_target_occurrence_record(ROLE, PLACEMENT, 1, Some(translation(7.0)));
    placement.truncate(placement.len() - local_reference(owner).len());
    placement.extend(local_reference(owner));
    let design = with_records(
        crate::test_support::component_design::nested_local_component_design(&[300]),
        (
            super::super::super::OCCURRENCE_PLACEMENT_TYPE_GUID,
            2,
            "Component",
        ),
        &[(PLACEMENT, placement)],
    );
    let (bulk, meta) = with_records(
        design,
        (
            super::super::super::COMPONENT_PATH_TYPE_GUID,
            0,
            "CommonData",
        ),
        &[(11, own_path(11, ROLE, PLACEMENT, chain, translation(12.0)))],
    );
    f3d_with_breps_design_and_assets(
        &[(
            "BREP.module.smbh",
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        )],
        &bulk,
        &meta,
        &[
            ("Properties.dat", &assembly_properties()),
            (
                "RedirectionsStream.dat",
                redirections_json("root.f3d", &[("part.f3d", ROLE)]).as_bytes(),
            ),
        ],
    )
}

#[test]
fn a_document_marks_the_own_path_that_no_present_chain_equals() {
    const MODULE: u64 = 201;
    const ROOT: u64 = 101;
    for (owner, chain, owned, superseded) in [
        (MODULE, &[401, PLACEMENT][..], true, false),
        (MODULE, &[404, PLACEMENT], true, false),
        (MODULE, &[402, PLACEMENT], true, true),
        (MODULE, &[404, 401, PLACEMENT], true, true),
        (MODULE, &[PLACEMENT], false, true),
        // The record closes in another form, so its chain is not known.
        (MODULE, &[401, PLACEMENT, 21], false, false),
        (ROOT, &[401, PLACEMENT], true, true),
        (ROOT, &[PLACEMENT], false, false),
        // No component has the owner entity.
        (999, &[401, PLACEMENT], true, false),
        (999, &[PLACEMENT], false, false),
    ] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(nested_document(owner, chain)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let native = f3d_native(decoded.ir());
        let [reference] = native.xref_references.as_slice() else {
            panic!("one reference");
        };
        let source = reference.placement_source.as_ref().unwrap();
        assert_eq!(source.owner.as_ref().unwrap().target, owner);
        let current = reference.current_pose.as_ref().map(|pose| pose.superseded);
        let marks = reference
            .owned_poses
            .iter()
            .map(|pose| pose.superseded)
            .collect::<Vec<_>>();
        if owned {
            assert_eq!(
                (current, marks),
                (None, vec![superseded]),
                "{owner} {chain:?}"
            );
        } else {
            assert_eq!(
                (current, marks),
                (Some(superseded), Vec::new()),
                "{owner} {chain:?}"
            );
        }
        assert!(super::super::super::current_pose_matches(reference));
        assert!(super::super::super::owned_poses_match(reference));
    }
}
