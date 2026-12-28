// SPDX-License-Identifier: Apache-2.0
//! Part 10, Scope and linkage: decode sets (§2.2, §3.1, §8.1).

use crate::validate::products::tests::found;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::source_fidelity::SourceFidelity;
use cadmpeg_ir::test_support::root_file_source;
use cadmpeg_ir::ExternalDocument;

fn definition(id: &str) -> ProductDefinitionId {
    id.try_into().unwrap()
}

fn decode_set(occurrence: &str) -> CadIr {
    let mut ir = CadIr::decoded(root_file_source());
    let mut root = ProductDefinition::root(
        definition("test:model:product-definition#root"),
        ExternalDocument::default(),
    );
    root.occurrences
        .push("test:model:occurrence#pin".try_into().unwrap());
    let mut pin = ProductDefinition::new(
        definition("test:model:product-definition#pin"),
        Storage::File {
            document: ExternalDocument::default(),
            source: Some(root_file_source()),
        },
    );
    pin.occurrences.push(occurrence.try_into().unwrap());
    let part = ProductDefinition::new(
        definition("test:pin@model:product-definition#part"),
        Storage::Embedded,
    );
    ir.model.product_definitions = vec![pin, root, part];
    ir.model.occurrences = vec![
        Occurrence::new(
            OccurrenceId::try_from(occurrence.to_owned()).unwrap(),
            definition("test:pin@model:product-definition#part"),
            None,
        ),
        Occurrence::new(
            "test:model:occurrence#pin".try_into().unwrap(),
            definition("test:model:product-definition#pin"),
            None,
        ),
    ];
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

#[test]
fn a_qualified_scope_begins_with_the_key_of_a_file_definition() {
    const RULE: &str = "products.entity-id-scope-key-names-no-file";
    assert_eq!(found(&decode_set("test:pin@model:occurrence#a"), RULE), []);
    for key in ["bolt", "root"] {
        let id = format!("test:{key}@model:occurrence#a");
        let mut ir = decode_set("test:pin@model:occurrence#a");
        ir.model.occurrences[0].id = id.as_str().try_into().unwrap();
        assert_eq!(found(&ir, RULE), [(Severity::Error, Some(id))]);
    }
}

#[test]
fn records_of_a_component_file_carry_its_key() {
    const RULE: &str = "products.component-record-scope-unqualified";
    assert_eq!(found(&decode_set("test:pin@model:occurrence#a"), RULE), []);
    assert_eq!(
        found(&decode_set("test:model:occurrence#a"), RULE),
        [(Severity::Error, Some("test:model:occurrence#a".to_owned()))]
    );
}

fn with_design_and_topology(feature: &str, region: &str) -> CadIr {
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::scope::DesignScope;

    let mut ir = decode_set("test:pin@model:occurrence#a");
    let pin = definition("test:model:product-definition#pin");
    let timeline = "test:pin@design:container#timeline";
    ir.design.scopes.push(DesignScope {
        definition: pin.clone(),
        roots: vec![timeline.try_into().unwrap()],
        active_configuration: None,
        active_arrangements: std::collections::BTreeSet::new(),
        occurrences: std::collections::BTreeMap::new(),
        current: Vec::new(),
        unproduced: std::collections::BTreeSet::new(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: timeline.try_into().unwrap(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature.try_into().unwrap())],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    let body: cadmpeg_ir::ids::BodyId = "test:pin@model:body#b".try_into().unwrap();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|row| row.id == pin)
        .unwrap()
        .bodies
        .push(body.clone());
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        region.try_into().unwrap(),
        body,
        Vec::new(),
    ));
    ir
}

#[test]
fn features_and_topology_of_a_component_file_carry_its_key() {
    const RULE: &str = "products.component-record-scope-unqualified";
    let qualified =
        with_design_and_topology("test:pin@design:feature#301", "test:pin@model:region#r");
    assert_eq!(found(&qualified, RULE), []);
    let unqualified = with_design_and_topology("test:design:feature#301", "test:model:region#r");
    assert_eq!(
        found(&unqualified, RULE),
        [
            (Severity::Error, Some("test:design:feature#301".to_owned())),
            (Severity::Error, Some("test:model:region#r".to_owned())),
        ]
    );
}

#[test]
fn a_subdivision_surface_of_a_component_file_carries_its_key() {
    const RULE: &str = "products.component-record-scope-unqualified";
    let mut ir = with_design_and_topology("test:pin@design:feature#301", "test:pin@model:region#r");
    let shell: cadmpeg_ir::ids::ShellId = "test:pin@model:shell#s".try_into().unwrap();
    let region = &mut ir.geometry.regions[0];
    region.push_shell(shell.clone());
    let mut shell = cadmpeg_ir::topology::Shell::new(shell, region.id.clone());
    shell.members.push(cadmpeg_ir::topology::ShellMember::Subd {
        id: "test:model:subd#cage".try_into().unwrap(),
    });
    ir.geometry.shells.push(shell);
    assert_eq!(
        found(&ir, RULE),
        [(Severity::Error, Some("test:model:subd#cage".to_owned()))]
    );
}

fn digest_findings(ir: &CadIr, key: &str) -> Vec<Finding> {
    let mut fidelity = SourceFidelity::new(Sha256Digest::digest(&[]));
    fidelity
        .file_digests
        .insert(definition(key), Sha256Digest::digest(&[1]));
    let mut findings = Vec::new();
    super::check_file_digests(ir, &fidelity, &mut findings);
    findings
}

#[test]
fn file_digests_name_component_files_only() {
    let ir = decode_set("test:pin@model:occurrence#a");
    assert!(digest_findings(&ir, "test:model:product-definition#pin").is_empty());
    for (key, rule) in [
        (
            "test:model:product-definition#root",
            "products.file-digest-of-root",
        ),
        (
            "test:pin@model:product-definition#part",
            "products.file-digest-of-no-file",
        ),
        (
            "test:model:product-definition#missing",
            "products.file-digest-of-no-definition",
        ),
    ] {
        let findings = digest_findings(&ir, key);
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].severity, Severity::Error);
        assert_eq!(findings[0].entity.as_deref(), Some(key));
        assert_eq!(findings[0].rule.as_str(), rule, "{findings:#?}");
    }
}
