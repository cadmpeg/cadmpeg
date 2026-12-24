// SPDX-License-Identifier: Apache-2.0
//! The losses of a STEP write count each design record, and a CADIR JSON
//! rewrite keeps them.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, Publication};
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterProgramId, PublicationId};
use cadmpeg_ir::design::program::{ParameterProgram, ProgramBody};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::CadIr;

use crate::test_support::exchange::written_with_messages;

fn frame() -> String {
    r#"{
        "after": [{
            "kind": "fixed",
            "value": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
        }],
        "inputs": [],
        "kind": "frame",
        "resolved": {
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
            "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
            "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}
        },
        "resolved_in": {}
    }"#
    .to_string()
}

fn joint_feature() -> cadmpeg_ir::design::feature::Feature {
    let frame = frame();
    serde_json::from_str(&format!(
        r#"{{
            "id": "test:model:feature#hinge",
            "definition": {{
                "operation": {{
                    "kind": "joint",
                    "value": {{
                        "connectors": [{frame}, {frame}],
                        "kind": {{"kind": "concentric"}},
                        "native_options": {{}},
                        "source_settings": {{}}
                    }}
                }}
            }}
        }}"#
    ))
    .expect("design joint")
}

fn configuration(
    name: &str,
    position: u32,
    scope: cadmpeg_ir::ids::ProductDefinitionId,
) -> DesignConfiguration {
    DesignConfiguration {
        id: ConfigurationId::mint(format!("test:model:configuration#{name}")).unwrap(),
        scope,
        name: None,
        position: Some(position),
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        unstated: None,
        native_ref: None,
    }
}

#[test]
fn each_design_record_is_counted_also_through_cadir_json() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let definition = ir.model.product_definitions[0].id.clone();
    ir.design.scopes.push(DesignScope {
        definition: definition.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.features.push(joint_feature());
    ir.design
        .configurations
        .push(configuration("one", 0, definition.clone()));
    ir.design
        .configurations
        .push(configuration("two", 1, definition.clone()));
    ir.design.programs.push(ParameterProgram {
        id: ParameterProgramId::mint("test:model:program#sizes").unwrap(),
        scope: definition.clone(),
        owner: None,
        stage: None,
        name: None,
        body: ProgramBody::Neutral(Vec::new()),
    });
    ir.design.publications.push(Publication {
        id: PublicationId::mint("test:model:publication#mount").unwrap(),
        scope: definition,
        name: cadmpeg_core::nonblank_literal!("Mount"),
        target: None,
    });

    let (direct, losses) = written_with_messages(&ir);
    let joint = losses
        .iter()
        .find(|loss| loss.contains("joint(s) were not represented"))
        .cloned();
    assert_eq!(
        joint.as_deref(),
        Some("1 joint(s) were not represented in STEP")
    );
    for (arena, count) in [
        ("scopes", 1),
        ("configurations", 2),
        ("programs", 1),
        ("publications", 1),
    ] {
        assert_eq!(
            losses
                .iter()
                .filter(
                    |loss| loss.contains(&format!("`design.{arena}`: {count} record(s) omitted"))
                )
                .count(),
            1,
            "{arena}: {losses:?}"
        );
    }
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("design feature(s)")),
        "{losses:?}"
    );

    let saved = CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
    assert_eq!(saved.design.configurations.len(), 2);
    let (through_json, json_losses) = written_with_messages(&saved);
    assert_eq!(direct, through_json);
    assert_eq!(losses, json_losses);
}
