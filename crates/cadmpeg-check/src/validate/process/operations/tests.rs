// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::validate::process::fixture::process_findings;
use crate::validate::process::fixture::{assert_error, assert_no_process_finding};
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::{Dimension, ParamRef};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::sketch::BoundedCurve;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::{Members, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::process::cycle::{Cycle, CycleKind, ProbeTarget};
use cadmpeg_ir::process::limits::{
    AxialFrom, AxialLimit, AxialRole, Height, HeightFrom, HeightRole, RadialLimit, RadiusFrom,
    RadiusRole,
};
use cadmpeg_ir::process::operation::{
    GeometryRole, GeometrySource, OperationClass, ProcessGeometry, ProfileCurve, ToolAxisControl,
    TurningClass,
};
use cadmpeg_ir::process::settings::{
    Lead, LeadAngleFrom, Leads, LineTurn, Linking, PassClearance, PlungeKind, PlungeStrategy,
    ProbeAt,
};
use cadmpeg_ir::process::stock::WcsOrigin;
use cadmpeg_ir::process::technology::{JetCut, StepRule, TabPlacement, TabShape, Tabs};
use cadmpeg_ir::process::toolpath::{Motion, ToolpathContent};
use cadmpeg_ir::process::{Choice, ProcessDimension};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::test_support::process::{
    constant, document, id, lit, place_pin, text, width_through, workpiece_selection,
};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;

fn length(value: f64) -> Length {
    Length::new(value).unwrap()
}

fn bound_depth<T>(value: Option<f64>) -> (CadIr, ProcessDimension<T>) {
    let mut ir = document();
    ir.process.parameters[0].value =
        value.map(|value| ParameterValue::Number(FiniteReal::new(value).unwrap()));
    let dimension = Dimension::Parameter(ParamRef::Process(id("parameter", "depth")));
    (ir, dimension)
}

fn rule_counts(ir: &CadIr, rule: &str) -> (usize, usize) {
    use cadmpeg_ir::report::Severity;
    let findings = process_findings(ir);
    let of = |severity| {
        findings
            .iter()
            .filter(|finding| finding.rule.as_str() == rule && finding.severity == severity)
            .count()
    };
    (of(Severity::Error), of(Severity::Warning))
}

fn turning(ir: &mut cadmpeg_ir::document::CadIr) {
    ir.process.operations[2].kind = cadmpeg_ir::process::operation::OperationKind::Machining {
        class: OperationClass::Turning(TurningClass::Contouring),
        phase: None,
    };
}

#[test]
fn turning_settings_are_stated_only_on_turning_operations() {
    let mut ir = document();
    ir.process.operations[2].axial = BTreeMap::from([(
        AxialRole::Front,
        AxialLimit::new(constant(AxialFrom::ModelFront)),
    )]);
    assert_error(&ir, "process.operation-states-class-does-not-admit");
    turning(&mut ir);
    assert_no_process_finding(&ir);

    let mut ir = document();
    ir.process.operations[2].technology.thread_hand =
        Some(constant(cadmpeg_ir::design::options::Hand::Right));
    assert_error(&ir, "process.operation-states-class-does-not-admit");
}

fn radius(base: RadiusFrom) -> cadmpeg_ir::process::Choice<RadialLimit> {
    constant(RadialLimit::From { base, offset: None })
}

fn reference(slot: &str, source: GeometrySource) -> ProcessGeometry {
    ProcessGeometry {
        slot: Some(text(slot)),
        ..ProcessGeometry::new(GeometryRole::Reference, source)
    }
}

#[test]
fn radial_limits_name_stated_roles_and_reference_slots() {
    let mut ir = document();
    turning(&mut ir);
    ir.process.operations[2].radii = BTreeMap::from([(
        RadiusRole::Outer,
        radius(RadiusFrom::Limit(RadiusRole::Outer)),
    )]);
    assert_error(&ir, "process.radial-limit-names-role-own-not");

    let mut ir = document();
    turning(&mut ir);
    ir.process.operations[2].radii = BTreeMap::from([
        (
            RadiusRole::OuterClearance,
            radius(RadiusFrom::Limit(RadiusRole::OuterRetract)),
        ),
        (
            RadiusRole::OuterRetract,
            radius(RadiusFrom::Limit(RadiusRole::OuterClearance)),
        ),
    ]);
    assert_error(&ir, "process.radial-limit-reaches-itself-through-limit");

    let mut ir = document();
    turning(&mut ir);
    ir.process.operations[2].radii = BTreeMap::from([(
        RadiusRole::Outer,
        radius(RadiusFrom::SelectionMax(text("sel"))),
    )]);
    assert_error(&ir, "process.slot-names-no-geometry-operation");
    ir.process.operations[2]
        .geometry
        .push(reference("sel", GeometrySource::Selection(Vec::new())));
    assert_error(&ir, "process.slot-names-geometry-holds-none");
    ir.process.operations[2].geometry[1].source =
        GeometrySource::Selection(vec![workpiece_selection(Some(0))]);
    assert_no_process_finding(&ir);
    ir.process.operations[2].geometry[1].role = GeometryRole::Boundary;
    assert_error(&ir, "process.slot-names-geometry-role-not-reference");
    let mut duplicate = ir.process.operations[2].geometry[1].clone();
    duplicate.role = GeometryRole::Reference;
    ir.process.operations[2].geometry.push(duplicate);
    assert_error(&ir, "process.slot-names-two-geometries-operation");

    let mut ir = document();
    turning(&mut ir);
    let positions = || {
        radius(RadiusFrom::Positions {
            slot: text("grooves"),
            side: constant(AxialRole::Front),
        })
    };
    ir.process.operations[2].geometry.push(reference(
        "grooves",
        GeometrySource::Selection(vec![workpiece_selection(Some(0))]),
    ));
    ir.process.operations[2].radii = BTreeMap::from([
        (RadiusRole::Inner, positions()),
        (RadiusRole::OuterClearance, positions()),
        (
            RadiusRole::OuterRetract,
            radius(RadiusFrom::Limit(RadiusRole::Inner)),
        ),
    ]);
    assert_error(&ir, "process.positions-base-radial-roles-base-most");
    assert_error(&ir, "process.radial-limit-based-positions-only-inner");
    assert_error(&ir, "process.radial-limit-names-role-base-positions");
    assert_error(&ir, "process.slot-names-geometry-holds-no");
}

#[test]
fn heights_measured_from_geometry_need_it() {
    let mut ir = document();
    ir.process.operations[2].geometry[0].role = GeometryRole::Check;
    assert_error(
        &ir,
        "process.height-measured-operation-machine-geometry-does",
    );

    let mut ir = document();
    ir.process.operations[2].heights.insert(
        HeightRole::Top,
        Height {
            from: Some(constant(HeightFrom::Selection(text("top")))),
            ..Height::new()
        },
    );
    assert_error(&ir, "process.slot-names-no-geometry-operation");
}

fn lead(turn: LineTurn, arc: Option<f64>) -> Lead {
    Lead {
        arc_radius: arc.map(|arc| lit(length(arc))),
        ..lead_on(turn, lit(length(0.0)))
    }
}

fn lead_on(turn: LineTurn, arc: ProcessDimension<Length>) -> Lead {
    Lead {
        line_turn: Some(constant(turn)),
        ..Lead::new(Some(arc), None, None, None)
    }
}

fn angle_turn(degrees: f64, from: Option<LeadAngleFrom>) -> LineTurn {
    LineTurn::Angle {
        angle: Some(lit(Angle::new(degrees.to_radians()).unwrap())),
        from: from.map(constant),
        along: None,
    }
}

#[test]
fn lead_angles() {
    let mut ir = document();
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead(angle_turn(45.0, None), Some(0.0))),
        ..Leads::new()
    });
    assert_no_process_finding(&ir);
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead(angle_turn(120.0, None), None)),
        exit: Some(lead(angle_turn(45.0, None), Some(2.0))),
        ..Leads::new()
    });
    assert_error(&ir, "process.literal-lead-angle-lies-outside-0");
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");

    let mut ir = document();
    ir.process.parameters[0].value = Some(ParameterValue::Number(FiniteReal::new(0.0).unwrap()));
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead_on(
            angle_turn(45.0, None),
            Dimension::Parameter(ParamRef::Process(id("parameter", "depth"))),
        )),
        ..Leads::new()
    });
    assert_no_process_finding(&ir);
    ir.process.parameters[0].value = None;
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead_on(
            angle_turn(45.0, None),
            Dimension::Parameter(ParamRef::Process(id("parameter", "missing"))),
        )),
        ..Leads::new()
    });
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");

    let mut ir = document();
    place_pin(&mut ir);
    if let Some(width) = ir.design.parameters.last_mut() {
        width.value = Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap()));
    }
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead_on(
            angle_turn(45.0, None),
            Dimension::Parameter(width_through("pin")),
        )),
        ..Leads::new()
    });
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");

    let mut ir = document();
    ir.process.operations[2].leads = Some(Leads {
        entry: Some(lead(
            angle_turn(45.0, Some(LeadAngleFrom::SpindleAxis)),
            None,
        )),
        ..Leads::new()
    });
    assert_error(&ir, "process.lead-angle-measured-spindle-axis-operation");
    turning(&mut ir);
    assert_no_process_finding(&ir);
}

#[test]
fn a_through_arc_radius_reads_the_occurrences_cache() {
    let number = |x: f64| Some(ParameterValue::Number(FiniteReal::new(x).unwrap()));
    let angled = |ir: &mut CadIr, width: f64| {
        place_pin(ir);
        if let Some(parameter) = ir.design.parameters.last_mut() {
            parameter.value = number(width);
        }
        ir.process.operations[2].leads = Some(Leads {
            entry: Some(lead_on(
                angle_turn(45.0, None),
                Dimension::Parameter(width_through("pin")),
            )),
            ..Leads::new()
        });
    };
    let pin = || cadmpeg_ir::test_support::design::id::<OccurrenceId>("occurrence", "pin");
    let width = || cadmpeg_ir::test_support::design::id::<ParameterId>("parameter", "width");
    let override_width = |ir: &mut CadIr, value: f64| {
        let state = OccurrenceDesign {
            parameters: BTreeMap::from([(
                width(),
                ParameterOverride {
                    value: number(value),
                    ..ParameterOverride::new()
                },
            )]),
            ..OccurrenceDesign::new()
        };
        ir.design.scopes[0].occurrences.insert(pin(), state);
    };

    let mut ir = document();
    angled(&mut ir, 0.0);
    assert_no_process_finding(&ir);

    let mut ir = document();
    angled(&mut ir, 2.0);
    override_width(&mut ir, 0.0);
    assert_no_process_finding(&ir);
    override_width(&mut ir, 2.0);
    if let Some(parameter) = ir.design.parameters.last_mut() {
        parameter.value = number(0.0);
    }
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");

    let mut ir = document();
    angled(&mut ir, 2.0);
    let mut small = cadmpeg_ir::test_support::design::configuration("small", None);
    small.overrides.parameters.insert(
        width(),
        ParameterOverride {
            value: number(0.0),
            ..ParameterOverride::new()
        },
    );
    ir.design.configurations.push(small);
    override_width(&mut ir, 0.0);
    if let Some(state) = ir.design.scopes[0].occurrences.get_mut(&pin()) {
        state.parameters.clear();
        state.configuration = Some(ConfigurationRef::Local(
            cadmpeg_ir::test_support::design::id("configuration", "small"),
        ));
    }
    assert_no_process_finding(&ir);
    if let Some(state) = ir.design.scopes[0].occurrences.get_mut(&pin()) {
        state.configuration = Some(ConfigurationRef::Named(text("large")));
    }
    assert_error(&ir, "process.lead-arc-states-lineturn-angle");
}

#[test]
fn plunge_and_linking() {
    let mut ir = document();
    ir.process.operations[2].plunge = Some(PlungeStrategy {
        kind: Some(constant(PlungeKind::Ramp)),
        ..PlungeStrategy::new(None, None, Some(lit(Angle::new(0.1).unwrap())), None)
    });
    assert_error(&ir, "process.plunge-helix-taper-stated-plunge-kind");

    let mut ir = document();
    ir.process.operations[2].linking = Some(Linking::new(None, Some(lit(length(-1.0))), None));
    assert_error(&ir, "process.literal-linking-lift-negative-lift-raises");

    let mut ir = document();
    turning(&mut ir);
    ir.process.operations[2].linking = Some(Linking {
        pass_clearance: Some(PassClearance {
            radial: None,
            axial: None,
        }),
        ..Linking::new(None, None, None)
    });
    assert_error(&ir, "process.pass-clearance-states-neither-radial-nor");
}

#[test]
fn cycles_belong_to_drilling_and_probing() {
    let mut ir = document();
    ir.process.operations[2].cycle = ir.process.operations[1].cycle.clone();
    assert_error(&ir, "process.operation-states-cycle-only-drilling-probing");

    let mut ir = document();
    ir.process.operations[1].kind = cadmpeg_ir::process::operation::OperationKind::Machining {
        class: OperationClass::Probing,
        phase: None,
    };
    assert_error(&ir, "process.probing-operation-cycle-states-probe-no");
    if let Some(cycle) = &mut ir.process.operations[1].cycle {
        cycle.depth = None;
        cycle.probe_at = Some(constant(ProbeAt::Picked));
    }
    assert_no_process_finding(&ir);

    let mut ir = document();
    if let Some(cycle) = &mut ir.process.operations[1].cycle {
        cycle.probe_at = Some(constant(ProbeAt::Nominal));
    }
    assert_error(&ir, "process.cycle-probe-stated-operation-not-probing");

    let mut ir = document();
    if let Some(depth) = ir.process.operations[1]
        .cycle
        .as_mut()
        .and_then(|cycle| cycle.depth.as_mut())
    {
        depth.tip_through = None;
    }
    assert_error(&ir, "process.cycle-depth-states-no-field");

    let mut ir = document();
    if let Some(depth) = ir.process.operations[1]
        .cycle
        .as_mut()
        .and_then(|cycle| cycle.depth.as_mut())
    {
        depth.break_through = Some(lit(length(-0.5)));
    }
    assert_error(&ir, "process.literal-cycle-depth-break-through-negative");

    let mut ir = document();
    ir.process.operations[1].heights.clear();
    assert_error(&ir, "process.operation-cycle-states-depth-operation-states");
}

#[test]
fn a_tool_axis_control_picks_its_count() {
    let mut ir = document();
    let mut line = workpiece_selection(Some(0));
    line.selection.picks = Picks::Named(Members::default());
    ir.process.operations[2].tool_axis = Some(ToolAxisControl::ThroughLine { line: line.clone() });
    assert_error(&ir, "process.picks-entities-picks-one");
    ir.process.operations[2].tool_axis = Some(ToolAxisControl::AlongRuling { surfaces: line });
    assert_error(&ir, "process.picks-nothing-picks-least-one-face");
}

#[test]
fn a_frame_origin_needs_a_frame_orientation() {
    let mut ir = document();
    ir.process.setups[0].wcs.origin = Some(constant(WcsOrigin::FrameOrigin));
    assert_error(&ir, "process.wcs-origin-frame-origin-stated-without");
    ir.process.setups[0].wcs.orientation = Some(Choice {
        parameters: BTreeSet::from([id("parameter", "depth")]),
        ..Choice::new()
    });
    assert_error(&ir, "process.wcs-origin-frame-origin-stated-without");
}

#[test]
fn technology_literals_and_rules() {
    let mut ir = document();
    let technology = &mut ir.process.presets[0].technology;
    technology.roughing_pass_count = Some(lit(0));
    technology.closed_pass_overlap = Some(lit(length(-1.0)));
    technology.tabs = Some(Tabs {
        height: Some(lit(length(0.0))),
        width: Some(lit(length(2.0))),
        ..Tabs::new(
            constant(TabShape::Rectangular),
            TabPlacement::AtPoints(Vec::new()),
        )
    });
    technology.stepdown_rule = Some(constant(StepRule::ConstantEngagement));
    technology.jet_cut = Some(constant(JetCut::Through));
    let findings = process_findings(&ir);
    for field in [
        "roughing_pass_count",
        "closed_pass_overlap",
        "tabs.height",
        "at_points",
    ] {
        assert!(
            findings.iter().any(|finding| {
                finding.rule.as_str() == "process.technology-value-ranges"
                    && finding.message.contains(field)
            }),
            "{field} in {findings:#?}"
        );
    }
    assert_error(
        &ir,
        "process.stepdown-rule-constant-engagement-only-stepover",
    );
    assert_error(&ir, "process.jet-cut-stated-where-technology-tool");
    ir.process.presets[0].technology = cadmpeg_ir::test_support::empty_technology();
    ir.process.presets[0].technology.stepover_rule = Some(constant(StepRule::ConstantEngagement));
    assert_no_process_finding(&ir);
}

#[test]
fn a_jet_cut_states_no_tool_only_where_the_tool_is_not_read() {
    let no_jet = "process.jet-cut-stated-where-technology-tool";
    let mut on_preset = document();
    on_preset.process.presets[0].tool = None;
    on_preset.process.presets[0].technology.jet_cut = Some(constant(JetCut::Through));
    assert_error(&on_preset, no_jet);
    on_preset.process.presets[0].unstated = Some(Unstated::Members);
    assert_no_process_finding(&on_preset);

    let mut through_preset = document();
    through_preset.process.presets[0].tool = None;
    through_preset.process.operations[2].technology.jet_cut = Some(constant(JetCut::Through));
    assert_error(&through_preset, no_jet);
    through_preset.process.presets[0].unstated = Some(Unstated::Members);
    assert_no_process_finding(&through_preset);

    let mut on_operation = document();
    on_operation.process.operations[2].tooling = None;
    on_operation.process.operations[2].technology.jet_cut = Some(constant(JetCut::Through));
    assert_error(&on_operation, no_jet);
    on_operation.process.operations[2].unstated = Some(Unstated::Members);
    assert_no_process_finding(&on_operation);
}

fn cycle(kind: CycleKind) -> Cycle {
    Cycle::new(
        kind,
        FinitePoint3::new(Point3 {
            x: 0.0,
            y: 0.0,
            z: -5.0,
        })
        .unwrap(),
    )
}

#[test]
fn motion_cycles() {
    let mut ir = document();
    let mut probing = cycle(CycleKind::Drill);
    probing.probe_overtravel = Some(length(2.0));
    let narrow = cycle(CycleKind::Probe(ProbeTarget::CircularBoss {
        diameter: length(0.0),
    }));
    ir.process.toolpaths[0].content = ToolpathContent::Motions {
        frame: Transform::default(),
        motions: vec![
            Motion::Cycle(Box::new(probing)),
            Motion::Cycle(Box::new(narrow)),
        ],
    };
    assert_error(&ir, "process.cycle-not-probe-cycle-states-probe");
    assert_error(&ir, "process.probe-target-width-diameter-spacing-not");
}

fn profile(carrier: InlineCurve, range: Option<[f64; 2]>) -> ProcessGeometry {
    ProcessGeometry::new(
        GeometryRole::Machine,
        GeometrySource::Profile(cadmpeg_ir::process::operation::ProfileGeometry {
            curves: vec![ProfileCurve {
                geometry: Some(BoundedCurve {
                    range: range.and_then(IncreasingParameterInterval::new),
                    ..BoundedCurve::new(carrier)
                }),
                ..ProfileCurve::new()
            }],
            ..cadmpeg_ir::process::operation::ProfileGeometry::new(Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            })
        }),
    )
}

fn line() -> InlineCurve {
    InlineCurve::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    )
}

const UNBOUNDED: &str = "process.profile-curve-unbounded-carrier-states-no";

fn ranged(carrier: InlineCurve, range: Option<[f64; 2]>) -> bool {
    let mut ir = document();
    ir.process.operations[2]
        .geometry
        .push(profile(carrier, range));
    process_findings(&ir)
        .iter()
        .all(|finding| finding.rule.as_str() != UNBOUNDED)
}

#[test]
fn a_profile_curve_on_an_unbounded_carrier_states_its_range() {
    assert!(!ranged(line(), None));
    assert!(ranged(line(), Some([0.0, 3.0])));
    let circle = InlineCurve::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    );
    assert!(ranged(circle, None));
    let placed = InlineCurve::Transformed {
        basis: Box::new(line()),
        transform: Transform::default(),
    };
    assert!(!ranged(placed, None));
}

#[test]
fn a_tool_axis_control_picks_entities_of_its_kind() {
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::selection::{PickTarget, Picked};
    let picking = |kind: NameKind| {
        let mut selection = workpiece_selection(Some(0));
        selection.selection.picks = Picks::Named(
            Members::new(vec![Picked::new(PickTarget::Entity(TopoName::Generated {
                kind,
                feature: cadmpeg_ir::test_support::design::feature("extrude"),
                role: None,
                generator: None,
                index: Some(1),
            }))])
            .unwrap(),
        );
        selection
    };
    let messages = |control: ToolAxisControl| {
        let mut ir = document();
        ir.process.operations[2].tool_axis = Some(control);
        process_findings(&ir)
            .into_iter()
            .filter(|finding| finding.rule.as_str() == "process.picks-picks")
            .map(|finding| finding.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        messages(ToolAxisControl::InPlane {
            plane: picking(NameKind::Edge)
        }),
        ["`in_plane.plane` picks an edge; it picks a plane"]
    );
    assert!(messages(ToolAxisControl::InPlane {
        plane: picking(NameKind::Face)
    })
    .is_empty());
    assert_eq!(
        messages(ToolAxisControl::ThroughLine {
            line: picking(NameKind::Face)
        }),
        ["`through_line.line` picks a face; it picks a line"]
    );
    assert!(messages(ToolAxisControl::ThroughLine {
        line: picking(NameKind::Edge)
    })
    .is_empty());
    assert_eq!(
        messages(ToolAxisControl::NormalToSurface {
            surfaces: picking(NameKind::Vertex)
        }),
        ["`normal_to_surface.surfaces` picks a vertex; it picks a face"]
    );
    assert!(messages(ToolAxisControl::AlongRuling {
        surfaces: picking(NameKind::Face)
    })
    .is_empty());
}

#[test]
fn tool_dimensions_and_insert_designation_are_checked() {
    use cadmpeg_ir::process::tool::{ToolClass, TurningInsert};
    use cadmpeg_ir::test_support::process::tool;

    let mut ir = document();
    let mut cutting = tool("turn", ToolClass::TurningGeneral);
    cutting.cutter.diameter = Some(lit(length(0.0)));
    cutting.cutter.corner_radius = Some(lit(length(-1.0)));
    cutting.insert = Some(TurningInsert {
        shape: Some('1'),
        relief: Some('Z'),
        tolerance: Some('b'),
        cross_section: Some('2'),
        ..TurningInsert::new(
            Some(lit(length(-1.0))),
            None,
            Some(lit(length(0.0))),
            None,
            None,
            None,
            None,
        )
    });
    ir.process.tools.push(cutting);
    let findings = process_findings(&ir);
    for (rule, field) in [
        ("process.tool-dimension-range", "cutter.diameter"),
        ("process.tool-dimension-range", "cutter.corner_radius"),
        ("process.insert-designation-letter", "shape"),
        ("process.insert-designation-letter", "relief"),
        ("process.insert-designation-letter", "tolerance"),
        ("process.insert-designation-letter", "cross_section"),
        ("process.tool-dimension-range", "insert.inscribed_diameter"),
        ("process.insert-cutter-dimension-repeated", "corner_radius"),
    ] {
        assert!(
            findings.iter().any(|finding| {
                finding.rule.as_str() == rule && finding.message.contains(field)
            }),
            "{rule} / {field}: {findings:?}"
        );
    }

    let tool = ir.process.tools.last_mut().unwrap();
    tool.cutter.diameter = Some(lit(length(1.0)));
    tool.cutter.corner_radius = None;
    let insert = tool.insert.as_mut().unwrap();
    insert.shape = Some('C');
    insert.relief = Some('N');
    insert.tolerance = Some('M');
    insert.cross_section = Some('G');
    insert.inscribed_diameter = Some(lit(length(1.0)));
    let findings = process_findings(&ir);
    assert!(
        !findings.iter().any(|finding| {
            finding.rule.as_str() == "process.insert-designation-letter"
                || (finding.rule.as_str() == "process.tool-dimension-range"
                    && finding.message.contains("cutter.diameter"))
        }),
        "{findings:?}"
    );
}

#[test]
fn a_cached_tool_dimension_outside_its_range_is_a_warning() {
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::ValueKind;
    use cadmpeg_ir::process::groups::ProcessOwner;
    use cadmpeg_ir::process::settings::Linking;
    use cadmpeg_ir::process::tool::ToolClass;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::test_support::process::{parameter, tool};

    let rule = "process.tool-dimension-range";
    let mut missed = Vec::new();
    let expect =
        |missed: &mut Vec<String>, label: &str, ir: &CadIr, rule: &str, want: (usize, usize)| {
            let got = rule_counts(ir, rule);
            if got != want {
                missed.push(format!(
                    "{label}: {rule} errors,warnings {got:?}, want {want:?}"
                ));
            }
            if want.1 > 0 {
                let literal = process_findings(ir).into_iter().any(|finding| {
                    finding.rule.as_str() == rule
                        && finding.severity == Severity::Warning
                        && finding.message.contains("literal")
                });
                if literal {
                    missed.push(format!("{label}: warning text says literal"));
                }
            }
        };

    let diameter = |value: Option<f64>| {
        let (mut ir, dimension) = bound_depth(value);
        let mut cutting = tool("turn", ToolClass::TurningGeneral);
        cutting.cutter.diameter = Some(dimension);
        ir.process.tools.push(cutting);
        ir
    };
    expect(
        &mut missed,
        "diameter -5",
        &diameter(Some(-5.0)),
        rule,
        (0, 1),
    );
    expect(
        &mut missed,
        "diameter 5",
        &diameter(Some(5.0)),
        rule,
        (0, 0),
    );
    expect(
        &mut missed,
        "diameter uncached",
        &diameter(None),
        rule,
        (0, 0),
    );

    let mut literal = document();
    let mut cutting = tool("turn", ToolClass::TurningGeneral);
    cutting.cutter.diameter = Some(lit(length(-5.0)));
    literal.process.tools.push(cutting);
    expect(&mut missed, "diameter literal", &literal, rule, (1, 0));

    let mut flutes = document();
    let mut cutting = tool("turn", ToolClass::TurningGeneral);
    let mut count = parameter("flutes", ProcessOwner::Tool(id("tool", "turn")));
    count.kind = Some(ValueKind::Integer);
    count.value = Some(ParameterValue::Integer(0));
    cutting.cutter.flutes = Some(Dimension::Parameter(ParamRef::Process(count.id.clone())));
    flutes.process.parameters.push(count);
    flutes.process.tools.push(cutting);
    expect(
        &mut missed,
        "flutes 0",
        &flutes,
        "process.tool-flute-count-positive",
        (0, 1),
    );

    let (mut lift, dimension) = bound_depth(Some(-1.0));
    lift.process.operations[2].linking = Some(Linking::new(None, Some(dimension), None));
    expect(
        &mut missed,
        "lift",
        &lift,
        "process.literal-linking-lift-negative-lift-raises",
        (0, 1),
    );

    let (mut lead, dimension) = bound_depth(Some(2.0));
    lead.process.operations[2].leads = Some(Leads {
        entry: Some(lead_on(
            LineTurn::Angle {
                angle: Some(dimension),
                from: None,
                along: None,
            },
            lit(length(0.0)),
        )),
        ..Leads::new()
    });
    expect(
        &mut missed,
        "lead",
        &lead,
        "process.literal-lead-angle-lies-outside-0",
        (0, 1),
    );

    let (mut through, dimension) = bound_depth(Some(-0.5));
    if let Some(depth) = through.process.operations[1]
        .cycle
        .as_mut()
        .and_then(|cycle| cycle.depth.as_mut())
    {
        depth.break_through = Some(dimension);
    }
    expect(
        &mut missed,
        "break-through",
        &through,
        "process.literal-cycle-depth-break-through-negative",
        (0, 1),
    );

    let (mut overlap, dimension) = bound_depth(Some(-1.0));
    overlap.process.operations[2].technology.closed_pass_overlap = Some(dimension);
    expect(
        &mut missed,
        "overlap",
        &overlap,
        "process.technology-value-ranges",
        (0, 1),
    );

    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn process_number_accepts_integer_cache_positive_and_negated() {
    use cadmpeg_ir::design::parameter::ParameterValue;

    let mut ir = document();
    ir.process.parameters[0].value = Some(ParameterValue::Integer(-5));
    let dimension = Dimension::Parameter(ParamRef::Process(id("parameter", "depth")));
    if let Some(depth) = ir.process.operations[1]
        .cycle
        .as_mut()
        .and_then(|cycle| cycle.depth.as_mut())
    {
        depth.break_through = Some(dimension);
    }
    assert_eq!(
        rule_counts(&ir, "process.literal-cycle-depth-break-through-negative"),
        (0, 1),
        "positive binding to negative integer cache must warn"
    );

    // Negated binding to a positive integer cache yields a negative value and warns.
    let mut neg_ir = document();
    neg_ir.process.parameters[0].value = Some(ParameterValue::Integer(5));
    let neg_dim = Dimension::Negated(ParamRef::Process(id("parameter", "depth")));
    if let Some(depth) = neg_ir.process.operations[1]
        .cycle
        .as_mut()
        .and_then(|cycle| cycle.depth.as_mut())
    {
        depth.break_through = Some(neg_dim);
    }
    assert_eq!(
        rule_counts(
            &neg_ir,
            "process.literal-cycle-depth-break-through-negative"
        ),
        (0, 1),
        "negated binding to positive integer cache must warn"
    );
}
