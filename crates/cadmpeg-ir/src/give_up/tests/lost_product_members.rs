// SPDX-License-Identifier: Apache-2.0
//! What a give-up leaves of a definition's representations and factory, and
//! of a feature's driver (§3.3, §5.10, §8.1).

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::{assert_closed, feature, lose, seed};
use crate::document::CadIr;
use crate::topology::Unstated;

#[test]
fn a_feature_whose_driver_is_lost_loses_it_and_is_marked() {
    let operation = || json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}});
    let mut ir = CadIr::empty();
    let driver = feature("driver", operation());
    let mut driven = feature("driven", operation());
    driven.driven_by = Some(crate::design::feature::Driver::Feature(driver.id.clone()));
    ir.design.features.extend([driver.clone(), driven.clone()]);
    let outcome = lose(&mut ir, &seed("design", "features", driver.id.as_str()));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    driven.driven_by = None;
    driven.unstated = Some(Unstated::Members);
    assert_eq!(ir.design.features, [driven]);
    assert_closed(&ir, driver.id.as_str(), &outcome);
}

#[test]
fn a_definition_keeps_the_representation_and_the_row_that_name_a_lost_record() {
    use crate::design::refs::ConfigurationRef;
    use crate::products::{
        GeneratedFrom, ListedContent, Occurrence, ProductDefinition, Representation,
        RepresentationContent, RepresentationRef, Storage,
    };

    let text = |text: &str| cadmpeg_core::text::NonBlankString::new(text).unwrap();
    let definition = |name: &str| {
        ProductDefinition::new(
            format!("test:model:product#{name}").try_into().unwrap(),
            Storage::Embedded,
        )
    };
    let mut ir = crate::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let factory = definition("factory");
    let mut part = definition("part");
    part.bodies.push(body.clone());
    part.generated_from = Some(GeneratedFrom {
        definition: Some(factory.id.clone()),
        configuration: Some(ConfigurationRef::Named(text("M8"))),
    });
    part.representations = Some(vec![Representation {
        name: text("MODEL"),
        content: Some(RepresentationContent::Listed(ListedContent {
            bodies: vec![body.clone()],
            features: Vec::new(),
            occurrences: Vec::new(),
        })),
        native_ref: None,
    }]);
    let shown = Some(RepresentationRef::Named(text("MODEL")));
    part.default_representation.clone_from(&shown);
    let mut placed = Occurrence::new(
        "test:model:occurrence#part".to_owned().try_into().unwrap(),
        part.id.clone(),
        None,
    );
    placed.representation = Some(RepresentationRef::Named(text("MODEL")));
    let part_id = part.id.clone();
    ir.model.product_definitions.extend([part, factory]);
    ir.model.occurrences.push(placed.clone());

    let factory = definition("factory").id;
    for lost in [
        seed("geometry", "bodies", body.as_str()),
        seed("model", "product_definitions", factory.as_str()),
    ] {
        let outcome = lose(&mut ir, &lost);
        assert!(outcome.marked.contains(part_id.as_str()), "{outcome:?}");
    }
    let part = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == part_id)
        .unwrap();
    assert_eq!(part.unstated, Some(Unstated::Members));
    let representations = part.representations.as_ref().unwrap();
    assert_eq!(representations[0].name.as_str(), "MODEL");
    assert_eq!(representations[0].content, None);
    assert_eq!(part.default_representation, shown);
    assert_eq!(
        part.generated_from,
        Some(GeneratedFrom {
            definition: None,
            configuration: Some(ConfigurationRef::Named(text("M8"))),
        })
    );
    assert_eq!(ir.model.occurrences, [placed]);
}

#[test]
fn a_representation_whose_rule_names_a_lost_occurrence_keeps_its_name() {
    use crate::products::{
        MemberAction, MemberRule, Occurrence, ProductDefinition, Representation,
        RepresentationContent, RepresentationMember, Storage,
    };

    let part = ProductDefinition::new(
        "test:model:product#part".to_owned().try_into().unwrap(),
        Storage::Embedded,
    );
    let lost: crate::ids::OccurrenceId =
        "test:model:occurrence#part".to_owned().try_into().unwrap();
    let mut assembly = ProductDefinition::new(
        "test:model:product#assembly".to_owned().try_into().unwrap(),
        Storage::Embedded,
    );
    assembly.occurrences.push(lost.clone());
    let path = cadmpeg_core::json!([{"occurrence": {"kind": "occurrence", "value": lost}}]);
    assembly.representations = Some(vec![Representation {
        name: cadmpeg_core::text::NonBlankString::new("light").unwrap(),
        content: Some(RepresentationContent::Members(MemberRule {
            unlisted: Some(MemberAction::Include),
            members: vec![RepresentationMember {
                path: json::from_value(path).unwrap(),
                action: MemberAction::Exclude,
            }],
        })),
        native_ref: None,
    }]);
    let mut ir = CadIr::empty();
    ir.model
        .occurrences
        .push(Occurrence::new(lost.clone(), part.id.clone(), None));
    let mut after = assembly.clone();
    ir.model.product_definitions.extend([assembly, part]);
    lose(&mut ir, &seed("model", "occurrences", lost.as_str()));
    after.occurrences.clear();
    after.unstated = Some(Unstated::Members);
    after.representations.as_mut().unwrap()[0].content = None;
    assert!(ir.model.product_definitions.contains(&after), "{ir:?}");
}

#[test]
fn a_member_whose_row_is_lost_keeps_its_factory() {
    use crate::design::refs::ConfigurationRef;
    use crate::products::{GeneratedFrom, ProductDefinition, Storage};
    use crate::validate::design::fixture;

    let mut ir = fixture::document();
    let factory = ir.model.product_definitions[0].id.clone();
    let row: crate::features::ConfigurationId = fixture::id("configuration", "large");
    let mut member = ProductDefinition::new(
        "test:model:product#member".to_owned().try_into().unwrap(),
        Storage::Embedded,
    );
    member.generated_from = Some(GeneratedFrom {
        definition: Some(factory.clone()),
        configuration: Some(ConfigurationRef::Local(row.clone())),
    });
    ir.model.product_definitions.push(member.clone());
    lose(&mut ir, &seed("design", "configurations", row.as_str()));
    member.unstated = Some(Unstated::Members);
    member.generated_from = Some(GeneratedFrom {
        definition: Some(factory),
        configuration: None,
    });
    assert!(ir.model.product_definitions.contains(&member), "{ir:?}");
}

/// A body that only a lost stored state held takes the list that names it; an
/// id that the document never held stays in its list (§8.1).
#[test]
fn a_list_that_names_a_body_only_a_lost_state_held_is_lost() {
    use crate::design::evaluation::{StateBase, StateContent, StateDelta};
    use crate::products::{ListedContent, Representation, RepresentationContent};
    use crate::validate::design::fixture;

    let mut ir = fixture::document();
    let stored: crate::ids::BodyId = fixture::id("body", "stored");
    let absent: crate::ids::BodyId = fixture::id("body", "absent");
    let mut record = ir.geometry.bodies[0].clone();
    record.id = stored.clone();
    let mut delta = StateDelta::default();
    delta.records.bodies.push(record);
    ir.design.evaluations[0].content = Some(StateContent {
        base: StateBase::Empty,
        delta,
    });
    let evaluation = ir.design.evaluations[0].id.clone();
    let list = |body: crate::ids::BodyId| Representation {
        name: cadmpeg_core::text::NonBlankString::new(body.as_str()).unwrap(),
        content: Some(RepresentationContent::Listed(ListedContent {
            bodies: vec![body],
            features: Vec::new(),
            occurrences: Vec::new(),
        })),
        native_ref: None,
    };
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == ir.design.evaluations[0].scope)
        .unwrap();
    part.representations = Some(vec![list(stored.clone()), list(absent.clone())]);
    let mut expected = part.clone();
    let outcome = lose(&mut ir, &seed("design", "evaluations", evaluation.as_str()));
    assert!(outcome.marked.contains(expected.id.as_str()), "{outcome:?}");
    expected.unstated = Some(Unstated::Members);
    expected.representations.as_mut().unwrap()[0].content = None;
    assert!(ir.model.product_definitions.contains(&expected), "{ir:?}");
}
