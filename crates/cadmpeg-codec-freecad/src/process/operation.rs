// SPDX-License-Identifier: Apache-2.0
//! Operations and the modifiers that take their paths.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{OperationId, ToolpathId};
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::design::units::{Duration, Quantity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::process::cycle::CycleKind;
use cadmpeg_ir::process::limits::{Height, HeightFrom, HeightRole};
use cadmpeg_ir::process::operation::{
    DrillingClass, GeometryRole, GeometrySource, MillingClass, Operation, OperationClass,
    OperationKind, ProcessGeometry, Tooling,
};
use cadmpeg_ir::process::settings::{
    CycleSettings, HoleDepth, Linking, PlungeKind, PlungeStrategy,
};
use cadmpeg_ir::process::technology::{
    ChamferCut, Compensation, Coolant, CutMode, FinishingSteps, HelixRise, StepRule, Technology,
};
use cadmpeg_ir::process::toolpath::{Toolpath, ToolpathContent};
use cadmpeg_ir::process::Choice;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Unstated;

use super::parameter::{Fields, Parameters};
use super::source::{self, Class};
use super::stock::Workpieces;
use super::tool::{degrees, is_controller, nonnegative, positive, preset_id};
use super::{blank_technology, chosen, modifier, native_name, selection, suppressed, Inputs};
use crate::native::{id_key, ObjectRecord};

/// What an operation's class makes its properties mean.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    Profile,
    Pocket,
    Face,
    Helix,
    Adaptive,
    Slot,
    Freeform,
    Engrave,
    Vcarve,
    Deburr,
    Thread,
    Probe,
    Drilling,
    Tapping,
    Custom,
    Other,
}

impl Cut {
    fn of(class: &str) -> Self {
        match class {
            "ObjectProfile" | "ObjectContour" => Self::Profile,
            "ObjectPocket" => Self::Pocket,
            "ObjectFace" | "ObjectMillFacing" => Self::Face,
            "ObjectHelix" => Self::Helix,
            "PathAdaptive" | "ObjectAdaptive" => Self::Adaptive,
            "ObjectSlot" => Self::Slot,
            "ObjectSurface" | "ObjectWaterline" => Self::Freeform,
            "ObjectEngrave" => Self::Engrave,
            "ObjectVcarve" => Self::Vcarve,
            "ObjectDeburr" => Self::Deburr,
            "ObjectThreadMilling" => Self::Thread,
            "ObjectProbing" => Self::Probe,
            "ObjectDrilling" => Self::Drilling,
            "ObjectTapping" => Self::Tapping,
            "ObjectCustom" => Self::Custom,
            _ => Self::Other,
        }
    }

    fn class(self) -> OperationClass {
        match self {
            Self::Profile | Self::Helix => OperationClass::Milling(MillingClass::Side),
            Self::Pocket | Self::Adaptive | Self::Slot => {
                OperationClass::Milling(MillingClass::BottomAndSide)
            }
            Self::Face => OperationClass::Milling(MillingClass::Plane),
            Self::Freeform => OperationClass::Milling(MillingClass::Freeform),
            Self::Engrave | Self::Vcarve => OperationClass::Engraving,
            Self::Deburr => OperationClass::Chamfering,
            Self::Thread => OperationClass::ThreadMilling,
            Self::Probe => OperationClass::Probing,
            Self::Drilling => OperationClass::Drilling(DrillingClass::Drilling),
            Self::Tapping => OperationClass::Drilling(DrillingClass::Tapping),
            Self::Custom | Self::Other => OperationClass::Unclassified,
        }
    }

    /// Whether the operation goes down by one step until the last, which is
    /// what remains.
    fn steps_down(self) -> bool {
        matches!(
            self,
            Self::Profile
                | Self::Pocket
                | Self::Face
                | Self::Adaptive
                | Self::Slot
                | Self::Freeform
                | Self::Engrave
                | Self::Vcarve
        )
    }
}

pub(super) fn operation_id(object: &ObjectRecord) -> Result<OperationId, CodecError> {
    OperationId::mint(format!("fcstd:process:operation#{}", id_key(object.id())))
        .map_err(CodecError::malformed)
}

/// Reads one operation. `inputs` holds the operations whose path it takes,
/// and is `None` for an operation that machines. A modifier that has lost its
/// inputs is an unclassified operation.
pub(super) fn read<'a>(
    ir: &mut CadIr,
    parameters: &mut Parameters<'a>,
    workpieces: &Workpieces<'_>,
    object: &'a ObjectRecord,
    class: Class<'_>,
    inputs: Option<&Inputs<'_>>,
) -> Result<(), CodecError> {
    let name = parameters.graph.label(object).to_owned();
    let cut = if inputs.is_some() {
        Cut::Other
    } else {
        Cut::of(class.name)
    };
    let mut operation = Operation {
        id: operation_id(object)?,
        name: Some(name),
        comment: None,
        kind: match inputs {
            Some(taken) if !taken.operations.is_empty() => OperationKind::Modifier {
                modifier: modifier::kind(class),
                inputs: taken
                    .operations
                    .iter()
                    .map(|input| operation_id(input))
                    .collect::<Result<_, _>>()?,
            },
            _ => OperationKind::Machining {
                class: cut.class(),
                phase: None,
            },
        },
        native_kind: native_name(&class.qualified())?,
        tooling: None,
        features: Vec::new(),
        groups: Vec::new(),
        geometry: Vec::new(),
        heights: BTreeMap::new(),
        radii: BTreeMap::new(),
        axial: BTreeMap::new(),
        technology: blank_technology(),
        tool_frame: None,
        tool_axis: None,
        leads: None,
        plunge: None,
        linking: None,
        cycle: None,
        suppressed: None,
        configuration_states: BTreeMap::new(),
        optional: None,
        unstated: None,
        native_ref: native_record_id(object.id().clone()),
    };
    let mut fields = Fields::new(parameters, object);
    common(&mut fields, &mut operation)?;
    if let Some(taken) = inputs {
        fields.take("Base");
        if taken.lost {
            fields.charge("Base names an object that is no operation of the job");
        }
        modifier::read(&mut fields, &mut operation);
    } else {
        geometry(&mut fields, workpieces, cut, &mut operation);
        match cut {
            Cut::Profile => profile(&mut fields, &mut operation.technology),
            Cut::Pocket | Cut::Face => pocket(&mut fields, cut, &mut operation),
            Cut::Helix => {
                operation.technology.stock_to_leave_radial =
                    fields.dimension("OffsetExtra", Length::new);
            }
            Cut::Freeform => {
                operation.technology.axial_offset = fields.dimension("DepthOffset", Length::new);
            }
            Cut::Adaptive => adaptive(&mut fields, &mut operation),
            Cut::Deburr => deburr(&mut fields, &mut operation.technology),
            Cut::Thread => thread(&mut fields, &mut operation.technology),
            Cut::Drilling | Cut::Tapping => drilling(&mut fields, cut, &mut operation),
            Cut::Custom if fields.option("Source") == Some("File") => fields.take("Gcode"),
            _ => {}
        }
        let single = layers(&mut fields, &mut operation.technology);
        if cut.steps_down() && !single && operation.technology.stepdown.is_some() {
            operation.technology.stepdown_rule = Some(chosen(StepRule::Fixed));
        }
    }
    if let Some(path) = fields.property("Path") {
        if source::unreadable(path) {
            fields.charge("Path is unreadable");
        } else if let Some(record) = NonBlankString::new(path.id.as_str()) {
            let touched = object.attributes.get("Touched").map(String::as_str) == Some("1");
            ir.process.toolpaths.push(Toolpath {
                id: ToolpathId::mint(format!("fcstd:process:toolpath#{}", id_key(object.id())))
                    .map_err(CodecError::malformed)?,
                operation: operation.id.clone(),
                feature: None,
                configuration: None,
                status: if touched {
                    EvaluationStatus::Stale
                } else {
                    EvaluationStatus::Current
                },
                content: ToolpathContent::Native(record),
            });
        }
    }
    fields.rest();
    operation.unstated = fields.unstated.then_some(Unstated::Members);
    ir.process.operations.push(operation);
    Ok(())
}

/// The properties that operations of every class share.
fn common(fields: &mut Fields<'_, '_>, operation: &mut Operation) -> Result<(), CodecError> {
    if let Some(controller) = fields
        .parameters
        .graph
        .link(fields.object, "ToolController")
    {
        let class = fields.parameters.graph.class(controller);
        if class.is_some_and(|class| is_controller(class.name)) {
            operation.tooling = Some(Tooling::Preset(preset_id(controller)?));
            fields.take("ToolController");
        } else {
            fields.charge("the tool controller is no controller");
        }
    }
    if !fields.driven("Comment") {
        operation.comment = fields.text("Comment").map(str::to_owned);
        fields.take("Comment");
    }
    operation.suppressed = suppressed(fields);
    for (name, role) in [
        ("ClearanceHeight", HeightRole::Clearance),
        ("SafeHeight", HeightRole::Retract),
        ("RetractHeight", HeightRole::Feed),
        ("StartDepth", HeightRole::Top),
        ("FinalDepth", HeightRole::Bottom),
    ] {
        if let Some(offset) = fields.dimension(name, Length::new) {
            operation.heights.insert(
                role,
                Height {
                    from: Some(chosen(HeightFrom::Wcs)),
                    offset: Some(offset),
                },
            );
        }
    }
    let technology = &mut operation.technology;
    technology.coolant = fields.choice("CoolantMode", |option| match option {
        "None" => Some(Coolant::Off),
        "Flood" => Some(Coolant::Flood),
        "Mist" => Some(Coolant::Mist),
        _ => None,
    });
    technology.cut_mode = fields.choice("CutMode", cut_mode);
    technology.stepdown = fields.dimension("StepDown", positive);
    if let Some(step) = fields.dimension("FinishDepth", positive) {
        technology.finishing_stepdown = Some(FinishingSteps {
            count: Some(Dimension::Literal(1)),
            step: Some(step),
        });
    }
    Ok(())
}

fn cut_mode(option: &str) -> Option<CutMode> {
    match option {
        "Climb" => Some(CutMode::Climb),
        "Conventional" => Some(CutMode::Conventional),
        _ => None,
    }
}

/// Whether the operation cuts one level. Its step then places no level.
fn layers(fields: &mut Fields<'_, '_>, technology: &mut Technology) -> bool {
    let multiple = match fields.option("LayerMode") {
        Some("Single-pass") => false,
        Some("Multi-pass") => true,
        _ => return false,
    };
    if fields.driven("LayerMode") {
        fields
            .charge("LayerMode is driven, and the record states no option that drives its levels");
        return true;
    }
    fields.take("LayerMode");
    technology.multiple_depths = Some(Dimension::Literal(multiple));
    !multiple
}

/// The picked geometry, the typed-in points, and the start point.
fn geometry(
    fields: &mut Fields<'_, '_>,
    workpieces: &Workpieces<'_>,
    cut: Cut,
    operation: &mut Operation,
) {
    let mut state = |role, source, slot: Option<&str>| {
        operation.geometry.push(ProcessGeometry {
            role,
            source,
            slot: slot.and_then(NonBlankString::new),
            combine: None,
        });
    };
    let picked = fields
        .property("Base")
        .filter(|base| base.type_name.starts_with("App::PropertyLinkSub"));
    if let Some(base) = picked {
        fields.take("Base");
        let graph = &fields.parameters.graph;
        let mut entries = Vec::new();
        let mut lost = false;
        for target in base.links() {
            let object = target
                .as_ref()
                .filter(|target| target.document().is_none())
                .and_then(|target| graph.names.object(target.object()?));
            let (Some(target), Some(object)) = (target, object) else {
                lost = true;
                continue;
            };
            let subs = target.subelements();
            let subs: Vec<&str> = if subs.is_empty() {
                vec![""]
            } else {
                subs.iter().map(String::as_str).collect()
            };
            for sub in subs {
                match selection::entry(graph, workpieces, object, sub) {
                    Some(entry) => entries.push(entry),
                    None => lost = true,
                }
            }
        }
        let empty = entries.is_empty();
        match selection::source(entries) {
            Some(source) => state(GeometryRole::Machine, source, None),
            None => lost |= !empty,
        }
        if lost {
            fields.charge("Base picks geometry that the reader does not read");
        }
    }
    let picks = fields
        .property("Base")
        .is_some_and(|base| base.links().iter().flatten().next().is_some());
    let shapes = matches!(cut, Cut::Vcarve) || (cut == Cut::Engrave && !picks);
    if let Some(whole) = fields.property("BaseShapes").filter(|_| shapes) {
        let graph = &fields.parameters.graph;
        let links = graph.links(fields.object, "BaseShapes");
        let lost = links.len() != whole.links().iter().flatten().count();
        let entries = links
            .into_iter()
            .map(|object| selection::entry(graph, workpieces, object, ""))
            .collect::<Option<Vec<_>>>();
        let empty = entries.as_ref().is_some_and(Vec::is_empty);
        let stated = entries.and_then(selection::source);
        if lost || (stated.is_none() && !empty) {
            fields.charge("BaseShapes names geometry that the document does not hold");
        }
        if let Some(source) = stated {
            state(GeometryRole::Machine, source, None);
        }
        fields.take("BaseShapes");
    }
    if cut == Cut::Slot && !picks {
        let names = ["CustomPoint1", "CustomPoint2"];
        let driven = names.iter().any(|name| {
            ["x", "y", "z"]
                .iter()
                .any(|axis| fields.driven(&format!("{name}.{axis}")))
        });
        let points = names
            .iter()
            .map(|name| fields.property(name).and_then(source::point))
            .collect::<Option<Vec<_>>>()
            .filter(|_| !driven);
        if let Some(points) = points {
            for (name, point) in names.into_iter().zip(points) {
                let source = selection::points(vec![point]);
                state(GeometryRole::Machine, source, Some(name));
                fields.take(name);
            }
        } else {
            fields.charge("the ends of the slot are not read");
        }
    }
    if let Some(disabled) = fields
        .property("Disabled")
        .filter(|disabled| disabled.type_name == "App::PropertyStringList")
    {
        let graph = &fields.parameters.graph;
        let names = source::strings(disabled);
        let entries = names
            .iter()
            .map(|name| {
                let (object, sub) = name.rsplit_once('.')?;
                selection::entry(graph, workpieces, graph.names.named(object)?, sub)
            })
            .collect::<Option<Vec<_>>>();
        let stated = entries.and_then(selection::source);
        if let Some(source) = stated {
            state(GeometryRole::Exclude, source, None);
            fields.take("Disabled");
        } else if !names.is_empty() {
            fields.charge("Disabled names geometry that the document does not hold");
        }
    }
    if let Some(locations) = fields
        .property("Locations")
        .filter(|locations| locations.type_name == "App::PropertyVectorList")
    {
        if let Some(points) = fields.parameters.graph.points(locations) {
            if !points.is_empty() {
                let source = selection::points(points);
                state(GeometryRole::Machine, source, Some("Locations"));
            }
            fields.take("Locations");
        }
    }
    if !fields.driven("UseStartPoint") && fields.flag("UseStartPoint").is_some() {
        let point = fields.property("StartPoint").and_then(source::point);
        if fields.flag("UseStartPoint") == Some(true) {
            if let Some(point) = point {
                let source: GeometrySource = selection::points(vec![point]);
                state(GeometryRole::Start, source, None);
                fields.take("StartPoint");
                fields.take("UseStartPoint");
            }
        } else {
            fields.take("StartPoint");
            fields.take("UseStartPoint");
        }
    }
}

/// The side of the contour the tool runs on, where `FreeCAD` closes the
/// contour it offsets. An open edge takes the side it lies on in its model.
fn profile(fields: &mut Fields<'_, '_>, technology: &mut Technology) {
    let open = fields.property("Base").is_some_and(|base| {
        base.links()
            .iter()
            .flatten()
            .flat_map(crate::native::LinkTarget::subelements)
            .any(|sub| sub.contains("Edge"))
    });
    let offset = fields.flag("UseComp");
    let side = match (
        offset,
        fields.option("Side"),
        fields.option("Direction"),
        fields.number("OffsetExtra"),
    ) {
        (Some(true), Some("Outside"), Some("CW"), _)
        | (Some(true), Some("Inside"), Some("CCW"), _) => Some(Compensation::Left),
        (Some(true), Some("Outside"), Some("CCW"), _)
        | (Some(true), Some("Inside"), Some("CW"), _) => Some(Compensation::Right),
        (Some(false), _, _, Some(0.0)) => Some(Compensation::Center),
        _ => None,
    };
    let side = side.filter(|side| !open || matches!(side, Compensation::Center));
    if offset.is_some() && side.is_none() {
        fields.charge("the side of the profile is not read");
    }
    if let Some(side) = side {
        technology.compensation = Some(Choice {
            value: Some(side),
            parameters: fields.held(&["Direction", "Side", "UseComp"]),
        });
    }
    if offset == Some(true) {
        technology.stock_to_leave_radial = fields.dimension("OffsetExtra", Length::new);
    }
    let passes = fields.driven("NumPasses")
        || fields
            .property("NumPasses")
            .and_then(source::integer)
            .is_some_and(|passes| passes > 1);
    // The application makes one pass where the step is 0.
    if passes && (fields.driven("Stepover") || fields.number("Stepover") != Some(0.0)) {
        let count = fields.count("NumPasses", 1);
        let step = fields.dimension("Stepover", positive);
        technology.finishing_stepover = Some(FinishingSteps {
            count: fields.needed("NumPasses", count),
            step: fields.needed("Stepover", step),
        });
    }
}

fn pocket(fields: &mut Fields<'_, '_>, cut: Cut, operation: &mut Operation) {
    if cut == Cut::Pocket {
        operation.technology.stock_to_leave_radial = fields.dimension("ExtraOffset", Length::new);
    }
    if let Some(stay_down) = fields.boolean("KeepToolDown") {
        operation.linking = Some(Linking {
            stay_down: Some(stay_down),
            ..blank_linking()
        });
    }
}

fn adaptive(fields: &mut Fields<'_, '_>, operation: &mut Operation) {
    operation.technology.stock_to_leave_radial = fields.dimension("StockToLeave", Length::new);
    operation.technology.stock_to_leave_axial = fields.dimension("ZStockToLeave", Length::new);
    if let Some(angle) = fields.dimension("HelixAngle", degrees) {
        operation.plunge = Some(PlungeStrategy {
            kind: Some(chosen(PlungeKind::Helix)),
            angle: Some(angle),
            helix_diameter: None,
            helix_taper: None,
            start_above: None,
        });
    }
    if let Some(lift) = fields.dimension("LiftDistance", nonnegative) {
        operation.linking = Some(Linking {
            lift: Some(lift),
            ..blank_linking()
        });
    }
}

/// A chamfer of the stored width, which the tool's cutting edge cuts
/// `ExtraDepth` above its tip.
fn deburr(fields: &mut Fields<'_, '_>, technology: &mut Technology) {
    let graph = &fields.parameters.graph;
    let angle = graph
        .link(fields.object, "ToolController")
        .and_then(|controller| graph.link(controller, "Tool"))
        .and_then(|bit| graph.names.property(bit, "CuttingEdgeAngle"))
        .and_then(source::number);
    if angle.is_some_and(|angle| angle > 0.0 && angle < 180.0) {
        let width = fields.dimension("Width", nonnegative);
        let tip_offset = fields.dimension("ExtraDepth", Length::new);
        technology.chamfer = Some(ChamferCut {
            width: fields.needed("Width", width),
            tip_offset: fields.needed("ExtraDepth", tip_offset),
        });
    }
}

fn thread(fields: &mut Fields<'_, '_>, technology: &mut Technology) {
    technology.cut_mode = fields.choice("Direction", cut_mode);
    technology.thread_hand = fields.choice("ThreadOrientation", |option| match option {
        "RightHand" => Some(Hand::Right),
        "LeftHand" => Some(Hand::Left),
        _ => None,
    });
    let turns = fields.number("TPI").unwrap_or(0.0);
    let pitch = if turns > 0.0 {
        fields.derived(
            &["TPI"],
            "25.4[mm] / {0}",
            Quantity::LENGTH,
            |values| 25.4 / values[0],
            positive,
        )
    } else if fields.driven("TPI") {
        None
    } else {
        fields.dimension("Pitch", positive)
    };
    technology.helix_rise = pitch.map(|pitch| chosen(HelixRise::Pitch(pitch)));
    technology.roughing_pass_count = fields.count("Passes", 1);
}

fn drilling(fields: &mut Fields<'_, '_>, cut: Cut, operation: &mut Operation) {
    let on = |fields: &Fields<'_, '_>, name| fields.flag(name) == Some(true);
    let peck = on(fields, "PeckEnabled");
    let bore = on(fields, "feedRetractEnabled");
    let kind = match cut {
        Cut::Tapping => chosen(CycleKind::Tap),
        _ => Choice {
            value: Some(if bore {
                CycleKind::Bore
            } else if peck && on(fields, "chipBreakEnabled") {
                CycleKind::ChipBreak
            } else if peck {
                CycleKind::Deep
            } else {
                CycleKind::Drill
            }),
            parameters: fields.held(&["PeckEnabled", "chipBreakEnabled", "feedRetractEnabled"]),
        },
    };
    let increment = (peck && !bore)
        .then(|| fields.dimension("PeckDepth", positive))
        .flatten();
    let dwell = on(fields, "DwellEnabled")
        .then(|| fields.dimension("DwellTime", Duration::new))
        .flatten();
    if cut == Cut::Drilling && on(fields, "DwellEnabled") && (peck || bore) {
        fields.charge("the application outputs no hole for a dwell with a peck or a feed retract");
    }
    let tip_through = match fields.option("ExtraOffset") {
        Some("None") => Some(false),
        Some("Drill Tip") => Some(true),
        Some(_) => {
            fields.note("ExtraOffset adds a depth of no arm, and stays a parameter");
            None
        }
        None => None,
    };
    let depth = tip_through
        .filter(|_| {
            !fields.driven("ExtraOffset") && operation.heights.contains_key(&HeightRole::Bottom)
        })
        .map(|through| {
            fields.take("ExtraOffset");
            HoleDepth {
                tip_through: Some(Dimension::Literal(through)),
                break_through: None,
            }
        });
    operation.cycle = Some(CycleSettings {
        kind: Some(kind),
        increment,
        increment_reduction: None,
        minimum_increment: None,
        full_retract_after: None,
        chip_break_retract: None,
        dwell,
        depth,
        probe_at: None,
    });
}

pub(super) fn blank_linking() -> Linking {
    Linking {
        stay_down: None,
        stay_down_distance: None,
        lift: None,
        retract: None,
        pull_out: None,
        pass_clearance: None,
    }
}
