// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::validate::design::fixture::{
    arrangement, assert_finding, assert_no_design_finding, design_findings,
};
use cadmpeg_ir::design::configuration::{
    ArrangementKind, DefinitionOverride, FeatureStateOverride, OccurrenceOverride,
    ParameterOverride, PartNumber,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::parameter::LimitsAndFits;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::test_support::design::{document, feature, id, parameter};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

#[test]
fn a_scope_names_an_active_configuration_of_its_own() {
    let mut ir = document();
    ir.design.scopes[0].active_configuration = None;
    assert_finding(
        &ir,
        "design.scope-configurations-states-no-active-configuration",
    );
    let mut ir = document();
    ir.design.scopes[0].active_configuration = Some(id("configuration", "missing"));
    assert_finding(
        &ir,
        "design.scope-active-configuration-no-configuration-scope",
    );
}

#[test]
fn configuration_positions_are_distinct_per_scope() {
    let mut ir = document();
    ir.design.configurations[0].position = Some(0);
    ir.design.configurations[1].position = Some(1);
    assert_no_design_finding(&ir);
    ir.design.configurations[1].position = Some(0);
    assert_finding(&ir, "design.configurations-position-distinct");
}

#[test]
fn configuration_parents_stay_in_one_scope_without_cycles() {
    let mut ir = document();
    ir.design.configurations[0].parent = Some(id("configuration", "large"));
    assert_finding(&ir, "design.configuration-own-ancestor-through-parent");
    let mut ir = document();
    ir.design.configurations[1].parent = Some(id("configuration", "missing"));
    assert_finding(&ir, "design.configuration-parent-no-configuration-design");
}

#[test]
fn overrides_name_what_they_override_and_state_a_field() {
    let mut ir = document();
    ir.design
        .parameters
        .push(parameter("driven", ValueKind::Quantity(Quantity::LENGTH)));
    let overrides = &mut ir.design.configurations[1].overrides;
    overrides
        .parameters
        .insert(id("parameter", "driven"), ParameterOverride::new());
    overrides
        .features
        .insert(feature("extrude"), FeatureStateOverride::new());
    overrides
        .definitions
        .insert(id("definition", "part"), DefinitionOverride::default());
    assert_finding(&ir, "design.override-names-not-defined-expression");
    assert_finding(&ir, "design.override-states-neither-expression-nor-value");
    assert_finding(&ir, "design.feature-state-override-states-no-field");
    assert_finding(&ir, "design.definition-override-states-no-field");
    let mut ir = document();
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    ir.design.configurations[1].overrides.features.insert(
        feature("extrude"),
        FeatureStateOverride {
            suppressed: Some(false),
            ..FeatureStateOverride::new()
        },
    );
    assert_finding(
        &ir,
        "design.override-suppresses-suppression-bound-parameter",
    );
}

#[test]
fn part_number_rules_need_what_they_read() {
    let mut ir = document();
    ir.design.configurations[0].overrides.definitions.insert(
        id("definition", "part"),
        DefinitionOverride {
            part_number: Some(PartNumber::ParentConfigurationName),
            ..DefinitionOverride::default()
        },
    );
    ir.design.configurations[1].overrides.definitions.insert(
        id("definition", "part"),
        DefinitionOverride {
            part_number: Some(PartNumber::DocumentName),
            ..DefinitionOverride::default()
        },
    );
    assert_finding(&ir, "design.part-number-parent-configuration-name-no");
    assert_finding(&ir, "design.part-number-document-name-neither-definition");
}

#[test]
fn arrangements_follow_their_kind_and_configuration() {
    let mut ir = document();
    let mut explode = arrangement("explode", ArrangementKind::Explode);
    explode.overrides.definitions.insert(
        id("definition", "part"),
        DefinitionOverride {
            label: Some("x".to_owned()),
            ..DefinitionOverride::default()
        },
    );
    explode.overrides.features.insert(
        feature("extrude"),
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    ir.design.arrangements.push(explode);
    assert_finding(&ir, "design.arrangement-overrides-hold-definition-entry");
    assert_finding(
        &ir,
        "design.explode-arrangement-states-parameter-feature-override",
    );
    let mut ir = document();
    let mut owned = arrangement("owned", ArrangementKind::Display);
    owned.configuration = Some(id("configuration", "large"));
    ir.design.arrangements.push(owned);
    ir.design
        .arrangements
        .push(arrangement("other", ArrangementKind::Display));
    ir.design.scopes[0].active_arrangements =
        BTreeSet::from([id("arrangement", "owned"), id("arrangement", "other")]);
    assert_finding(&ir, "design.active-arrangements-name-two-arrangements-one");
    ir.design.scopes[0].active_arrangements = BTreeSet::from([id("arrangement", "owned")]);
    assert_finding(&ir, "design.arrangement-configuration-force-configuration");
    ir.design.configurations[0].active_arrangements = BTreeSet::from([id("arrangement", "other")]);
    assert!(design_findings(&ir).is_empty());
}

#[test]
fn parameter_tolerances_need_a_quantity() {
    let mut ir = document();
    let mut text = parameter("text", ValueKind::Text);
    text.tolerance = Some(Tolerance::Basic);
    let mut angle = parameter("angle", ValueKind::Quantity(Quantity::ANGLE));
    angle.tolerance = Some(Tolerance::Fit {
        fit: LimitsAndFits {
            source: Some(cadmpeg_ir::design::parameter::FitStandard::Iso286),
            ..LimitsAndFits::new(
                cadmpeg_core::text::NonBlankString::new("H").unwrap(),
                cadmpeg_ir::design::parameter::FitZone::Hole,
                cadmpeg_core::text::NonBlankString::new("7").unwrap(),
            )
        },
        mate: None,
        deviations: None,
    });
    let mut length = parameter("length", ValueKind::Quantity(Quantity::LENGTH));
    length.tolerance = Some(Tolerance::Deviations(Deviations {
        lower: FiniteReal::new(0.2).unwrap(),
        upper: FiniteReal::new(-0.1).unwrap(),
    }));
    ir.design.parameters.extend([angle, length, text]);
    assert_finding(&ir, "design.parameter-states-tolerance-kind-no-quantity");
    assert_finding(&ir, "design.parameter-states-fit-kind-no-length");
    assert_finding(&ir, "design.parameter-lower-deviation-not-below-upper");
}

fn definition_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut ProductDefinition {
    let definition: ProductDefinitionId = id("definition", key);
    ir.model
        .product_definitions
        .iter_mut()
        .find(|record| record.id == definition)
        .unwrap()
}

fn add_definition(ir: &mut CadIr, key: &str) {
    ir.model.product_definitions.push(ProductDefinition {
        kind: Some(ProductDefinitionKind::Part),
        ..ProductDefinition::new(id("definition", key), Storage::Embedded)
    });
}

fn place_at(ir: &mut CadIr, owner: &str, key: &str, prototype: &str, transform: Option<Transform>) {
    let occurrence = Occurrence::new(
        id("occurrence", key),
        id("definition", prototype),
        transform,
    );
    definition_mut(ir, owner)
        .occurrences
        .push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
}

fn place(ir: &mut CadIr, owner: &str, key: &str, prototype: &str) {
    place_at(ir, owner, key, prototype, None);
}

fn override_definition(ir: &mut CadIr, key: &str) {
    add_definition(ir, key);
    ir.design.configurations[0].overrides.definitions.insert(
        id("definition", key),
        DefinitionOverride {
            label: Some(key.to_owned()),
            ..DefinitionOverride::default()
        },
    );
}

fn fusion() -> CadIr {
    let mut ir = document();
    ir.design.features[0].component = Some(id("definition", "part"));
    ir.design.features[1].component = Some(id("definition", "bracket"));
    override_definition(&mut ir, "bracket");
    ir
}

#[test]
fn a_definition_override_may_state_only_bom_properties() {
    let mut ir = fusion();
    place(&mut ir, "part", "bracket", "bracket");
    let bracket = id("definition", "bracket");
    {
        let stated = ir.design.configurations[0]
            .overrides
            .definitions
            .get_mut(&bracket)
            .unwrap();
        *stated = DefinitionOverride::default();
    }
    assert_finding(&ir, "design.definition-override-states-no-field");
    {
        let stated = ir.design.configurations[0]
            .overrides
            .definitions
            .get_mut(&bracket)
            .unwrap();
        *stated = DefinitionOverride {
            bom_properties: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("Category"),
                "Part".to_owned(),
            )]),
            ..DefinitionOverride::default()
        };
    }
    assert_no_design_finding(&ir);
}

#[test]
fn a_definition_override_names_a_definition_the_scope_spans() {
    let ir = fusion();
    assert_finding(&ir, "design.override-names-no-definition-scope-spans");

    let mut ir = fusion();
    add_definition(&mut ir, "assembly");
    place(&mut ir, "assembly", "root", "part");
    place(&mut ir, "part", "bracket", "bracket");
    assert_no_design_finding(&ir);
    override_definition(&mut ir, "nested");
    place(&mut ir, "bracket", "nested", "nested");
    assert_no_design_finding(&ir);
    override_definition(&mut ir, "foreign");
    place(&mut ir, "assembly", "foreign", "foreign");
    assert_finding(&ir, "design.override-names-no-definition-scope-spans");

    let mut ir = fusion();
    place(&mut ir, "part", "bracket", "bracket");
    assert_no_design_finding(&ir);
    definition_mut(&mut ir, "bracket").storage =
        Storage::External(ExternalDocument::path("bracket.f3d"));
    assert_finding(&ir, "design.override-names-no-definition-scope-spans");

    let mut ir = document();
    override_definition(&mut ir, "other");
    add_definition(&mut ir, "assembly");
    place(&mut ir, "assembly", "root", "part");
    place(&mut ir, "part", "other", "other");
    assert_no_design_finding(&ir);
    let mut ir = document();
    override_definition(&mut ir, "other");
    place(&mut ir, "part", "other", "other");
    assert_no_design_finding(&ir);
    definition_mut(&mut ir, "other").storage = Storage::File {
        document: ExternalDocument::document_id("other"),
        source: None,
    };
    assert_finding(&ir, "design.override-names-no-definition-scope-spans");
}

#[test]
fn a_fusion_root_component_spans_the_components_its_root_occurrences_place() {
    let mut ir = fusion();
    let root = definition_mut(&mut ir, "part");
    root.kind = None;
    root.storage = Storage::File {
        document: ExternalDocument::document_id("design"),
        source: None,
    };
    definition_mut(&mut ir, "bracket").kind = None;
    override_definition(&mut ir, "pin");
    definition_mut(&mut ir, "pin").kind = None;
    let frame = |x: f64| {
        Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
    };
    place_at(&mut ir, "part", "bracket:1", "bracket", frame(10.0));
    place_at(&mut ir, "part", "bracket:2", "bracket", frame(20.0));
    place_at(&mut ir, "bracket", "pin:1", "pin", frame(1.0));
    assert!(definition_mut(&mut ir, "part").is_root());
    assert_no_design_finding(&ir);
    let records = DesignRecords::new(&ir);
    assert_eq!(
        *records.spanned_definitions("test:design:definition#part"),
        BTreeSet::from([
            "test:design:definition#bracket",
            "test:design:definition#part",
            "test:design:definition#pin",
        ])
    );
}

fn unchanged() -> OccurrenceDesign {
    OccurrenceDesign::new()
}

#[test]
fn occurrence_keys_name_occurrences_of_spanned_definitions() {
    const RULE: &str = "design.occurrence-key-owner-not-spanned-scope";
    let quiet = |ir: &CadIr| !design_findings(ir).iter().any(|f| f.rule.as_str() == RULE);
    let mut ir = document();
    add_definition(&mut ir, "assembly");
    add_definition(&mut ir, "bolt");
    place(&mut ir, "part", "own", "bolt");
    place(&mut ir, "assembly", "foreign", "bolt");
    let overrides = &mut ir.design.configurations[0].overrides.occurrences;
    overrides.insert(id("occurrence", "own"), OccurrenceOverride::default());
    ir.design.scopes[0]
        .occurrences
        .insert(id("occurrence", "own"), unchanged());
    assert!(quiet(&ir));
    let overrides = &mut ir.design.configurations[0].overrides.occurrences;
    overrides.insert(id("occurrence", "foreign"), OccurrenceOverride::default());
    assert_finding(&ir, "design.occurrence-key-owner-not-spanned-scope");
    let mut ir = document();
    add_definition(&mut ir, "assembly");
    add_definition(&mut ir, "bolt");
    place(&mut ir, "assembly", "foreign", "bolt");
    ir.design.scopes[0]
        .occurrences
        .insert(id("occurrence", "foreign"), unchanged());
    assert_finding(&ir, "design.occurrence-key-owner-not-spanned-scope");
}

#[test]
fn parameter_override_values_follow_the_parameter_kind() {
    use cadmpeg_ir::design::parameter::ParameterValue;

    let mut ir = document();
    ir.design
        .parameters
        .push(parameter("length", ValueKind::Quantity(Quantity::LENGTH)));
    ir.design.configurations[0].overrides.parameters.insert(
        id("parameter", "length"),
        ParameterOverride {
            value: Some(ParameterValue::Integer(1)),
            ..ParameterOverride::new()
        },
    );
    let has_mismatch = |ir: &CadIr| {
        design_findings(ir)
            .iter()
            .any(|f| f.rule.as_str() == "design.override-value-does-not-follow-kind")
    };
    assert!(has_mismatch(&ir));
    ir.design.configurations[0]
        .overrides
        .parameters
        .get_mut(&id("parameter", "length"))
        .unwrap()
        .value = Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()));
    assert!(!has_mismatch(&ir));
    place(&mut ir, "part", "instance", "part");
    let mut occurrence = unchanged();
    occurrence.parameters.insert(
        id("parameter", "length"),
        ParameterOverride {
            value: Some(ParameterValue::Integer(1)),
            ..ParameterOverride::new()
        },
    );
    ir.design.scopes[0]
        .occurrences
        .insert(id("occurrence", "instance"), occurrence);
    assert!(has_mismatch(&ir));
    ir.design.scopes[0]
        .occurrences
        .get_mut(&id("occurrence", "instance"))
        .unwrap()
        .parameters
        .get_mut(&id("parameter", "length"))
        .unwrap()
        .value = Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()));
    assert!(!has_mismatch(&ir));
    let mut shown = arrangement("shown", ArrangementKind::Positional);
    shown.overrides.parameters.insert(
        id("parameter", "length"),
        ParameterOverride {
            value: Some(ParameterValue::Integer(1)),
            ..ParameterOverride::new()
        },
    );
    ir.design.arrangements.push(shown);
    assert!(has_mismatch(&ir));
    ir.design.arrangements[0]
        .overrides
        .parameters
        .get_mut(&id("parameter", "length"))
        .unwrap()
        .value = Some(ParameterValue::Number(FiniteReal::new(1.0).unwrap()));
    assert!(!has_mismatch(&ir));
}

#[test]
fn a_single_limit_parameter_needs_a_value() {
    let mut ir = document();
    let mut p = parameter("p", ValueKind::Quantity(Quantity::LENGTH));
    p.value = None;
    p.tolerance = Some(Tolerance::SingleLimit(
        cadmpeg_ir::design::parameter::LimitSide::Maximum,
    ));
    ir.design.parameters.push(p);
    assert_finding(&ir, "design.single-limit-tolerance-without-value");
}

#[test]
fn decimals_on_a_parameter_need_a_length_or_angle() {
    let mass = Quantity {
        length: 0,
        mass: 1,
        angle: 0,
        time: 0,
    };
    for kind in [
        ValueKind::Boolean,
        ValueKind::Integer,
        ValueKind::Text,
        ValueKind::Quantity(mass),
    ] {
        let mut ir = document();
        let mut p = parameter("p", kind);
        p.decimals = Some(2);
        ir.design.parameters.push(p);
        assert_finding(&ir, "design.parameter-states-decimals-no-length");
    }
}

#[test]
fn a_parameter_fit_and_its_mate_state_the_other_zone() {
    use cadmpeg_ir::design::parameter::FitZone;
    use cadmpeg_ir::test_support::designation;
    let fit = |fit: FitZone, mate: Option<FitZone>| Tolerance::Fit {
        fit: designation("H", fit),
        mate: mate.map(|zone| designation("G", zone)),
        deviations: None,
    };
    for (own, mate) in [
        (FitZone::Hole, Some(FitZone::Shaft)),
        (FitZone::Shaft, Some(FitZone::Hole)),
        (FitZone::Hole, None),
    ] {
        let mut ir = document();
        let mut bore = parameter("bore", ValueKind::Quantity(Quantity::LENGTH));
        bore.tolerance = Some(fit(own, mate));
        ir.design.parameters.push(bore);
        let findings = design_findings(&ir);
        assert!(
            !findings
                .iter()
                .any(|finding| finding.rule.as_str() == "design.parameter-fit-mate-state-same-zone"),
            "{findings:#?}"
        );
    }
    for zone in [FitZone::Hole, FitZone::Shaft] {
        let mut ir = document();
        let mut bore = parameter("bore", ValueKind::Quantity(Quantity::LENGTH));
        bore.tolerance = Some(fit(zone, Some(zone)));
        ir.design.parameters.push(bore);
        assert_finding(&ir, "design.parameter-fit-mate-state-same-zone");
    }
}
