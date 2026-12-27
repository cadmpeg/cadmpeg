// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::{ArenaClass, ContentScope};
use serde_json::Map;

use crate::validate::design::fixture::{assert_finding, assert_no_design_finding, design_findings};
use cadmpeg_ir::design::construction::{AxisValue, Construction};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, OperationFamily};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::{ArenaName, CadIr, ScopeViolation};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::design::{configuration, document, feature, id, unresolved};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::NativeRecord;

const SCOPE_RULES: [&str; 3] = [
    "design.scope-holds-class-without-required-class",
    "design.scope-excluded-arena-holds-records",
    "design.scope-excluded-class-referenced-another-arena",
];

fn scope_findings(ir: &CadIr) -> Vec<(String, String)> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| SCOPE_RULES.contains(&finding.rule.as_str()))
        .inspect(|finding| assert_eq!(finding.severity, Severity::Error))
        .map(|finding| (finding.rule.as_str().to_owned(), finding.message))
        .collect()
}

fn reported(violations: &[ScopeViolation]) -> Vec<(String, String)> {
    violations
        .iter()
        .map(|violation| {
            let rule = match violation {
                ScopeViolation::Unmet { .. } => SCOPE_RULES[0],
                ScopeViolation::Populated { .. } => SCOPE_RULES[1],
                ScopeViolation::Referenced { .. } => SCOPE_RULES[2],
            };
            (rule.to_owned(), violation.to_string())
        })
        .collect()
}

#[test]
fn each_breach_of_the_scope_is_its_own_finding() {
    let mut ir = document();
    ir.model
        .solver_settings
        .push(cadmpeg_ir::physics::solver::SolverSettings {
            id: cadmpeg_ir::ids::SolverSettingsId::mint("test:model:solver#hinge").unwrap(),
            solver: "physx".to_owned(),
            schema: "PhysxJointAPI".to_owned(),
            target: cadmpeg_ir::physics::solver::SolverTarget::Joint {
                joint: id("feature", "hinge"),
            }
            .into(),
            values: BTreeMap::new(),
        });
    ir.set_scope(ContentScope::geometry());
    let violations = ir.scope_violations();
    let mut expected = populated(&[
        "design.scopes",
        "design.containers",
        "design.features",
        "design.configurations",
        "design.evaluations",
    ]);
    expected.extend(referenced(ArenaClass::Design, &["solver_settings"]));
    assert_eq!(violations, expected);
    assert_eq!(scope_findings(&ir), reported(&violations));

    ir.set_scope(ContentScope::container().with(ArenaClass::Design, true));
    let violations = ir.scope_violations();
    let mut expected = vec![ScopeViolation::Unmet {
        held: ArenaClass::Design,
        required: ArenaClass::Model,
    }];
    expected.extend(populated(&[
        "bodies",
        "regions",
        "shells",
        "faces",
        "loops",
        "coedges",
        "edges",
        "vertices",
        "points",
        "surfaces",
        "curves",
        "product_definitions",
        "solver_settings",
    ]));
    expected.extend(referenced(
        ArenaClass::Model,
        &[
            "design.scopes",
            "design.configurations",
            "design.evaluations",
        ],
    ));
    assert_eq!(violations, expected);
    assert_eq!(scope_findings(&ir), reported(&violations));
}

fn populated(arenas: &[&str]) -> Vec<ScopeViolation> {
    arenas
        .iter()
        .map(|arena| ScopeViolation::Populated {
            arena: ArenaName::parse(arena).unwrap(),
        })
        .collect()
}

fn referenced(class: ArenaClass, arenas: &[&str]) -> Vec<ScopeViolation> {
    arenas
        .iter()
        .map(|arena| ScopeViolation::Referenced {
            class,
            arena: ArenaName::parse(arena).unwrap(),
        })
        .collect()
}

#[test]
fn design_identities_are_unique() {
    let mut ir = document();
    ir.design
        .features
        .push(unresolved("fillet", OperationFamily::Fillet));
    assert_finding(&ir, "design.record-id-not-unique-among-design");
}

#[test]
fn a_design_record_shares_no_id_with_a_model_record() {
    let mut ir = document();
    let mut shared = configuration("shared", None);
    shared.id = id("definition", "part");
    ir.design.configurations.push(shared);
    assert_finding(&ir, "design.record-id-shared-another-arena");
}

fn linked_datum(record: &str, link: &str) -> Feature {
    let mut datum = unresolved("datum", OperationFamily::Datum);
    datum.native_ref = Some(cadmpeg_ir::ids::Identity::new(record).unwrap());
    datum.definition.operation = FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Axis(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(AxisValue {
                origin: FinitePoint3::new(Point3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                })
                .unwrap(),
                direction: UnitVector3::Z_AXIS,
            }),
            resolved_in: BTreeMap::new(),
        }),
        link: Some(Link {
            source: None,
            document: None,
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: Some(cadmpeg_ir::ids::Identity::new(link).unwrap()),
        }),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    datum
}

#[test]
fn a_datum_link_native_ref_resolves() {
    let mut ir = document();
    ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"));
    ir.design.features.push(linked_datum(
        "sldprt:native:feature#missing",
        "sldprt:native:link#missing",
    ));
    assert_finding(&ir, "design.native-ref-does-not-resolve");

    let (record, link) = ("sldprt:native:feature#0", "sldprt:native:link#0");
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            [record, link]
                .into_iter()
                .map(|id| NativeRecord::new(Identity::new(id).unwrap(), Map::new()).unwrap())
                .collect(),
        );
    ir.native.finalize();
    ir.design.features.pop();
    ir.design.features.push(linked_datum(record, link));
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.insert(0, Member::Feature(feature("datum")));
    assert_no_design_finding(&ir);
}

#[test]
fn a_design_native_ref_to_a_missing_record_in_a_held_namespace_is_reported() {
    let mut ir = document();
    ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"));
    let mut feature = unresolved("missing-native", OperationFamily::Datum);
    feature.native_ref =
        Some(cadmpeg_ir::ids::Identity::new("sldprt:native:feature#missing").unwrap());
    ir.design.features.push(feature);
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "design.native-ref-does-not-resolve"
            && finding.message.contains("sldprt:native:feature#missing")
    }));
}

#[test]
fn a_design_native_ref_with_no_held_namespace_is_reported() {
    let mut ir = document();
    let mut feature = unresolved("external-native", OperationFamily::Datum);
    feature.native_ref =
        Some(cadmpeg_ir::ids::Identity::new("usd:native:feature#external").unwrap());
    ir.design.features.push(feature);
    assert!(design_findings(&ir)
        .iter()
        .any(|finding| finding.rule.as_str() == "design.native-ref-does-not-resolve"));
}

#[test]
fn design_ids_have_a_known_scope_qualifier() {
    let mut ir = document();
    let mut record = unresolved("qualified", OperationFamily::Datum);
    record.id =
        cadmpeg_ir::design::ids::FeatureId::mint("test:missing@design:feature#qualified").unwrap();
    ir.design.features.push(record);
    let findings = crate::validate::validate_neutral(&ir).unwrap().findings;
    assert!(findings
        .iter()
        .any(|f| f.rule.as_str() == "products.entity-id-scope-key-names-no-file"));
    ir.design.features.pop();
    ir.design
        .features
        .push(unresolved("qualified", OperationFamily::Datum));
    let findings = crate::validate::validate_neutral(&ir).unwrap().findings;
    assert!(!findings
        .iter()
        .any(|f| f.rule.as_str() == "products.entity-id-scope-key-names-no-file"));

    let mut file = cadmpeg_ir::products::ProductDefinition::new(
        "test:model:product-definition#pin".try_into().unwrap(),
        cadmpeg_ir::products::Storage::File {
            document: cadmpeg_ir::products::ExternalDocument::default(),
            source: Some(cadmpeg_ir::document::SourceMeta::classified(
                cadmpeg_core::dialect::DialectLayers::of(
                    cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                        "test:root"
                    )),
                ),
                BTreeMap::new(),
            )),
        },
    );
    file.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    ir.model.product_definitions.push(file);
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    let mut held = unresolved("held", OperationFamily::Datum);
    held.id = cadmpeg_ir::design::ids::FeatureId::mint("test:pin@design:feature#held").unwrap();
    ir.design.features.push(held);
    let findings = crate::validate::validate_neutral(&ir).unwrap().findings;
    assert!(!findings
        .iter()
        .any(|f| f.rule.as_str() == "products.entity-id-scope-key-names-no-file"));
}

#[test]
fn design_ids_do_not_share_native_record_ids() {
    let mut ir = document();
    let record = unresolved("native-collision", OperationFamily::Datum);
    let shared = record.id.as_str().to_owned();
    ir.design.features.push(record);
    let has_collision = |ir: &CadIr| {
        design_findings(ir)
            .iter()
            .any(|f| f.rule.as_str() == "design.record-id-shared-native-record")
    };
    assert!(!has_collision(&ir));
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sldprt"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(Identity::new(&shared).unwrap(), Map::new()).unwrap()],
        );
    ir.native.finalize();
    assert!(has_collision(&ir));
}
