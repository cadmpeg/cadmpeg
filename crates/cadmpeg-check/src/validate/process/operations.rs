// SPDX-License-Identifier: Apache-2.0
//! Operation settings (§7.2, §7.3, §7.5): the settings a class admits,
//! radial limits and the geometry slots they name, leads, plunge, cycles,
//! tool axis control, WCS rules, and the ranges of the technology.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;

use crate::validate::design::ops::picks::{self, Class};
use cadmpeg_ir::design::dimension::{Dimension, ParamRef, ParameterRef, RefTarget};
use cadmpeg_ir::design::ids::ToolId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Ordered, Picks, PrincipalEntity, Selection};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::process::cycle::{Cycle, CycleKind, ProbeTarget};
use cadmpeg_ir::process::limits::{HeightFrom, HeightRole, RadialLimit, RadiusFrom, RadiusRole};
use cadmpeg_ir::process::operation::{
    DrillingClass, GeometryRole, GeometrySource, MillingClass, Operation, OperationClass,
    OperationKind, ToolAxisControl, Tooling, TurningClass,
};
use cadmpeg_ir::process::settings::{LineTurn, PlungeKind};
use cadmpeg_ir::process::stock::{Wcs, WcsOrientation, WcsOrigin};
use cadmpeg_ir::process::technology::{StepRule, TabPlacement, Technology};
use cadmpeg_ir::process::tool::{Preset, ToolClass};
use cadmpeg_ir::process::toolpath::{Motion, ToolpathContent};
use cadmpeg_ir::process::Choice;
use cadmpeg_ir::process::ProcessDimension;
use cadmpeg_ir::queries::process::ProcessRecords;
use cadmpeg_ir::report::check::{Finding, Ruled};
use cadmpeg_ir::scalar::{Angle, Length};

pub(super) fn check_operations(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let process = &records.ir.process;
    for setup in &process.setups {
        check_wcs(setup.id.as_str(), &setup.wcs, findings);
    }
    for operation in &process.operations {
        check_operation(records, operation, findings);
    }
    for tool in &process.tools {
        check_tool(records, tool, findings);
    }
    for preset in &process.presets {
        let jet = preset_may_cut_by_jet(records, preset);
        check_technology(
            records,
            preset.id.as_str(),
            &preset.technology,
            jet,
            findings,
        );
    }
    for toolpath in &process.toolpaths {
        if let ToolpathContent::Motions { motions, .. } = &toolpath.content {
            check_motions(toolpath.id.as_str(), motions, findings);
        }
    }
}

fn check_tool(
    records: &ProcessRecords<'_>,
    tool: &cadmpeg_ir::process::tool::Tool,
    findings: &mut Vec<Finding>,
) {
    let id = tool.id.as_str();
    let cutter = &tool.cutter;
    for (name, value, zero_allowed) in [
        ("cutter.diameter", cutter.diameter.as_ref(), false),
        ("cutter.corner_radius", cutter.corner_radius.as_ref(), true),
        ("cutter.flute_length", cutter.flute_length.as_ref(), false),
        (
            "cutter.overall_length",
            cutter.overall_length.as_ref(),
            false,
        ),
        (
            "cutter.shank_diameter",
            cutter.shank_diameter.as_ref(),
            false,
        ),
        ("cutter.tip_diameter", cutter.tip_diameter.as_ref(), true),
        ("cutter.thread_pitch", cutter.thread_pitch.as_ref(), false),
    ] {
        check_tool_length(records, id, name, value, zero_allowed, findings);
    }
    if let Some(flutes) = &cutter.flutes {
        report_breach(
            findings,
            id,
            count_breach(records, flutes, |count| count == 0),
            cadmpeg_ir::rule!(
                "process.tool-flute-count-positive",
                "tool's flute count is zero"
            ),
            cadmpeg_ir::rule!(
                "process.tool-flute-count-positive",
                "tool's flute count is zero"
            ),
        );
    }
    if let Some(insert) = &tool.insert {
        for (name, value, valid) in [
            ("shape", insert.shape, "ABCDEHKLMOPRSTVW"),
            ("relief", insert.relief, "ABCDEFGNOP"),
            ("tolerance", insert.tolerance, "ACEFGHJKLMNU"),
            ("cross_section", insert.cross_section, "ABCFGHJMNQRTUWX"),
        ] {
            if value.is_some_and(|letter| !valid.contains(letter)) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "process.insert-designation-letter",
                        "insert's {name} is not an ISO 1832 letter"
                    ),
                );
            }
        }
        for (name, value, zero_allowed) in [
            (
                "insert.inscribed_diameter",
                insert.inscribed_diameter.as_ref(),
                false,
            ),
            ("insert.thickness", insert.thickness.as_ref(), false),
            ("insert.corner_radius", insert.corner_radius.as_ref(), true),
            ("insert.width", insert.width.as_ref(), false),
            ("insert.thread_pitch", insert.thread_pitch.as_ref(), false),
        ] {
            check_tool_length(records, id, name, value, zero_allowed, findings);
        }
        for (name, duplicated) in [
            (
                "corner_radius",
                cutter.corner_radius.is_some() && insert.corner_radius.is_some(),
            ),
            (
                "thread_pitch",
                cutter.thread_pitch.is_some() && insert.thread_pitch.is_some(),
            ),
            (
                "tip_angle",
                cutter.tip_angle.is_some() && insert.tip_angle.is_some(),
            ),
        ] {
            if duplicated {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "process.insert-cutter-dimension-repeated",
                        "tool states {name} in both its cutter and insert"
                    ),
                );
            }
        }
    }
}

fn check_tool_length(
    records: &ProcessRecords<'_>,
    id: &str,
    name: &str,
    value: Option<&ProcessDimension<Length>>,
    zero_allowed: bool,
    findings: &mut Vec<Finding>,
) {
    let Some(value) = value else {
        return;
    };
    let outside = |length: f64| length < 0.0 || (!zero_allowed && length == 0.0);
    report_breach(
        findings,
        id,
        breach(records, value, Length::get, outside),
        cadmpeg_ir::rule!(
            "process.tool-dimension-range",
            "tool's {name} is outside its allowed range"
        ),
        cadmpeg_ir::rule!(
            "process.tool-dimension-range",
            "tool's {name} is outside its allowed range"
        ),
    );
}

#[derive(Clone, Copy)]
enum ClassField {
    Radii,
    Axial,
    PullOut,
    PassClearance,
    TurningSide,
    ThreadInfeedAngle,
    ThreadHand,
    ThreadDepth,
    HelixRise,
}

impl ClassField {
    const fn name(self) -> &'static str {
        match self {
            Self::Radii => "radii",
            Self::Axial => "axial",
            Self::PullOut => "linking.pull_out",
            Self::PassClearance => "linking.pass_clearance",
            Self::TurningSide => "technology.turning_side",
            Self::ThreadInfeedAngle => "technology.thread_infeed_angle",
            Self::ThreadHand => "technology.thread_hand",
            Self::ThreadDepth => "technology.thread_depth",
            Self::HelixRise => "technology.helix_rise",
        }
    }

    fn allows(self, class: Option<&OperationClass>) -> bool {
        use OperationClass as C;
        match self {
            Self::Radii | Self::Axial | Self::PullOut | Self::PassClearance | Self::TurningSide => {
                matches!(class, Some(C::Turning(_)))
            }
            Self::ThreadInfeedAngle => matches!(class, Some(C::Turning(TurningClass::Threading))),
            Self::ThreadHand | Self::ThreadDepth => matches!(
                class,
                Some(
                    C::ThreadMilling
                        | C::Turning(TurningClass::Threading)
                        | C::Drilling(DrillingClass::Tapping | DrillingClass::ThreadDrilling)
                )
            ),
            Self::HelixRise => matches!(
                class,
                Some(C::ThreadMilling | C::Milling(MillingClass::Side))
            ),
        }
    }
}

/// The number a process dimension states: its literal, or the cached number
/// of the parameter it binds, negated for `Negated`. A reference `through`
/// an occurrence path reads the cache of the occurrence the path reaches
/// (§5.13).
fn number<T: Copy>(
    records: &ProcessRecords<'_>,
    dimension: &ProcessDimension<T>,
    get: fn(T) -> f64,
) -> Option<f64> {
    let (reference, negated) = match dimension {
        Dimension::Literal(value) => return Some(get(*value)),
        Dimension::Parameter(reference) => (reference, false),
        Dimension::Negated(reference) => (reference, true),
    };
    match parameter_cache(records, reference)? {
        ParameterValue::Number(number) => {
            let value = number.get();
            Some(if negated { -value } else { value })
        }
        _ => None,
    }
}

fn parameter_cache<'a>(
    records: &'a ProcessRecords<'_>,
    reference: &ParamRef,
) -> Option<&'a ParameterValue> {
    match reference {
        ParamRef::Process(id) => records.parameters.get(id.as_str())?.value.as_ref(),
        ParamRef::Design(ParameterRef {
            target: RefTarget::Parameter(id),
            through: None,
        }) => records.design.parameters.get(id.as_str())?.value.as_ref(),
        ParamRef::Design(ParameterRef {
            target: RefTarget::Parameter(id),
            through: Some(path),
        }) => records.ir.through_cache(id, path).ok()?,
        ParamRef::Design(_) => None,
    }
}

#[derive(Clone, Copy)]
enum Breach {
    Literal,
    Cache,
    Clear,
}

/// An Error where a literal is outside its range, a Warning where the
/// parameter record states a cache that is, and nothing where the cache is
/// absent. The check reads that cache and does not walk configurations.
fn breach<T: Copy>(
    records: &ProcessRecords<'_>,
    dimension: &ProcessDimension<T>,
    get: fn(T) -> f64,
    outside: impl Fn(f64) -> bool,
) -> Breach {
    match dimension {
        Dimension::Literal(value) => {
            if outside(get(*value)) {
                Breach::Literal
            } else {
                Breach::Clear
            }
        }
        Dimension::Parameter(_) | Dimension::Negated(_) => match number(records, dimension, get) {
            Some(value) if outside(value) => Breach::Cache,
            _ => Breach::Clear,
        },
    }
}

/// A count. `Negated` is not one: `Bound::NEGATABLE` is false for `u32`.
fn count_breach(
    records: &ProcessRecords<'_>,
    dimension: &ProcessDimension<u32>,
    outside: impl Fn(u32) -> bool,
) -> Breach {
    match dimension {
        Dimension::Literal(value) => {
            if outside(*value) {
                Breach::Literal
            } else {
                Breach::Clear
            }
        }
        Dimension::Parameter(reference) => {
            let Some(ParameterValue::Integer(value)) = parameter_cache(records, reference) else {
                return Breach::Clear;
            };
            match u32::try_from(*value) {
                Ok(value) if outside(value) => Breach::Cache,
                _ => Breach::Clear,
            }
        }
        Dimension::Negated(_) => Breach::Clear,
    }
}

fn report_breach(
    findings: &mut Vec<Finding>,
    entity: &str,
    breach: Breach,
    literal: Ruled<'_>,
    cache: Ruled<'_>,
) {
    match breach {
        Breach::Literal => super::error(findings, entity, literal),
        Breach::Cache => super::warning(findings, entity, cache),
        Breach::Clear => {}
    }
}

fn base(limit: &Choice<RadialLimit>) -> Option<&RadiusFrom> {
    match &limit.value {
        Some(RadialLimit::From { base, .. }) => Some(base),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SlotSource {
    Selection,
    Points,
}

fn check_slot(operation: &Operation, slot: &str, wanted: SlotSource, findings: &mut Vec<Finding>) {
    let id = operation.id.as_str();
    let Some(geometry) = operation
        .geometry
        .iter()
        .find(|geometry| geometry.slot.as_ref().map(NonBlankString::as_str) == Some(slot))
    else {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.slot-names-no-geometry-operation",
                "slot `{slot}` names no geometry of the operation"
            ),
        );
        return;
    };
    if geometry.role != GeometryRole::Reference {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.slot-names-geometry-role-not-reference",
                "slot `{slot}` names geometry whose role is not `reference`"
            ),
        );
    }
    let (source, empty) = match &geometry.source {
        GeometrySource::Selection(selections) => {
            (Some(SlotSource::Selection), selections.is_empty())
        }
        GeometrySource::Points(points) => (Some(SlotSource::Points), points.is_empty()),
        _ => (None, false),
    };
    let wanted_name = match wanted {
        SlotSource::Selection => "a selection",
        SlotSource::Points => "points",
    };
    if source != Some(wanted) {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.slot-names-geometry-holds-no",
                "slot `{slot}` names geometry that holds no {wanted_name}"
            ),
        );
    } else if empty {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.slot-names-geometry-holds-none",
                "slot `{slot}` names geometry that holds none of its {wanted_name}"
            ),
        );
    }
}

fn check_operation(
    records: &ProcessRecords<'_>,
    operation: &Operation,
    findings: &mut Vec<Finding>,
) {
    let id = operation.id.as_str();
    let class = match &operation.kind {
        OperationKind::Machining { class, .. } => Some(class),
        OperationKind::Modifier { .. } => None,
    };
    let turning = matches!(class, Some(OperationClass::Turning(_)));
    let linking = operation.linking.as_ref();
    let technology = &operation.technology;
    let stated = [
        (ClassField::Radii, !operation.radii.is_empty()),
        (ClassField::Axial, !operation.axial.is_empty()),
        (
            ClassField::PullOut,
            linking.is_some_and(|l| l.pull_out.is_some()),
        ),
        (
            ClassField::PassClearance,
            linking.is_some_and(|l| l.pass_clearance.is_some()),
        ),
        (ClassField::TurningSide, technology.turning_side.is_some()),
        (
            ClassField::ThreadInfeedAngle,
            technology.thread_infeed_angle.is_some(),
        ),
        (ClassField::ThreadHand, technology.thread_hand.is_some()),
        (ClassField::ThreadDepth, technology.thread_depth.is_some()),
        (ClassField::HelixRise, technology.helix_rise.is_some()),
    ];
    for (field, _) in stated
        .into_iter()
        .filter(|&(field, stated)| stated && !field.allows(class))
    {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.operation-states-class-does-not-admit",
                "operation states `{}`, which its class does not admit",
                field.name()
            ),
        );
    }
    check_radii(operation, findings);
    check_profile_ranges(operation, findings);
    for height in operation.heights.values() {
        match height.from.as_ref().and_then(|from| from.value.as_ref()) {
            Some(HeightFrom::Selection(slot)) => {
                check_slot(operation, slot.as_str(), SlotSource::Selection, findings);
            }
            Some(HeightFrom::Geometry) => {
                let machined = operation
                    .geometry
                    .iter()
                    .any(|geometry| geometry.role == GeometryRole::Machine);
                if !machined {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("process.height-measured-operation-machine-geometry-does", 
                            "a height is measured from the operation's `machine` geometry, which it does not hold"
                        ),
                    );
                }
            }
            _ => {}
        }
    }
    let mut slots = BTreeSet::new();
    for slot in operation
        .geometry
        .iter()
        .filter_map(|geometry| geometry.slot.as_ref())
    {
        if !slots.insert(slot.as_str()) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.slot-names-two-geometries-operation",
                    "slot `{}` names two geometries of the operation",
                    slot.as_str()
                ),
            );
        }
    }
    if let Some(linking) = linking {
        if let Some(lift) = &linking.lift {
            report_breach(
                findings,
                id,
                breach(records, lift, Length::get, |lift| lift < 0.0),
                cadmpeg_ir::rule!(
                    "process.literal-linking-lift-negative-lift-raises",
                    "a literal `linking.lift` is negative; a lift raises the tool"
                ),
                cadmpeg_ir::rule!(
                    "process.literal-linking-lift-negative-lift-raises",
                    "`linking.lift` is negative; a lift raises the tool"
                ),
            );
        }
        if let Some(clearance) = &linking.pass_clearance {
            if clearance.radial.is_none() && clearance.axial.is_none() {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "process.pass-clearance-states-neither-radial-nor",
                        "`pass_clearance` states neither `radial` nor `axial`"
                    ),
                );
            }
        }
    }
    if let Some(plunge) = &operation.plunge {
        let helix = matches!(
            plunge.kind,
            Some(Choice {
                value: Some(PlungeKind::Helix),
                ..
            })
        );
        if plunge.helix_taper.is_some() && !helix {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.plunge-helix-taper-stated-plunge-kind",
                    "`plunge.helix_taper` is stated on a plunge whose kind is not `helix`"
                ),
            );
        }
    }
    check_leads(records, operation, turning, findings);
    check_cycle(records, operation, class, findings);
    check_tool_axis(operation, findings);
    if let Some(frame) = &operation.tool_frame {
        check_wcs(id, frame, findings);
    }
    let jet = match &operation.tooling {
        Some(Tooling::Tool(tool)) => is_jet_cutter(records, tool),
        Some(Tooling::Preset(preset)) => records
            .presets
            .get(preset.as_str())
            .is_some_and(|preset| preset_may_cut_by_jet(records, preset)),
        None => operation.unstated.is_some(),
    };
    check_technology(records, id, technology, jet, findings);
}

fn is_jet_cutter(records: &ProcessRecords<'_>, tool: &ToolId) -> bool {
    records
        .tools
        .get(tool.as_str())
        .is_some_and(|tool| matches!(tool.class, ToolClass::JetCutter))
}

fn preset_may_cut_by_jet(records: &ProcessRecords<'_>, preset: &Preset) -> bool {
    match &preset.tool {
        Some(tool) => is_jet_cutter(records, tool),
        None => preset.unstated.is_some(),
    }
}

fn check_profile_ranges(operation: &Operation, findings: &mut Vec<Finding>) {
    let curves = operation
        .geometry
        .iter()
        .filter_map(|geometry| match &geometry.source {
            GeometrySource::Profile(profile) => Some(&profile.curves),
            _ => None,
        })
        .flatten()
        .filter_map(|curve| curve.geometry.as_ref());
    for curve in curves.filter(|curve| curve.range.is_none()) {
        let mut carrier = &curve.carrier;
        while let InlineCurve::Transformed { basis, .. } = carrier {
            carrier = basis;
        }
        if matches!(
            carrier,
            InlineCurve::Line(_) | InlineCurve::Parabola(_) | InlineCurve::Hyperbola(_)
        ) {
            super::error(
                findings,
                operation.id.as_str(),
                cadmpeg_ir::rule!(
                    "process.profile-curve-unbounded-carrier-states-no",
                    "a profile curve on an unbounded carrier states no `range`"
                ),
            );
        }
    }
}

fn check_radii(operation: &Operation, findings: &mut Vec<Finding>) {
    let id = operation.id.as_str();
    let positions: Vec<&RadiusRole> = operation
        .radii
        .iter()
        .filter(|(_, limit)| matches!(base(limit), Some(RadiusFrom::Positions { .. })))
        .map(|(role, _)| role)
        .collect();
    if positions.len() > 1 {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.positions-base-radial-roles-base-most",
                "`positions` is the base of {} radial roles; it is the base of at most one",
                positions.len()
            ),
        );
    }
    for (role, limit) in &operation.radii {
        match base(limit) {
            Some(RadiusFrom::Limit(target)) => {
                if target == role || !operation.radii.contains_key(target) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("process.radial-limit-names-role-own-not", "radial limit {role:?} names role {target:?}, which is its own or not stated"),
                    );
                }
                if positions.contains(&target) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("process.radial-limit-names-role-base-positions", "radial limit {role:?} names role {target:?}, whose base is `positions`"),
                    );
                }
            }
            Some(RadiusFrom::Positions { slot, .. }) => {
                if !matches!(role, RadiusRole::Inner | RadiusRole::Outer) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("process.radial-limit-based-positions-only-inner", "radial limit {role:?} is based on `positions`, which only `inner` or `outer` is"),
                    );
                }
                check_slot(operation, slot.as_str(), SlotSource::Points, findings);
            }
            Some(RadiusFrom::SelectionMin(slot) | RadiusFrom::SelectionMax(slot)) => {
                check_slot(operation, slot.as_str(), SlotSource::Selection, findings);
            }
            _ => {}
        }
        let mut at = role;
        for _ in 0..operation.radii.len() {
            match operation.radii.get(at).and_then(base) {
                Some(RadiusFrom::Limit(next)) if next == role => {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "process.radial-limit-reaches-itself-through-limit",
                            "radial limit {role:?} reaches itself through `limit` bases"
                        ),
                    );
                    break;
                }
                Some(RadiusFrom::Limit(next)) => at = next,
                _ => break,
            }
        }
    }
}

fn check_leads(
    records: &ProcessRecords<'_>,
    operation: &Operation,
    turning: bool,
    findings: &mut Vec<Finding>,
) {
    let id = operation.id.as_str();
    let leads = operation
        .leads
        .iter()
        .flat_map(|leads| leads.entry.iter().chain(leads.exit.iter()));
    for lead in leads {
        let Some(Choice {
            value: Some(LineTurn::Angle { angle, from, .. }),
            ..
        }) = &lead.line_turn
        else {
            continue;
        };
        if let Some(angle) = angle.as_ref() {
            let outside = |angle: f64| !(0.0..=std::f64::consts::FRAC_PI_2).contains(&angle);
            report_breach(
                findings,
                id,
                breach(records, angle, Angle::get, outside),
                cadmpeg_ir::rule!(
                    "process.literal-lead-angle-lies-outside-0",
                    "a literal lead angle lies outside 0° to 90°"
                ),
                cadmpeg_ir::rule!(
                    "process.literal-lead-angle-lies-outside-0",
                    "a lead angle lies outside 0° to 90°"
                ),
            );
        }
        let arc = lead
            .arc_radius
            .as_ref()
            .is_some_and(|radius| number(records, radius, Length::get) != Some(0.0));
        if arc {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.lead-arc-states-lineturn-angle",
                    "a lead with an arc states a `LineTurn::Angle`"
                ),
            );
        }
        let spindle = matches!(
            from,
            Some(Choice {
                value: Some(cadmpeg_ir::process::settings::LeadAngleFrom::SpindleAxis),
                ..
            })
        );
        if spindle && !turning {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!("process.lead-angle-measured-spindle-axis-operation", "a lead angle is measured from the spindle axis on an operation that is not turning"),
            );
        }
    }
}

fn check_cycle(
    records: &ProcessRecords<'_>,
    operation: &Operation,
    class: Option<&OperationClass>,
    findings: &mut Vec<Finding>,
) {
    let id = operation.id.as_str();
    let Some(cycle) = &operation.cycle else {
        return;
    };
    let probing = matches!(class, Some(OperationClass::Probing));
    if !probing && !matches!(class, Some(OperationClass::Drilling(_))) {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.operation-states-cycle-only-drilling-probing",
                "operation states a `cycle`, which only a drilling or probing operation states"
            ),
        );
    }
    if probing {
        let other = cycle.kind.is_some()
            || cycle.increment.is_some()
            || cycle.increment_reduction.is_some()
            || cycle.minimum_increment.is_some()
            || cycle.full_retract_after.is_some()
            || cycle.chip_break_retract.is_some()
            || cycle.dwell.is_some()
            || cycle.depth.is_some();
        if cycle.probe_at.is_none() || other {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.probing-operation-cycle-states-probe-no",
                    "a probing operation's `cycle` states `probe_at` and no other field"
                ),
            );
        }
    } else if cycle.probe_at.is_some() {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.cycle-probe-stated-operation-not-probing",
                "`cycle.probe_at` is stated on an operation that is not probing"
            ),
        );
    }
    if let Some(Choice {
        value: Some(CycleKind::Probe(target)),
        ..
    }) = &cycle.kind
    {
        check_probe_target(id, target, findings);
    }
    if let Some(depth) = &cycle.depth {
        if depth.tip_through.is_none() && depth.break_through.is_none() {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.cycle-depth-states-no-field",
                    "`cycle.depth` states no field"
                ),
            );
        }
        if let Some(break_through) = &depth.break_through {
            report_breach(
                findings,
                id,
                breach(records, break_through, Length::get, |depth| depth < 0.0),
                cadmpeg_ir::rule!(
                    "process.literal-cycle-depth-break-through-negative",
                    "a literal `cycle.depth.break_through` is negative"
                ),
                cadmpeg_ir::rule!(
                    "process.literal-cycle-depth-break-through-negative",
                    "`cycle.depth.break_through` is negative"
                ),
            );
        }
        if !operation.heights.contains_key(&HeightRole::Bottom) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.operation-cycle-states-depth-operation-states",
                    "operation's cycle states `depth`, but the operation states no `bottom` height"
                ),
            );
        }
    }
}

fn named_picks(selection: &Selection<Ordered>) -> Option<usize> {
    match &selection.picks {
        Picks::Named(members) => Some(members.as_slice().len()),
        Picks::Unread | Picks::Rule { .. } => None,
    }
}

fn check_tool_axis(operation: &Operation, findings: &mut Vec<Finding>) {
    let id = operation.id.as_str();
    let admits: fn(Class) -> bool;
    let (selection, one, what, wanted) = match &operation.tool_axis {
        Some(ToolAxisControl::InPlane { plane }) => {
            admits = picks::is_plane;
            (plane, true, "`in_plane.plane`", "a plane")
        }
        Some(ToolAxisControl::ThroughLine { line }) => {
            admits = is_line;
            (line, true, "`through_line.line`", "a line")
        }
        Some(ToolAxisControl::NormalToSurface { surfaces }) => {
            admits = holds_faces;
            (surfaces, false, "`normal_to_surface.surfaces`", "a face")
        }
        Some(ToolAxisControl::AlongRuling { surfaces }) => {
            admits = holds_faces;
            (surfaces, false, "`along_ruling.surfaces`", "a face")
        }
        Some(ToolAxisControl::Native(_)) | None => return,
    };
    if let Some(class) = picks::refused(&selection.selection, admits) {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.picks-picks",
                "{what} picks {class}; it picks {wanted}"
            ),
        );
    }
    let Some(count) = named_picks(&selection.selection) else {
        return;
    };
    if one && count != 1 {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.picks-entities-picks-one",
                "{what} picks {count} entities; it picks one"
            ),
        );
    } else if !one && count == 0 {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.picks-nothing-picks-least-one-face",
                "{what} picks nothing; it picks at least one face"
            ),
        );
    }
}

const fn is_line(class: Class) -> bool {
    matches!(
        class,
        Class::Name(NameKind::Edge | NameKind::Curve)
            | Class::Datum
            | Class::SketchFrame
            | Class::SketchEntity
            | Class::SpatialSketchEntity
            | Class::Principal(
                PrincipalEntity::XAxis | PrincipalEntity::YAxis | PrincipalEntity::ZAxis
            )
    )
}

const fn holds_faces(class: Class) -> bool {
    picks::is_plane(class)
        || matches!(
            class,
            Class::Name(NameKind::Body) | Class::FeatureResult | Class::SketchRegion
        )
}

fn check_wcs(holder: &str, wcs: &Wcs, findings: &mut Vec<Finding>) {
    let frame_origin = matches!(
        wcs.origin,
        Some(Choice {
            value: Some(WcsOrigin::FrameOrigin),
            ..
        })
    );
    if !frame_origin {
        return;
    }
    let frame = matches!(
        wcs.orientation,
        Some(Choice {
            value: Some(WcsOrientation::Frame(_)),
            ..
        })
    );
    if !frame {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "process.wcs-origin-frame-origin-stated-without",
                "WCS origin `frame_origin` is stated without a `frame` orientation"
            ),
        );
    }
}

fn check_technology(
    records: &ProcessRecords<'_>,
    holder: &str,
    technology: &Technology,
    jet: bool,
    findings: &mut Vec<Finding>,
) {
    let length = |findings: &mut Vec<Finding>,
                  dimension: &ProcessDimension<Length>,
                  outside: fn(f64) -> bool,
                  literal: &str,
                  cache: &str| {
        report_breach(
            findings,
            holder,
            breach(records, dimension, Length::get, outside),
            cadmpeg_ir::rule!("process.technology-value-ranges", "{literal}"),
            cadmpeg_ir::rule!("process.technology-value-ranges", "{cache}"),
        );
    };
    let count = |findings: &mut Vec<Finding>,
                 dimension: &ProcessDimension<u32>,
                 literal: &str,
                 cache: &str| {
        report_breach(
            findings,
            holder,
            count_breach(records, dimension, |count| count == 0),
            cadmpeg_ir::rule!("process.technology-value-ranges", "{literal}"),
            cadmpeg_ir::rule!("process.technology-value-ranges", "{cache}"),
        );
    };
    if let Some(overlap) = &technology.closed_pass_overlap {
        length(
            findings,
            overlap,
            |value| value < 0.0,
            "a literal `closed_pass_overlap` is negative",
            "`closed_pass_overlap` is negative",
        );
    }
    if let Some(passes) = &technology.roughing_pass_count {
        count(
            findings,
            passes,
            "a literal `roughing_pass_count` is 0",
            "`roughing_pass_count` is 0",
        );
    }
    if let Some(tabs) = &technology.tabs {
        if let Some(height) = &tabs.height {
            length(
                findings,
                height,
                |value| value <= 0.0,
                "a literal `tabs.height` is not positive",
                "`tabs.height` is not positive",
            );
        }
        if let Some(width) = &tabs.width {
            length(
                findings,
                width,
                |value| value <= 0.0,
                "a literal `tabs.width` is not positive",
                "`tabs.width` is not positive",
            );
        }
        match &tabs.placement {
            TabPlacement::PerContour(count_of) => count(
                findings,
                count_of,
                "a literal `per_contour` tab count is 0",
                "`per_contour` tab count is 0",
            ),
            TabPlacement::Spacing(spacing) => length(
                findings,
                spacing,
                |value| value <= 0.0,
                "a literal tab `spacing` is not positive",
                "tab `spacing` is not positive",
            ),
            TabPlacement::AtPoints(points) if points.is_empty() => super::error(
                findings,
                holder,
                cadmpeg_ir::rule!(
                    "process.technology-value-ranges",
                    "`at_points` tabs hold no point"
                ),
            ),
            TabPlacement::AtPoints(_) | TabPlacement::Native(_) => {}
        }
    }
    if let Some(width) = technology
        .chamfer
        .as_ref()
        .and_then(|chamfer| chamfer.width.as_ref())
    {
        length(
            findings,
            width,
            |value| value < 0.0,
            "a literal `chamfer.width` is negative",
            "`chamfer.width` is negative",
        );
    }
    if matches!(
        technology.stepdown_rule,
        Some(Choice {
            value: Some(StepRule::ConstantEngagement),
            ..
        })
    ) {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "process.stepdown-rule-constant-engagement-only-stepover",
                "`stepdown_rule` is `constant_engagement`, which only `stepover_rule` states"
            ),
        );
    }
    if technology.jet_cut.is_some() && !jet {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "process.jet-cut-stated-where-technology-tool",
                "`jet_cut` is stated where the technology's tool is no jet cutter"
            ),
        );
    }
}

fn check_motions(holder: &str, motions: &[Motion], findings: &mut Vec<Finding>) {
    for motion in motions {
        if let Motion::Cycle(cycle) = motion {
            check_motion_cycle(holder, cycle, findings);
        }
    }
}

fn check_motion_cycle(holder: &str, cycle: &Cycle, findings: &mut Vec<Finding>) {
    match &cycle.kind {
        CycleKind::Probe(target) => check_probe_target(holder, target, findings),
        _ => {
            if cycle.probe_clearance.is_some() || cycle.probe_overtravel.is_some() {
                super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!(
                        "process.cycle-not-probe-cycle-states-probe",
                        "a cycle that is not a probe cycle states a probe clearance or overtravel"
                    ),
                );
            }
        }
    }
}

fn check_probe_target(holder: &str, target: &ProbeTarget, findings: &mut Vec<Finding>) {
    let lengths: Vec<Length> = match target {
        ProbeTarget::Wall { width, .. } | ProbeTarget::Channel { width, .. } => vec![*width],
        ProbeTarget::RectangularPocket { widths, .. } | ProbeTarget::RectangularBoss { widths } => {
            widths.to_vec()
        }
        ProbeTarget::CircularPocket { diameter, .. }
        | ProbeTarget::CircularBoss { diameter }
        | ProbeTarget::PartialCircularPocket { diameter, .. }
        | ProbeTarget::PartialCircularBoss { diameter, .. } => vec![*diameter],
        ProbeTarget::FaceAngle { spacing, .. } => vec![*spacing],
        ProbeTarget::Face { .. } | ProbeTarget::Corner { .. } | ProbeTarget::Native(_) => {
            Vec::new()
        }
    };
    if lengths.iter().any(|length| length.get() <= 0.0) {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "process.probe-target-width-diameter-spacing-not",
                "a probe target's width, diameter, or spacing is not positive"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
