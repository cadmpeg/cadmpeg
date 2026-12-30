// SPDX-License-Identifier: Apache-2.0
//! Hand-built values of the design root's types, one or more per variant.

use crate::test_support::design_root::{
    constructions, feature, feature_definitions, features, frame, id, length, native_options,
    selections,
};
use std::collections::{BTreeMap, BTreeSet};

use super::fixtures::{
    self, container, entity_refs, name_entries, name_tables, occurrence_path, real, record_refs,
    text,
};
use crate::brep::Topology;
use crate::design::configuration::{
    Arrangement, ArrangementAppearance, ArrangementKind, ArrangementMove, ArrangementRef,
    DefinitionOverride, DesignConfiguration, FeatureStateOverride, MaterialOverride, MaterialRef,
    NestedArrangement, OccurrenceOverride, Overrides, ParameterOverride, PartNumber,
};
use crate::design::construction::kinds;
use crate::design::container::{Container, Folder, OrderedKind, Rollback, UnorderedKind};
use crate::design::dimension::Dimension;
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::nested_override::{NestedOverride, RepresentationRef};
use crate::design::ops::body::TransformStep;
use crate::design::ops::sheet_metal::{BendAllowance, BendSpec, RadiusSide, SheetMetalRule};
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::parameter::{
    DesignParameter, Deviations, DimensionDisplay, ParameterDefinition, ParameterOwner,
    ParameterValue, Tolerance,
};
use crate::design::refs::{ConfigurationRef, Member, Position};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::spreadsheet::Spreadsheet;
use crate::design::spreadsheet::{
    CellAddress, SpreadsheetCell, SpreadsheetDimension, SpreadsheetRange,
};
use crate::design::units::{Quantity, ValueKind};
use crate::document::Design;
use crate::scalar::Fraction;
use crate::transform::Transform;

pub(super) fn folders() -> Vec<Folder> {
    vec![
        Folder {
            name: Some("Holes".to_owned()),
            ..Folder::new(1, 3)
        },
        Folder::new(0, 0),
    ]
}

pub(super) fn containers() -> Vec<Container> {
    vec![
        Container::Ordered {
            name: None,
            id: container(1),
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(feature(1)), Member::Container(container(2))],
            folders: folders(),
            rollback: Some(Rollback::Before(Member::Container(container(2)))),
            placement: None,
        },
        Container::Ordered {
            name: None,
            id: container(2),
            kind: OrderedKind::Body,
            members: Vec::new(),
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: Some(frame()),
        },
        Container::Unordered {
            name: None,
            id: container(3),
            kind: UnorderedKind::GeometricalSet,
            members: BTreeSet::from([Member::Feature(feature(5)), Member::Feature(feature(6))]),
        },
        Container::Unordered {
            name: None,
            id: container(4),
            kind: UnorderedKind::Group,
            members: BTreeSet::new(),
        },
        Container::Ordered {
            name: None,
            id: container(5),
            kind: OrderedKind::GeometricalSet,
            members: vec![Member::Feature(feature(7))],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
    ]
}

pub(super) fn state_deltas() -> Vec<StateDelta> {
    let mut path = occurrence_path();
    path.0.truncate(1);
    vec![
        StateDelta::default(),
        StateDelta {
            removed: record_refs(),
            names: entity_refs()
                .into_iter()
                .zip([Some(name_entries().remove(0)), None].into_iter().cycle())
                .collect(),
            owners: BTreeMap::from([
                (id("body", 1), Some(id("product-definition", 1))),
                (id("body", 2), None),
            ]),
            members: BTreeMap::from([
                (id("occurrence", 1), Some(id("product-definition", 2))),
                (id("occurrence", 2), None),
            ]),
            instance_bodies: BTreeMap::from([
                (occurrence_path(), Some(vec![id("body", 3)])),
                (path.clone(), None),
            ]),
            poses: BTreeMap::from([
                (occurrence_path(), Some(Transform::identity())),
                (path, None),
            ]),
            ..StateDelta::new(Topology::default())
        },
    ]
}

pub(super) fn evaluations() -> Vec<Evaluation> {
    vec![
        Evaluation {
            configuration: Some(id("configuration", 1)),
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: state_deltas().remove(1),
            }),
            native_ref: Some(crate::ids::Identity::new("sldprt:native:pmark#1").unwrap()),
            ..Evaluation::new(
                id("evaluation", 1),
                id("product-definition", 1),
                crate::design::refs::Evaluated::State(Position::After(Member::Feature(feature(1)))),
                EvaluationStatus::Current,
            )
        },
        Evaluation::new(
            id("evaluation", 2),
            id("product-definition", 1),
            crate::design::refs::Evaluated::Tool(feature(2)),
            EvaluationStatus::Stale,
        ),
    ]
}

pub(super) fn current_states() -> Vec<CurrentState> {
    vec![
        CurrentState {
            bodies: vec![id("body", 1), id("body", 2)],
            poses: BTreeMap::from([(occurrence_path(), Transform::identity())]),
            native_ref: Some(crate::ids::Identity::new("f3d:native:state#3").unwrap()),
            ..CurrentState::new(
                Position::After(Member::Feature(feature(3))),
                EvaluationStatus::Current,
            )
        },
        CurrentState::new(Position::Start(container(1)), EvaluationStatus::Failed),
    ]
}

pub(super) fn parameter_overrides() -> Vec<ParameterOverride> {
    vec![
        ParameterOverride {
            expression: fixtures::expressions().pop(),
            value: Some(ParameterValue::Number(real(10.0))),
            ..ParameterOverride::new()
        },
        ParameterOverride {
            value: Some(ParameterValue::Text("A".to_owned())),
            ..ParameterOverride::new()
        },
    ]
}

pub(super) fn occurrence_designs() -> Vec<OccurrenceDesign> {
    vec![
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Named(text("Large"))),
            arrangements: arrangement_refs(),
            grounded: Some(true),
            flexible: Some(false),
            parameters: BTreeMap::from([(id("parameter", 1), parameter_overrides().remove(0))]),
            ..OccurrenceDesign::new()
        },
        OccurrenceDesign::new(),
    ]
}

pub(super) fn design_scopes() -> Vec<DesignScope> {
    vec![
        DesignScope {
            definition: id("product-definition", 1),
            roots: vec![container(1)],
            active_configuration: Some(id("configuration", 1)),
            active_arrangements: BTreeSet::from([id("arrangement", 1), id("arrangement", 2)]),
            occurrences: BTreeMap::from([(id("occurrence", 1), occurrence_designs().remove(0))]),
            current: current_states(),
            unproduced: BTreeSet::from([id("body", 8), id("body", 9)]),
            unstated: None,
        },
        DesignScope {
            definition: id("product-definition", 2),
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::default(),
            unstated: None,
        },
    ]
}

pub(super) fn feature_state_overrides() -> Vec<FeatureStateOverride> {
    vec![
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
        FeatureStateOverride {
            definition: Some(feature_definitions().remove(0)),
            ..FeatureStateOverride::new()
        },
    ]
}

pub(super) fn nested_overrides() -> Vec<NestedOverride> {
    vec![
        NestedOverride {
            transform: Some(Transform::identity()),
            suppressed: Some(false),
            visible: Some(false),
            representation: Some(RepresentationRef::Named(text("Simplified"))),
            ..NestedOverride::new(occurrence_path())
        },
        NestedOverride::new(occurrence_path()),
    ]
}

pub(super) fn occurrence_overrides() -> Vec<OccurrenceOverride> {
    vec![
        OccurrenceOverride {
            suppressed: Some(true),
            visible: Some(false),
            representation: Some(RepresentationRef::Full),
            transform: Some(Transform::identity()),
            configuration: Some(ConfigurationRef::Local(id("configuration", 3))),
            prototype: Some(id("product-definition", 3)),
            grounded: Some(true),
            flexible: Some(true),
            nested: nested_overrides(),
            ..OccurrenceOverride::new()
        },
        OccurrenceOverride::default(),
    ]
}

pub(super) fn definition_overrides() -> Vec<DefinitionOverride> {
    vec![
        DefinitionOverride {
            source_name: Some("bracket-large".to_owned()),
            label: Some("Bracket".to_owned()),
            description: Some("Large bracket".to_owned()),
            part_number: Some(PartNumber::ConfigurationName),
            title: Some("Bracket".to_owned()),
            bom_properties: BTreeMap::from([(text("Category"), "Part".to_owned())]),
            ..DefinitionOverride::new()
        },
        DefinitionOverride::default(),
    ]
}

pub(super) fn overrides() -> Vec<Overrides> {
    vec![
        Overrides {
            parameters: BTreeMap::from([(id("parameter", 1), parameter_overrides().remove(1))]),
            features: BTreeMap::from([(feature(1), feature_state_overrides().remove(0))]),
            occurrences: BTreeMap::from([(id("occurrence", 1), occurrence_overrides().remove(0))]),
            definitions: BTreeMap::from([(
                id("product-definition", 1),
                definition_overrides().remove(0),
            )]),
            ..Overrides::new()
        },
        Overrides::default(),
    ]
}

pub(super) fn material_refs() -> Vec<MaterialRef> {
    vec![
        MaterialRef::Material(id("physical-material", 1)),
        MaterialRef::Named(text("Steel")),
    ]
}

pub(super) fn material_overrides() -> Vec<MaterialOverride> {
    vec![
        MaterialOverride {
            target: Some(selections().remove(0)),
            ..MaterialOverride::new(material_refs().remove(0))
        },
        MaterialOverride::new(material_refs().remove(1)),
    ]
}

pub(super) fn design_configurations() -> Vec<DesignConfiguration> {
    vec![
        DesignConfiguration {
            name: cadmpeg_core::text::NonBlankString::new("Large".to_owned()),
            parent: Some(id("configuration", 2)),
            comment: Some("The large size".to_owned()),
            active_arrangements: BTreeSet::from([id("arrangement", 1)]),
            materials: material_overrides(),
            native_ref: Some(crate::ids::Identity::new("sldprt:native:configuration#1").unwrap()),
            ..DesignConfiguration::new(
                id("configuration", 1),
                id("product-definition", 1),
                overrides().remove(0),
            )
        },
        DesignConfiguration {
            name: cadmpeg_core::text::NonBlankString::new("Default".to_owned()),
            ..DesignConfiguration::new(
                id("configuration", 2),
                id("product-definition", 1),
                Overrides::default(),
            )
        },
    ]
}

pub(super) fn arrangement_appearances() -> Vec<ArrangementAppearance> {
    vec![
        ArrangementAppearance {
            appearance: Some(super::super::configuration::InstanceAppearance {
                appearance: id("appearance", 1),
                precedence: crate::design::configuration::AppearancePrecedence::Outer,
            }),
            transparency: Some(Fraction::new(0.25).unwrap()),
            ..ArrangementAppearance::new(occurrence_path())
        },
        ArrangementAppearance::new(occurrence_path()),
    ]
}

pub(super) fn arrangement_moves() -> Vec<ArrangementMove> {
    vec![
        ArrangementMove {
            occurrences: vec![occurrence_path()],
            ..ArrangementMove::new(TransformStep::Translate {
                direction: fixtures::direction_constructions().remove(0),
                distance: Some(Dimension::Literal(length(25.0))),
            })
        },
        ArrangementMove::new(TransformStep::Rotate {
            axis: constructions::<kinds::Axis>(fixtures::axis_value(), fixtures::axis_value())
                .remove(0),
            angle: Some(Dimension::Parameter(id("parameter", 1))),
        }),
    ]
}

pub(super) fn arrangement_refs() -> Vec<ArrangementRef> {
    vec![
        ArrangementRef::Local(id("arrangement", 1)),
        ArrangementRef::Named(text("Exploded")),
    ]
}

pub(super) fn nested_arrangements() -> Vec<NestedArrangement> {
    arrangement_refs()
        .into_iter()
        .map(|arrangement| NestedArrangement {
            path: occurrence_path(),
            arrangement,
        })
        .collect()
}

pub(super) fn arrangements() -> Vec<Arrangement> {
    vec![
        Arrangement {
            name: Some(text("Display State-1")),
            kind: Some(ArrangementKind::Display),
            configuration: Some(id("configuration", 1)),
            appearances: arrangement_appearances(),
            moves: arrangement_moves(),
            nested: nested_arrangements(),
            native_ref: Some(crate::ids::Identity::new("sldprt:native:display-state#1").unwrap()),
            ..Arrangement::new(
                id("arrangement", 1),
                id("product-definition", 1),
                overrides().remove(0),
            )
        },
        Arrangement {
            name: Some(text("Explode1")),
            kind: Some(ArrangementKind::Explode),
            ..Arrangement::new(
                id("arrangement", 2),
                id("product-definition", 1),
                Overrides::default(),
            )
        },
    ]
}

pub(super) fn parameter_definitions() -> Vec<ParameterDefinition> {
    vec![
        ParameterDefinition::Expression(fixtures::expressions().remove(0)),
        ParameterDefinition::Driven,
        ParameterDefinition::Unset,
    ]
}

pub(super) fn deviations() -> Deviations {
    Deviations {
        lower: real(-0.1),
        upper: real(0.2),
    }
}

pub(super) fn design_parameters() -> Vec<DesignParameter> {
    vec![
        DesignParameter {
            owner: Some(ParameterOwner::Feature(feature(1))),
            name: Some(text("D1")),
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            unit: Some(fixtures::mm()),
            value: Some(ParameterValue::Number(real(10.0))),
            display: Some(DimensionDisplay::Radius),
            tolerance: Some(Tolerance::Deviations(deviations())),
            comment: Some("Depth".to_owned()),
            native_options: native_options(),
            source_settings: NativeOptions::from([(
                crate::codec_name!("f3d:favorite"),
                NativeOption::Bool(Dimension::Literal(true)),
            )]),
            native_ref: Some(crate::ids::Identity::new("sldprt:native:dimension#1").unwrap()),
            ..DesignParameter::new(
                id("parameter", 1),
                id("product-definition", 1),
                parameter_definitions().remove(0),
            )
        },
        DesignParameter {
            kind: Some(ValueKind::Text),
            ..DesignParameter::new(
                id("parameter", 2),
                id("product-definition", 1),
                ParameterDefinition::Driven,
            )
        },
    ]
}

pub(super) fn spreadsheets() -> Vec<Spreadsheet> {
    let address = |row, col| CellAddress::new(row, col).unwrap();
    vec![
        Spreadsheet::new(
            id("spreadsheet", 1),
            vec![
                SpreadsheetCell {
                    address: address(2, 2),
                    parameter: id("parameter", 1),
                },
                SpreadsheetCell {
                    address: address(2, 3),
                    parameter: id("parameter", 2),
                },
            ],
            vec![SpreadsheetDimension {
                index: std::num::NonZeroU32::new(28).unwrap(),
                pixels: 120,
            }],
            vec![SpreadsheetDimension {
                index: std::num::NonZeroU32::new(2).unwrap(),
                pixels: 30,
            }],
            vec![SpreadsheetRange::new(address(2, 2), address(3, 2)).unwrap()],
            Some(crate::ids::Identity::new("fcstd:native:object#Spreadsheet").unwrap()),
        )
        .unwrap(),
        Spreadsheet::new(
            id("spreadsheet", 2),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap(),
    ]
}

pub(super) fn sheet_metal_rules() -> Vec<SheetMetalRule> {
    vec![
        SheetMetalRule {
            name: Some(text("Default")),
            thickness: Some(Dimension::Parameter(id("parameter", 1))),
            allowance: Some(BendAllowance::KFactor(Dimension::Literal(real(0.44)))),
            native_options: native_options(),
            native_ref: Some(crate::ids::Identity::new("f3d:native:rule#1").unwrap()),
            ..SheetMetalRule::new(
                id("sheet-metal-rule", 1),
                id("product-definition", 1),
                BendSpec {
                    radius: Some(Dimension::Literal(
                        crate::scalar::NonNegativeLength::new(1.5).unwrap(),
                    )),
                    radius_side: Some(RadiusSide::Inside),
                    ..BendSpec::new()
                },
            )
        },
        SheetMetalRule::new(
            id("sheet-metal-rule", 2),
            id("product-definition", 1),
            BendSpec::new(),
        ),
    ]
}

pub(crate) fn designs() -> Vec<Design> {
    let records = crate::test_support::scope_records::scope_records("1", "1", "1", "1");
    vec![
        Design::default(),
        Design {
            scopes: design_scopes(),
            containers: containers(),
            features: features(),
            parameters: design_parameters(),
            spreadsheets: spreadsheets(),
            sheet_metal_rules: sheet_metal_rules(),
            configurations: design_configurations(),
            arrangements: arrangements(),
            evaluations: evaluations(),
            welds: records.welds,
            cable_routes: records.cable_routes,
            motion_studies: records.motion_studies,
            motion_traces: records.motion_traces,
            contact_sets: records.contact_sets,
            configuration_rules: records.configuration_rules,
            names: name_tables().remove(1),
            ..crate::design::ops::tests::sketch::sketch_arenas()
        },
    ]
}
