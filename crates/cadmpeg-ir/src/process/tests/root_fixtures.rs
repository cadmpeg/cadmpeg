// SPDX-License-Identifier: Apache-2.0
//! Hand-built values of the process root's types, one or more per variant.

use std::collections::BTreeMap;

use super::fixtures::{
    self, feature_id, id, operation_id, parameter, process_expressions, program_id, real, setup_id,
    text,
};
use crate::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
use crate::design::ids::FeatureId;
use crate::design::ids::{ProcessStateId, ToolpathId};
use crate::design::parameter::ParameterValue;
use crate::design::units::{Quantity, ValueKind};
use crate::document::Process;
use crate::process::groups::{ProcessDefinition, ProcessOwner, ProcessParameter};
use crate::process::state::{ProcessBase, ProcessContent, ProcessState, ProcessStateOf};
use crate::process::toolpath::{Toolpath, ToolpathContent};
use crate::transform::Transform;

pub(super) fn process_parameters() -> Vec<ProcessParameter> {
    vec![
        ProcessParameter {
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            value: Some(ParameterValue::Number(real(2.5))),
            ..ProcessParameter::new(
                parameter(1),
                ProcessOwner::Operation(operation_id(1)),
                text("stepdown"),
                ProcessDefinition::Expression(process_expressions().remove(0)),
            )
        },
        ProcessParameter {
            value: Some(ParameterValue::Number(real(12.0))),
            ..ProcessParameter::new(
                parameter(2),
                ProcessOwner::Setup(setup_id(1)),
                text("stockZHigh"),
                ProcessDefinition::Computed,
            )
        },
        ProcessParameter {
            kind: Some(ValueKind::Text),
            ..ProcessParameter::new(
                parameter(3),
                ProcessOwner::Program(program_id(1)),
                text("creo:29"),
                ProcessDefinition::Computed,
            )
        },
    ]
}

pub(super) fn toolpath_id(key: u32) -> ToolpathId {
    id("toolpath", key)
}

pub(super) fn toolpaths() -> Vec<Toolpath> {
    vec![
        Toolpath {
            feature: Some(feature_id(1)),
            configuration: Some(id("configuration", 1)),
            ..Toolpath::new(
                toolpath_id(1),
                operation_id(1),
                EvaluationStatus::Current,
                ToolpathContent::Motions {
                    frame: Transform::identity(),
                    motions: fixtures::motions(),
                },
            )
        },
        Toolpath::new(
            toolpath_id(2),
            operation_id(2),
            EvaluationStatus::Stale,
            ToolpathContent::Native(text("toolpath-2")),
        ),
    ]
}

pub(super) fn state_id(key: u32) -> ProcessStateId {
    id("process-state", key)
}

fn state_delta() -> StateDelta {
    StateDelta {
        owners: BTreeMap::from([
            (id("body", 1), Some(id("product-definition", 1))),
            (id("body", 2), None),
        ]),
        members: BTreeMap::from([(id("occurrence", 1), None)]),
        ..StateDelta::default()
    }
}

pub(super) fn process_contents() -> Vec<ProcessContent> {
    vec![
        ProcessContent {
            base: ProcessBase::State(state_id(2)),
            delta: state_delta(),
        },
        ProcessContent {
            base: ProcessBase::Design(StateBase::Empty),
            delta: StateDelta::default(),
        },
    ]
}

pub(super) fn process_states() -> Vec<ProcessState> {
    let mut contents = process_contents();
    vec![
        ProcessState {
            configuration: Some(id("configuration", 1)),
            content: Some(contents.remove(0)),
            ..ProcessState::new(
                state_id(1),
                ProcessStateOf::After(operation_id(1)),
                EvaluationStatus::Current,
            )
        },
        ProcessState {
            content: Some(contents.remove(0)),
            ..ProcessState::new(
                state_id(2),
                ProcessStateOf::Stock(setup_id(1)),
                EvaluationStatus::Current,
            )
        },
        ProcessState {
            feature: Some(id::<FeatureId>("feature", 9)),
            ..ProcessState::new(
                state_id(3),
                ProcessStateOf::Removal(operation_id(2)),
                EvaluationStatus::Stale,
            )
        },
    ]
}

pub(crate) fn processes() -> Vec<Process> {
    vec![
        Process::default(),
        Process {
            setups: fixtures::setups(),
            operations: fixtures::operations(),
            features: fixtures::machining_features(),
            groups: fixtures::process_groups(),
            tools: fixtures::tools(),
            presets: fixtures::presets(),
            machines: fixtures::machines(),
            programs: fixtures::programs(),
            parameters: process_parameters(),
            toolpaths: toolpaths(),
            states: process_states(),
        },
    ]
}
