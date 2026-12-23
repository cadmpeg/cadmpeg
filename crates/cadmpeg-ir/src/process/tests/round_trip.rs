// SPDX-License-Identifier: Apache-2.0
//! Every process type, written, read back strictly, and written again; the
//! two texts are equal.

use super::fixtures::{
    self, axis_construction, box_point, choices, constant, dims, feature_id, frame_construction,
    group_id, length, lengths, machine_id, operation_id, parameter, point_constructions, preset_id,
    process_expressions, program_id, setup_id, text, tool_id, uuid,
};
use crate::design::units::UnitSymbol;
use crate::process::cycle::{CycleReturn, PlaneAxis};
use crate::process::feature::MachiningFeatureClass;
use crate::process::groups::{GroupKind, ProcessDefinition, ProcessOwner};
use crate::process::limits::{
    AxialFrom, AxialRole, HeightFrom, HeightRole, LimitPoint, RadialLimit, RadiusRole,
};
use crate::process::operation::{
    DrillingClass, GeometryCombine, GeometryRole, MillingClass, ModifierKind, OperationClass,
    OperationKind, Phase, Tooling, TurningClass,
};
use crate::process::settings::{
    LeadAlong, LeadAngleFrom, Leads, PlungeKind, ProbeAt, RetractPolicy,
};
use crate::process::setup::{AxisClass, JobKind};
use crate::process::state::ProcessStateOf;
use crate::process::stock::{BoxSide, StockRule, WcsOrientation, WcsOrigin};
use crate::process::technology::{
    Compensation, Coolant, CornerMode, CutMode, FeedRole, HelixRise, JetCut, PassTransition,
    RestSource, SpindleDirection, StepRule, TabShape, TurningSide,
};
use crate::process::tool::{LibraryRef, RotaryAxes, ToolCatalog, ToolClass, ToolPocket, Uuid};
use crate::process::toolpath::{Heater, MotionClass, MovementClass, ToolpathContent};
use crate::process::Choice;
use crate::test_support::round_trip::Report;
use crate::transform::Transform;

#[test]
fn setups_and_programs_round_trip() {
    let mut report = Report::default();
    report.check_bytes(
        "Choice<StockRule>",
        choices(
            StockRule::PreviousSetup(setup_id(1)),
            StockRule::Native(text("f3d:x")),
        ),
    );
    report.check_bytes(
        "Choice<WcsOrientation>",
        choices(
            WcsOrientation::Model,
            WcsOrientation::Frame(frame_construction()),
        ),
    );
    report.check_bytes(
        "Choice<WcsOrigin>",
        choices(WcsOrigin::ModelOrigin, WcsOrigin::StockPoint(box_point())),
    );
    report.check_bytes(
        "Choice<HeightFrom>",
        choices(HeightFrom::StockTop, HeightFrom::Height(HeightRole::Feed)),
    );
    report.check_bytes(
        "Choice<SpindleDirection>",
        choices(SpindleDirection::Clockwise, SpindleDirection::Off),
    );
    report.check_bytes(
        "Choice<Coolant>",
        choices(Coolant::Air, Coolant::ThroughTool),
    );
    report.check_bytes("WorkpieceSelection", fixtures::workpiece_selections());
    report.check_bytes("ProcessConstruction<Point>", point_constructions());
    report.check_bytes("Setup", fixtures::setups());
    report.check_bytes(
        "JobKind",
        vec![
            JobKind::Milling,
            JobKind::Turning,
            JobKind::Jet,
            JobKind::WireEdm,
            JobKind::Additive,
            JobKind::Native(text("f3d:inspection")),
        ],
    );
    report.check_bytes(
        "AxisClass",
        vec![
            AxisClass::Planar,
            AxisClass::TwoAndHalf,
            AxisClass::Three,
            AxisClass::Indexed,
            AxisClass::Simultaneous,
        ],
    );
    report.check_bytes("WorkpieceSetup", fixtures::workpiece_setups());
    report.check_bytes("WorkOffset", fixtures::work_offsets());
    report.check_bytes("Step", fixtures::steps());
    report.check_bytes("FunctionStep", fixtures::function_steps());
    report.check_bytes("NcFunction", fixtures::nc_functions());
    report.check_bytes("Program", fixtures::programs());
    report.check_bytes("ProgramStep", fixtures::program_steps());
    report.check_bytes("ProgramOutput", fixtures::program_outputs());
    report.check_bytes(
        "Choice<UnitSymbol>",
        choices(UnitSymbol::Mm, UnitSymbol::In),
    );
    report.finish();
}

#[test]
fn stock_and_work_coordinates_round_trip() {
    let mut report = Report::default();
    report.check_bytes("StockRule", fixtures::stock_rules());
    report.check_bytes("BoxOffsets", vec![fixtures::box_offsets()]);
    report.check_bytes("CylinderOffsets", fixtures::cylinder_offsets());
    report.check_bytes("StockShape", fixtures::stock_shapes());
    report.check_bytes("StockPlacement", fixtures::stock_placements());
    report.check_bytes("BoxAlignment", fixtures::box_alignments());
    report.check_bytes(
        "BoxSide",
        vec![BoxSide::Low, BoxSide::Center, BoxSide::High],
    );
    report.check_bytes("Wcs", fixtures::wcses());
    report.check_bytes("WcsOrientation", fixtures::wcs_orientations());
    report.check_bytes("AxisSpec", fixtures::axis_specs());
    report.check_bytes("WcsOrigin", fixtures::wcs_origins());
    report.check_bytes("BoxPoint", vec![box_point()]);
    report.finish();
}

#[test]
fn operations_round_trip() {
    let mut report = Report::default();
    report.check_bytes("Operation", fixtures::operations());
    report.check_bytes(
        "OperationKind",
        vec![
            OperationKind::Machining {
                class: OperationClass::Probing,
                phase: None,
            },
            OperationKind::Machining {
                class: OperationClass::Turning(TurningClass::Threading),
                phase: Some(Phase::Finish),
            },
            OperationKind::Modifier {
                modifier: ModifierKind::Tags,
                inputs: vec![operation_id(1), operation_id(2)],
            },
        ],
    );
    report.check_bytes(
        "Phase",
        vec![Phase::Rough, Phase::SemiFinish, Phase::Finish],
    );
    report.check_bytes(
        "OperationClass",
        vec![
            OperationClass::Milling(MillingClass::Side),
            OperationClass::Drilling(DrillingClass::BackBoring),
            OperationClass::Turning(TurningClass::Grooving),
            OperationClass::Probing,
            OperationClass::ThreadMilling,
            OperationClass::Engraving,
            OperationClass::Chamfering,
            OperationClass::Jet,
            OperationClass::WireEdm,
            OperationClass::Additive,
            OperationClass::Unclassified,
        ],
    );
    report.check_bytes(
        "MillingClass",
        vec![
            MillingClass::Plane,
            MillingClass::Side,
            MillingClass::BottomAndSide,
            MillingClass::Freeform,
        ],
    );
    report.check_bytes(
        "DrillingClass",
        vec![
            DrillingClass::Drilling,
            DrillingClass::CenterDrilling,
            DrillingClass::Countersinking,
            DrillingClass::Multistep,
            DrillingClass::Boring,
            DrillingClass::Reaming,
            DrillingClass::BackBoring,
            DrillingClass::Tapping,
            DrillingClass::ThreadDrilling,
        ],
    );
    report.check_bytes(
        "TurningClass",
        vec![
            TurningClass::Facing,
            TurningClass::Contouring,
            TurningClass::Grooving,
            TurningClass::CuttingIn,
            TurningClass::Threading,
            TurningClass::Knurling,
        ],
    );
    report.check_bytes(
        "ModifierKind",
        vec![
            ModifierKind::LeadInOut,
            ModifierKind::Ramp,
            ModifierKind::Tags,
            ModifierKind::Dogbone,
            ModifierKind::Trim,
            ModifierKind::Boundary,
            ModifierKind::Pattern,
            ModifierKind::Transform,
            ModifierKind::AxisMap,
            ModifierKind::DragKnife,
            ModifierKind::ProbeCorrection,
            ModifierKind::Unclassified,
        ],
    );
    report.check_bytes(
        "Tooling",
        vec![Tooling::Tool(tool_id(1)), Tooling::Preset(preset_id(1))],
    );
    report.check_bytes("ToolAxisControl", fixtures::tool_axis_controls());
    report.check_bytes("ProcessGeometry", fixtures::process_geometries());
    report.check_bytes(
        "GeometryRole",
        vec![
            GeometryRole::Machine,
            GeometryRole::Boundary,
            GeometryRole::Check,
            GeometryRole::Exclude,
            GeometryRole::Start,
            GeometryRole::Orientation,
            GeometryRole::Reference,
            GeometryRole::Native(text("nx:trim")),
        ],
    );
    report.check_bytes(
        "GeometryCombine",
        vec![GeometryCombine::Replace, GeometryCombine::Extend],
    );
    report.check_bytes("GeometrySource", fixtures::geometry_sources());
    report.check_bytes("ProfileCurve", fixtures::profile_curves());
    report.finish();
}

#[test]
fn limits_and_settings_round_trip() {
    let mut report = Report::default();
    report.check_bytes(
        "HeightRole",
        vec![
            HeightRole::Clearance,
            HeightRole::Retract,
            HeightRole::Feed,
            HeightRole::Top,
            HeightRole::Bottom,
        ],
    );
    report.check_bytes("Height", fixtures::heights());
    report.check_bytes(
        "RadiusRole",
        vec![
            RadiusRole::Outer,
            RadiusRole::Inner,
            RadiusRole::OuterClearance,
            RadiusRole::InnerClearance,
            RadiusRole::OuterRetract,
        ],
    );
    report.check_bytes("RadialLimit", fixtures::radial_limits());
    report.check_bytes(
        "Choice<RadialLimit>",
        vec![constant(RadialLimit::From {
            base: fixtures::radius_froms().remove(4),
            offset: None,
        })],
    );
    report.check_bytes("RadiusFrom", fixtures::radius_froms());
    report.check_bytes("AxialRole", vec![AxialRole::Front, AxialRole::Back]);
    report.check_bytes("AxialLimit", fixtures::axial_limits());
    report.check_bytes(
        "AxialFrom",
        vec![
            AxialFrom::ModelFront,
            AxialFrom::ModelBack,
            AxialFrom::StockFront,
            AxialFrom::Native(text("f3d:selection")),
        ],
    );
    report.check_bytes(
        "LimitPoint",
        vec![LimitPoint::ContactPoint, LimitPoint::CuttingEdge],
    );
    report.check_bytes(
        "HeightFrom",
        vec![
            HeightFrom::Wcs,
            HeightFrom::StockTop,
            HeightFrom::StockBottom,
            HeightFrom::ModelTop,
            HeightFrom::ModelBottom,
            HeightFrom::Height(HeightRole::Clearance),
            HeightFrom::Selection(text("top")),
            HeightFrom::Geometry,
            HeightFrom::Native(text("f3d:hole-top")),
        ],
    );
    report.check_bytes(
        "Leads",
        vec![
            Leads {
                entry: Some(fixtures::leads().remove(0)),
                exit: Some(fixtures::leads().remove(1)),
            },
            Leads {
                entry: None,
                exit: None,
            },
        ],
    );
    report.check_bytes("Lead", fixtures::leads());
    report.check_bytes("LineTurn", fixtures::line_turns());
    report.check_bytes(
        "LeadAngleFrom",
        vec![LeadAngleFrom::Cut, LeadAngleFrom::SpindleAxis],
    );
    report.check_bytes("LeadAlong", vec![LeadAlong::Forward, LeadAlong::Backward]);
    report.check_bytes("PlungeStrategy", fixtures::plunge_strategies());
    report.check_bytes(
        "PlungeKind",
        vec![
            PlungeKind::ToolAxis,
            PlungeKind::Helix,
            PlungeKind::Ramp,
            PlungeKind::Native(text("f3d:profile")),
        ],
    );
    report.check_bytes("Linking", fixtures::linkings());
    report.check_bytes("PassClearance", fixtures::pass_clearances());
    report.check_bytes(
        "RetractPolicy",
        vec![
            RetractPolicy::Full,
            RetractPolicy::Minimum,
            RetractPolicy::Native(text("f3d:shortest")),
        ],
    );
    report.check_bytes("CycleSettings", fixtures::cycle_settings());
    report.check_bytes("ProbeAt", vec![ProbeAt::Nominal, ProbeAt::Picked]);
    report.check_bytes("HoleDepth", fixtures::hole_depths());
    report.finish();
}

#[test]
fn machining_features_and_technology_round_trip() {
    let mut report = Report::default();
    report.check_bytes("MachiningFeature", fixtures::machining_features());
    report.check_bytes(
        "MachiningFeatureClass",
        vec![
            MachiningFeatureClass::PlanarFace,
            MachiningFeatureClass::ClosedPocket,
            MachiningFeatureClass::OpenPocket,
            MachiningFeatureClass::Slot,
            MachiningFeatureClass::Step,
            MachiningFeatureClass::RoundHole,
            MachiningFeatureClass::Boss,
            MachiningFeatureClass::OutsideProfile,
            MachiningFeatureClass::Region,
            MachiningFeatureClass::Replicate {
                base: feature_id(1),
            },
            MachiningFeatureClass::Compound {
                members: vec![feature_id(1), feature_id(2)],
            },
            MachiningFeatureClass::Unclassified,
        ],
    );
    report.check_bytes("Technology", fixtures::technologies());
    report.check_bytes(
        "FeedRole",
        vec![
            FeedRole::Cutting,
            FeedRole::Plunge,
            FeedRole::Ramp,
            FeedRole::Entry,
            FeedRole::Exit,
            FeedRole::Retract,
            FeedRole::Approach,
            FeedRole::Departure,
            FeedRole::Link,
            FeedRole::Transition,
            FeedRole::Finishing,
            FeedRole::Reduced,
            FeedRole::Native(text("f3d:feedPerRevolution")),
        ],
    );
    report.check_bytes("FeedRate", fixtures::feed_rates());
    report.check_bytes("Spindle", fixtures::spindles());
    report.check_bytes(
        "SpindleDirection",
        vec![
            SpindleDirection::Clockwise,
            SpindleDirection::CounterClockwise,
            SpindleDirection::Off,
        ],
    );
    report.check_bytes(
        "Coolant",
        vec![
            Coolant::Off,
            Coolant::Flood,
            Coolant::Mist,
            Coolant::Air,
            Coolant::ThroughTool,
            Coolant::Native(text("f3d:suction")),
        ],
    );
    report.check_bytes(
        "CutMode",
        vec![
            CutMode::Climb,
            CutMode::Conventional,
            CutMode::Both,
            CutMode::Native(text("f3d:auto")),
        ],
    );
    report.check_bytes(
        "StepRule",
        vec![
            StepRule::Fixed,
            StepRule::Even,
            StepRule::ConstantEngagement,
        ],
    );
    report.check_bytes("FinishingSteps", vec![fixtures::finishing_steps()]);
    report.check_bytes(
        "Compensation",
        vec![
            Compensation::Left,
            Compensation::Right,
            Compensation::Center,
            Compensation::Native(text("f3d:wear")),
        ],
    );
    report.check_bytes("CornerMode", vec![CornerMode::Sharp, CornerMode::Rounded]);
    report.check_bytes(
        "PassTransition",
        vec![
            PassTransition::Arc,
            PassTransition::Line,
            PassTransition::None,
        ],
    );
    report.check_bytes("Tabs", vec![fixtures::tabs()]);
    report.check_bytes(
        "TabShape",
        vec![TabShape::Rectangular, TabShape::Triangular],
    );
    report.check_bytes("TabPlacement", fixtures::tab_placements());
    report.check_bytes("ChamferCut", vec![fixtures::chamfer_cut()]);
    report.check_bytes(
        "JetCut",
        vec![
            JetCut::Through,
            JetCut::Mark,
            JetCut::Native(text("f3d:etch")),
        ],
    );
    report.check_bytes(
        "RestSource",
        vec![
            RestSource::EarlierOperations,
            RestSource::SetupStock,
            RestSource::Native(text("f3d:from-file")),
        ],
    );
    report.check_bytes(
        "HelixRise",
        vec![
            HelixRise::Pitch(lengths().remove(0)),
            HelixRise::Angle(dims(fixtures::angle(0.1)).remove(1)),
        ],
    );
    report.check_bytes(
        "TurningSide",
        vec![TurningSide::Outside, TurningSide::Inside],
    );
    report.finish();
}

#[test]
fn tools_presets_and_machines_round_trip() {
    let mut report = Report::default();
    report.check_bytes("Tool", fixtures::tools());
    report.check_bytes(
        "ToolClass",
        vec![
            ToolClass::FlatEndmill,
            ToolClass::BallEndmill,
            ToolClass::BullnoseEndmill,
            ToolClass::ChamferMill,
            ToolClass::FaceMill,
            ToolClass::SlotMill,
            ToolClass::DovetailMill,
            ToolClass::ThreadMill,
            ToolClass::Drill,
            ToolClass::CenterDrill,
            ToolClass::SpotDrill,
            ToolClass::Countersink,
            ToolClass::Counterbore,
            ToolClass::Reamer,
            ToolClass::Tap,
            ToolClass::BoringBar,
            ToolClass::TurningGeneral,
            ToolClass::TurningBoring,
            ToolClass::TurningGrooving,
            ToolClass::TurningThreading,
            ToolClass::Probe,
            ToolClass::JetCutter,
            ToolClass::Unclassified,
        ],
    );
    report.check_bytes(
        "LibraryRef",
        vec![
            LibraryRef::Guid(uuid()),
            LibraryRef::Uri(text("Bit/5mm_Endmill.fctb")),
        ],
    );
    report.check_bytes("Uuid", vec![uuid(), Uuid([0xff; 16])]);
    report.check_bytes(
        "ToolCatalog",
        vec![
            fixtures::tools().remove(0).catalog.unwrap(),
            ToolCatalog {
                vendor: None,
                product_id: None,
                link: None,
            },
        ],
    );
    report.check_bytes("NcNumbers", fixtures::nc_numbers());
    report.check_bytes("Cutter", fixtures::cutters());
    report.check_bytes("TurningInsert", fixtures::turning_inserts());
    report.check_bytes("HolderProfile", vec![fixtures::holder_profile()]);
    report.check_bytes("HolderSection", fixtures::holder_profile().sections);
    report.check_bytes("Preset", fixtures::presets());
    report.check_bytes("Machine", fixtures::machines());
    report.check_bytes(
        "RotaryAxes",
        vec![
            RotaryAxes::Absent,
            RotaryAxes::Present {
                count: Some(fixtures::count(1)),
            },
            RotaryAxes::Present { count: None },
        ],
    );
    report.check_bytes(
        "ToolPocket",
        vec![ToolPocket {
            tool: tool_id(2),
            nc: fixtures::nc_numbers().remove(1),
        }],
    );
    report.finish();
}

#[test]
fn parameters_and_groups_round_trip() {
    let mut report = Report::default();
    let mut definitions = process_expressions()
        .into_iter()
        .map(ProcessDefinition::Expression)
        .collect::<Vec<_>>();
    definitions.push(ProcessDefinition::Computed);
    report.check_bytes("ProcessDefinition", definitions);
    report.check_bytes(
        "ProcessOwner",
        vec![
            ProcessOwner::Setup(setup_id(1)),
            ProcessOwner::Operation(operation_id(1)),
            ProcessOwner::Feature(feature_id(1)),
            ProcessOwner::Group(group_id(1)),
            ProcessOwner::Tool(tool_id(1)),
            ProcessOwner::Preset(preset_id(1)),
            ProcessOwner::Machine(machine_id(1)),
            ProcessOwner::Program(program_id(1)),
        ],
    );
    report.check_bytes("ProcessGroup", fixtures::process_groups());
    report.check_bytes(
        "GroupKind",
        vec![
            GroupKind::Method,
            GroupKind::Geometry {
                geometry: fixtures::process_geometries(),
            },
            GroupKind::Native(text("nx:program")),
        ],
    );
    report.finish();
}

#[test]
fn toolpaths_and_states_round_trip() {
    let mut report = Report::default();
    report.check_bytes(
        "ToolpathContent",
        vec![
            ToolpathContent::Motions {
                frame: Transform::identity(),
                motions: fixtures::motions(),
            },
            ToolpathContent::Native(text("toolpath-1")),
        ],
    );
    report.check_bytes("Motion", fixtures::motions());
    report.check_bytes(
        "Heater",
        vec![Heater::Extruder { index: None }, Heater::Bed],
    );
    report.check_bytes(
        "MotionClass",
        vec![MotionClass {
            class: MovementClass::Cutting,
            native: None,
        }],
    );
    report.check_bytes(
        "MovementClass",
        vec![
            MovementClass::Approach,
            MovementClass::Cutting,
            MovementClass::Finishing,
            MovementClass::Retreat,
            MovementClass::Transition,
            MovementClass::Link,
            MovementClass::Ramp,
            MovementClass::Plunge,
            MovementClass::Reduced,
            MovementClass::Unclassified,
        ],
    );
    report.check_bytes("MotionValue", fixtures::motion_values());
    report.check_bytes("Cycle", fixtures::cycles());
    report.check_bytes("CycleKind", fixtures::cycle_kinds());
    report.check_bytes("ProbeTarget", fixtures::probe_targets());
    report.check_bytes("PlaneAxis", vec![PlaneAxis::X, PlaneAxis::Y]);
    report.check_bytes(
        "CycleReturn",
        vec![CycleReturn::Initial, CycleReturn::Retract],
    );
    report.check_bytes(
        "ProcessStateOf",
        vec![
            ProcessStateOf::Stock(setup_id(1)),
            ProcessStateOf::After(operation_id(1)),
            ProcessStateOf::Removal(operation_id(2)),
        ],
    );
    report.finish();
}

#[test]
fn choices_name_their_parameters() {
    let mut report = Report::default();
    report.check_bytes(
        "Choice<AxialFrom>",
        vec![Choice {
            value: Some(AxialFrom::StockFront),
            parameters: [parameter(1)].into(),
        }],
    );
    report.check_bytes("ProcessConstruction<Axis>", vec![axis_construction()]);
    report.check_bytes(
        "Choice<HelixRise>",
        choices(
            HelixRise::Pitch(fixtures::lit(length(1.0))),
            HelixRise::Angle(fixtures::lit(fixtures::angle(0.2))),
        ),
    );
    report.finish();
}
