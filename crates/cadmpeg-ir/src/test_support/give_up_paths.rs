// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `integration_tests::give_up` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::design::configuration::ParameterOverride;
use crate::design::expr::Expression;
use crate::design::ids::ParameterId;
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::units::ValueKind;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use crate::test_support::design::{document, id, parameter};
use crate::CadIr;
use std::collections::{BTreeMap, BTreeSet};

pub fn placing_a_bolt(expression: Expression) -> CadIr {
    let mut ir = document();
    let part: ProductDefinitionId = id("definition", "part");
    let bolt: ProductDefinitionId = id("definition", "bolt");
    let occurrence: OccurrenceId = id("occurrence", "bolt");
    ir.model.product_definitions.push(ProductDefinition {
        kind: Some(ProductDefinitionKind::Part),
        ..ProductDefinition::new(bolt.clone(), Storage::Embedded)
    });
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part)
        .expect("the fixture's part")
        .occurrences
        .push(occurrence.clone());
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence.clone(), bolt.clone(), None));
    let mut length = parameter("length", ValueKind::Boolean);
    length.scope = bolt.clone();
    let length_id: ParameterId = length.id.clone();
    ir.design.parameters.push(length);
    ir.design.scopes.push(DesignScope {
        definition: bolt,
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == part)
        .expect("the fixture's scope")
        .occurrences
        .insert(
            occurrence,
            OccurrenceDesign {
                configuration: None,
                arrangements: Vec::new(),
                grounded: None,
                flexible: None,
                parameters: BTreeMap::from([(
                    length_id,
                    ParameterOverride {
                        expression: Some(expression),
                        value: None,
                    },
                )]),
            },
        );
    ir.finalize();
    ir
}
