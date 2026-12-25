// SPDX-License-Identifier: Apache-2.0
//! The losses of mesh bodies.

use std::io::{Cursor, Write};

use crate::loss::F3dLossCode;

fn report() -> cadmpeg_ir::codec::DecodeBody {
    cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {})
}

/// Whether `report` has one loss, `code`, whose message holds `part`.
#[track_caller]
fn assert_one(report: &cadmpeg_ir::codec::DecodeBody, code: F3dLossCode, part: &str) {
    let [loss] = report.losses.as_slice() else {
        panic!("one loss: {:?}", report.losses);
    };
    assert_eq!(loss.code, code.kind());
    assert!(loss.message.contains(part), "{}", loss.message);
}

#[test]
fn a_mesh_body_whose_container_is_absent_names_the_container() {
    let mut bodies = Vec::new();
    let mut failed = Vec::new();
    let mut report = report();
    super::super::collect_mesh_outcome(
        &mut bodies,
        &mut report,
        &mut failed,
        crate::design::decode::mesh::MeshContainerOutcome::Missing {
            entry_name: "absent.paramesh".into(),
        },
    )
    .unwrap();
    assert_one(
        &report,
        F3dLossCode::MeshContainerMissing,
        "`absent.paramesh`",
    );
    assert!(bodies.is_empty() && failed.is_empty());
}

#[test]
fn an_unread_mesh_attribute_domain_is_one_loss_each() {
    use crate::paramesh::MeshAttributeDomain;
    for (domain, addressing) in [
        (MeshAttributeDomain::Corner, "triangle corners"),
        (MeshAttributeDomain::Triangle, "triangles"),
        (MeshAttributeDomain::Vertex, "vertices"),
    ] {
        let mut report = report();
        super::super::report_unresolved_mesh_attributes(
            &mut report,
            &std::collections::BTreeMap::from([(domain, 2)]),
        );
        assert_one(
            &report,
            F3dLossCode::MeshAttributeNotTransferred,
            &format!("2 mesh attribute channel(s) addressing {addressing} "),
        );
    }
}

#[test]
fn an_unreadable_type_table_leaves_out_the_meshes_of_the_design_streams() {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
    for (name, contents) in [
        ("BulkStream", &[0_u8; 32][..]),
        ("MetaStream", &[1, 2, 3][..]),
    ] {
        archive
            .start_file(
                format!("FusionAssetName[Active]/Design1/{name}.dat"),
                stored,
            )
            .unwrap();
        archive.write_all(contents).unwrap();
    }
    let archive = archive.finish().unwrap().into_inner();
    let mut report = report();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let count = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            super::super::project_inline_meshes(
                ctx,
                scan,
                &mut ir,
                &mut crate::native::F3dNative::default(),
                &mut report,
            )
        })
    })
    .unwrap();
    assert_eq!(count, 0);
    assert!(ir.model.tessellations.is_empty());
    assert_one(
        &report,
        F3dLossCode::MeshInlineUndecoded,
        "the meshes of the Design streams could not be decoded",
    );
}
