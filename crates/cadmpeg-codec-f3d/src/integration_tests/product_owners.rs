// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh_and_protein_with_generated_base_feature;

#[test]
fn product_history_owner_survives_two_component_archive_merge() {
    let component = f3d_with_smbh_and_protein_with_generated_base_feature(
        &synthetic_geometry_with_history_smbh(),
    );
    let root = f3d_without_brep(
        "owner-root",
        "root.f3d",
        &[("left.f3d", XREF_ROLE), ("right.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("left.f3d", &component),
            ("right.f3d", &component),
        ],
    );
    let decoded = decode(archive);
    let model = &decoded.ir().model;
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    let mut owners = std::collections::BTreeSet::new();
    for scope in &native.design_parameter_scopes {
        assert_eq!(
            scope.product_owner,
            Some(crate::records::feature::owner::DesignScopeOwner::Document)
        );
        let stream = crate::ids::native_stream(&scope.id).expect("scope stream");
        let member = crate::ids::document_prefix(stream)
            .strip_suffix('@')
            .expect("member scope");
        let owner = model
            .product_definitions
            .iter()
            .find(|definition| {
                crate::ids::member_definition_key(definition.id.as_str()) == Some(member)
            })
            .expect("member feature owner");
        owners.insert(&owner.id);
    }
    assert_eq!(owners.len(), 2);
    assert_valid(&decoded);
}

#[test]
fn root_sketch_owner_follows_document_membership() {
    use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
    use crate::test_support::zip_fixture::f3d_with_smbh_and_protein_with_generated_sketch_dimension;

    let document =
        f3d_with_smbh_and_protein_with_generated_sketch_dimension(&synthetic_geometry_smbh());
    let standalone = decode(document.clone());
    let [scope] = standalone.ir().design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(scope.definition, crate::tree::file_root_id());
    let [sketch] = standalone.ir().design.sketches.as_slice() else {
        panic!("one sketch");
    };
    assert_eq!(sketch_components(standalone.ir(), sketch), [None]);
    assert_valid(&standalone);

    let root = f3d_without_brep("owner-root", "root.f3d", &[("member.f3d", XREF_ROLE)]);
    let archive = f3z_archive(
        "root.f3d",
        &[("root.f3d", &root), ("member.f3d", &document)],
    );
    let merged = decode(archive);
    let design = &merged.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch");
    };
    assert_eq!(sketch_components(merged.ir(), sketch), [None]);
    let [scope] = design.scopes.as_slice() else {
        panic!("one design scope");
    };
    assert_eq!(
        crate::ids::member_definition_key(scope.definition.as_str()),
        Some("member.f3d")
    );
    assert!(merged
        .ir()
        .model
        .occurrences
        .iter()
        .any(|occurrence| occurrence.prototype == scope.definition));
    assert_valid(&merged);
}

/// The component of each feature of the one scope that holds `sketch`.
fn sketch_components<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    sketch: &cadmpeg_ir::design::ops::sketch::Sketch,
) -> Vec<Option<&'a cadmpeg_ir::ids::ProductDefinitionId>> {
    ir.design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Sketch(id) if *id == sketch.id
            )
        })
        .map(|feature| feature.component.as_ref())
        .collect()
}
