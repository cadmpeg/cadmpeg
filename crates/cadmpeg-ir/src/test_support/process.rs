// SPDX-License-Identifier: Apache-2.0
//! A process document that breaks no part 10 rule, and the builders of its
//! records.

use std::collections::BTreeMap;
use std::fmt::Debug;

use cadmpeg_core::text::NonBlankString;

use super::design;
use crate::design::dimension::{Dimension, ParamRef, ParameterRef, RefTarget};
use crate::design::evaluation::{EvaluationStatus, StateBase, StateDelta};
use crate::design::names::{NativeName, NativeNameValue};
use crate::design::parameter::ParameterValue;
use crate::design::selection::{Anchor, OccurrencePath, PathStep, Picks, Selection, StepRef};
use crate::design::units::{Quantity, ValueKind};
use crate::document::CadIr;
use crate::process::feature::{MachiningFeature, MachiningFeatureClass};
use crate::process::groups::{
    GroupKind, ProcessDefinition, ProcessGroup, ProcessOwner, ProcessParameter,
};
use crate::process::limits::{Height, HeightFrom, HeightRole};
use crate::process::operation::{
    DrillingClass, GeometryRole, GeometrySource, MillingClass, ModifierKind, Operation,
    OperationClass, OperationKind, ProcessGeometry, Tooling,
};
use crate::process::settings::{CycleSettings, HoleDepth};
use crate::process::setup::{Program, ProgramOutput, ProgramStep, Setup, Step, WorkpieceSetup};
use crate::process::state::{ProcessBase, ProcessContent, ProcessState, ProcessStateOf};
use crate::process::stock::Wcs;
use crate::process::tool::{Cutter, Machine, NcNumbers, Preset, Tool, ToolClass, ToolPocket};
use crate::process::toolpath::{Motion, Toolpath, ToolpathContent};
use crate::process::{Choice, ProcessDimension, WorkpieceSelection};
use crate::products::Occurrence;
use crate::scalar::FiniteReal;
use crate::transform::Transform;

pub fn id<T>(kind: &str, key: &str) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:process:{kind}#{key}")).unwrap()
}

pub fn text(value: &str) -> NonBlankString {
    NonBlankString::new(value).unwrap()
}

pub fn native(value: &str) -> NativeName {
    NativeName {
        codec: crate::codec_id!("f3d"),
        value: NativeNameValue::Text(text(value)),
    }
}

pub fn constant<T>(value: T) -> Choice<T> {
    Choice {
        value: Some(value),
        ..Choice::new()
    }
}

pub fn lit<T>(value: T) -> ProcessDimension<T> {
    Dimension::Literal(value)
}

pub fn unread<O: crate::design::selection::MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Current, Picks::Unread)
}

pub fn workpiece_selection(workpiece: Option<u32>) -> WorkpieceSelection {
    WorkpieceSelection {
        workpiece,
        ..WorkpieceSelection::new(unread())
    }
}

pub fn machining(key: &str, class: OperationClass) -> Operation {
    Operation::new(
        id("operation", key),
        OperationKind::Machining { class, phase: None },
        native(key),
        crate::test_support::empty_technology(),
    )
}

fn opaque_ids() -> NcNumbers {
    NcNumbers::new()
}

pub fn tool(key: &str, class: ToolClass) -> Tool {
    Tool::new(
        id("tool", key),
        class,
        native(key),
        opaque_ids(),
        Cutter {
            diameter: None,
            corner_radius: None,
            flute_length: None,
            overall_length: None,
            shank_diameter: None,
            tip_diameter: None,
            thread_pitch: None,
            tip_angle: None,
            taper_angle: None,
            flutes: None,
            hand: None,
        },
        None,
    )
}

pub fn parameter(key: &str, owner: ProcessOwner) -> ProcessParameter {
    ProcessParameter {
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        value: Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap())),
        ..ProcessParameter::new(
            id("parameter", key),
            owner,
            text(key),
            ProcessDefinition::Computed,
        )
    }
}

pub fn state(key: &str, of: ProcessStateOf, base: ProcessBase) -> ProcessState {
    ProcessState {
        content: Some(ProcessContent {
            base,
            delta: StateDelta::default(),
        }),
        ..ProcessState::new(id("state", key), of, EvaluationStatus::Current)
    }
}

pub fn document() -> CadIr {
    let mut ir = design::document();
    let process = &mut ir.process;
    process.setups.push(Setup {
        steps: vec![
            Step::Operation(id("operation", "mill")),
            Step::Folder {
                name: Some("holes".to_owned()),
                steps: vec![Step::Operation(id("operation", "dogbone"))],
            },
        ],
        workpieces: vec![WorkpieceSetup::new(unread())],
        machine: Some(id("machine", "1")),
        ..Setup::new(
            id("setup", "1"),
            design::id("definition", "part"),
            Wcs::new(),
        )
    });
    let mut mill = machining("mill", OperationClass::Milling(MillingClass::Side));
    mill.tooling = Some(Tooling::Preset(id("preset", "1")));
    mill.features = vec![id("feature", "hole")];
    mill.groups = vec![id("group", "method")];
    mill.geometry = vec![ProcessGeometry::new(
        GeometryRole::Machine,
        GeometrySource::Selection(vec![workpiece_selection(Some(0))]),
    )];
    mill.heights = BTreeMap::from([(
        HeightRole::Bottom,
        Height {
            from: Some(constant(HeightFrom::Geometry)),
            offset: Some(Dimension::Parameter(
                crate::design::dimension::ParamRef::Process(id("parameter", "depth")),
            )),
            ..Height::new()
        },
    )]);
    let mut drill = machining("drill", OperationClass::Drilling(DrillingClass::Drilling));
    drill.tooling = Some(Tooling::Tool(id("tool", "1")));
    drill.heights = BTreeMap::from([(
        HeightRole::Bottom,
        Height {
            from: Some(constant(HeightFrom::Wcs)),
            ..Height::new()
        },
    )]);
    drill.cycle = Some(CycleSettings {
        depth: Some(HoleDepth {
            tip_through: Some(lit(true)),
            ..HoleDepth::new(None)
        }),
        ..CycleSettings::new(None, None, None, None, None)
    });
    let mut dogbone = machining("dogbone", OperationClass::Unclassified);
    dogbone.kind = OperationKind::Modifier {
        modifier: ModifierKind::Dogbone,
        inputs: vec![id("operation", "drill")],
    };
    process.operations = vec![dogbone, drill, mill];
    process.features.push(MachiningFeature::new(
        id("feature", "hole"),
        MachiningFeatureClass::RoundHole,
        native("hole"),
    ));
    process
        .groups
        .push(ProcessGroup::new(id("group", "method"), GroupKind::Method));
    process.tools.push(tool("1", ToolClass::FlatEndmill));
    process.presets.push(Preset {
        tool: Some(id("tool", "1")),
        ..Preset::new(
            id("preset", "1"),
            opaque_ids(),
            crate::test_support::empty_technology(),
        )
    });
    process.machines.push(Machine {
        pockets: vec![ToolPocket {
            tool: id("tool", "1"),
            nc: opaque_ids(),
        }],
        ..Machine::new(id("machine", "1"))
    });
    process.programs.push(Program {
        steps: vec![ProgramStep::Setup(id("setup", "1"))],
        machine: Some(id("machine", "1")),
        ..Program::new(id("program", "1"), ProgramOutput::new())
    });
    process.parameters.push(parameter(
        "depth",
        ProcessOwner::Operation(id("operation", "mill")),
    ));
    process.toolpaths.push(Toolpath::new(
        id("toolpath", "mill"),
        id("operation", "mill"),
        EvaluationStatus::Current,
        ToolpathContent::Motions {
            frame: Transform::default(),
            motions: Vec::<Motion>::new(),
        },
    ));
    process.states = vec![
        state(
            "after-mill",
            ProcessStateOf::After(id("operation", "mill")),
            ProcessBase::State(id("state", "stock")),
        ),
        state(
            "stock",
            ProcessStateOf::Stock(id("setup", "1")),
            ProcessBase::Design(StateBase::Current(design::after("fillet"))),
        ),
    ];
    ir
}

pub fn place_pin(ir: &mut CadIr) {
    let mut pin = ir.model.product_definitions[0].clone();
    pin.id = design::id("definition", "pin");
    pin.bodies.clear();
    pin.occurrences = vec![design::id("occurrence", "nested")];
    ir.model.product_definitions[0].occurrences = vec![design::id("occurrence", "pin")];
    ir.model.product_definitions.push(pin);
    let occurrence = |key: &str| {
        Occurrence::new(
            design::id("occurrence", key),
            design::id("definition", "pin"),
            None,
        )
    };
    ir.model.occurrences.push(occurrence("nested"));
    ir.model.occurrences.push(occurrence("pin"));
    ir.design.parameters.push(design::parameter(
        "width",
        ValueKind::Quantity(Quantity::LENGTH),
    ));
}

pub fn width_through(occurrence: &str) -> ParamRef {
    ParamRef::Design(ParameterRef {
        through: Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            design::id("occurrence", occurrence),
        ))])),
        ..ParameterRef::new(RefTarget::Parameter(design::id("parameter", "width")))
    })
}
